use super::*;
use crate::{knowledge, projects};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use tauri::{AppHandle, Emitter};
type Res<T> = Result<T, String>;
fn err(e: impl ToString) -> String {
    e.to_string()
}
type Manifest = BTreeMap<String, String>;

fn evidence(c: &Connection, t: &db::Task) -> Res<String> {
    let mut ids = t.context_doc_ids.clone();
    let mut q = c
        .prepare("SELECT doc FROM kb_task_sources WHERE task=?")
        .map_err(err)?;
    for id in q.query_map([&t.id], |r| r.get(0)).map_err(err)? {
        ids.push(id.map_err(err)?)
    }
    ids.sort();
    ids.dedup();
    let mut sources = Vec::new();
    for doc in ids {
        if !projects::allowed_doc(c, t.project_id.as_deref(), &doc)? {
            return Err("资料授权变化，请重新核对".into());
        }
        let fixed:Option<String>=c.query_row("SELECT snapshot FROM share_grants WHERE document_id=? AND project_id=? AND mode='fixed'",params![doc,t.project_id],|r|r.get(0)).optional().map_err(err)?;
        if let Some(text) = fixed {
            sources.push(json!([doc, "fixed", knowledge::digest(text)]));
            continue;
        }
        let v = knowledge::view(c, &doc)?;
        let latest: i64 = c
            .query_row(
                "SELECT coalesce(max(id),0) FROM kb_reviews WHERE version=?",
                [v.version],
                |r| r.get(0),
            )
            .map_err(err)?;
        sources.push(json!([
            doc,
            v.version,
            v.status,
            latest,
            knowledge::digest(v.usable())
        ]));
    }
    Ok(json!(sources).to_string())
}
fn manifest(batch: &Batch, t: &db::Task, paths: &[String]) -> Res<Manifest> {
    let files = list(batch, t)?;
    let dir = runner::artifact_dir(&batch.workspace, t);
    let mut out = Manifest::new();
    for path in paths {
        if !files
            .items
            .iter()
            .any(|f| f.rel_path == *path && f.size > 0)
        {
            return Err("清单已改变或包含无效文件".into());
        }
        let mut src = dir.clone();
        for part in path.split('/') {
            src.push(part);
            check_entry(&src, src != dir.join(path)).map_err(err)?
        }
        let hash = crate::watch_folders::sha256_file(&src)?;
        if out.insert(path.clone(), hash).is_some() {
            return Err("重复选择文件".into());
        }
    }
    if out.is_empty() {
        return Err("请先选择要批准的非空文件".into());
    }
    Ok(out)
}
fn receipt(c: &Connection, t: &db::Task) -> Res<Option<Value>> {
    c.query_row("SELECT json_object('id',id,'revision',accepted_revision,'choice',choice,'limitations',limitations,'followup',followup,'files',json(files),'evidence',evidence,'created',created,'project',project) FROM kb_deliveries WHERE task=? AND settled IS NULL ORDER BY rowid DESC LIMIT 1",[&t.id],|r|r.get::<_,String>(0)).optional().map_err(err)?.map(|s|serde_json::from_str(&s).map_err(err)).transpose()
}
fn approve(
    c: &Connection,
    t: &db::Task,
    choice: &str,
    limits: &str,
    files: &Manifest,
    proof: &str,
) -> Res<Value> {
    let tx = c.unchecked_transaction().map_err(err)?;
    let latest = db::get_task(c, &t.id)?.ok_or("任务已删除")?;
    if latest.revision != t.revision
        || t.status != "waiting_review"
        || latest.clarification_question.is_some()
        || latest.blocked.is_some()
        || !matches!(choice, "wait" | "finish")
        || limits.trim().is_empty()
        || files.is_empty()
        || proof != evidence(c, t)?
    {
        return Err("任务、审批内容或证据已变化，请重新核对".into());
    }
    if let Some(pid) = &t.project_id {
        projects::active(c, pid)?
    }
    let mut follow = None;
    let note = format!(
        "有条件交付 · {}\n{limits}",
        if choice == "wait" {
            "原任务待补证"
        } else {
            "已建补证待办"
        }
    );
    if choice == "finish" {
        let mut todo = db::Task::new(
            format!("补证 · {}", t.title),
            format!("原任务 {}\n{limits}", t.id),
            None,
            false,
            vec![],
        );
        todo.project_id = t.project_id.clone();
        todo.tags = vec!["待补证".to_string()];
        db::insert_task(c, &todo)?;
        follow = Some(todo.id);
        db::apply_review(c, &t.id, true, &note)?;
    } else {
        c.execute(
            "UPDATE tasks SET auto_run=0,auto_approve=0,review_note=?,updated_at=? WHERE id=?",
            params![note, db::now_string(), t.id],
        )
        .map_err(err)?;
    }
    let next = db::get_task(c, &t.id)?.ok_or("任务已删除")?;
    c.execute("INSERT INTO kb_deliveries(id,task,revision,choice,limitations,files,evidence,followup,created,accepted_revision,project) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
 params![uuid::Uuid::new_v4().to_string(),t.id,t.revision,choice,limits,json!(files).to_string(),proof,follow,db::now_string(),next.revision,t.project_id]).map_err(err)?;
    let out = receipt(c, &next)?.ok_or("未找到审批记录")?;
    tx.commit().map_err(err)?;
    Ok(out)
}
fn export(c: &Connection, b: &Batch, t: &db::Task, r: &Value, destination: &Path) -> Res<Value> {
    if r["revision"] != t.revision
        || r["project"] != json!(t.project_id)
        || r["evidence"] != evidence(c, t)?
    {
        return Err("任务、项目或证据已变更，需要重新审核".into());
    }
    let paths: Manifest = serde_json::from_value(r["files"].clone()).map_err(err)?;
    if manifest(b, t, &paths.keys().cloned().collect::<Vec<_>>())? != paths {
        return Err("交付文件已修改，需要重新审核".into());
    }
    if !destination.is_absolute() {
        return Err("请指定绝对路径".into());
    }
    check_entry(destination, true).map_err(err)?;
    let dest = destination.canonicalize().map_err(err)?;
    if dest.starts_with(b.workspace.canonicalize().map_err(err)?) {
        return Err("请选择工作区外目录".into());
    }
    let suffix = uuid::Uuid::new_v4().to_string();
    let package = format!("有条件交付-{suffix}");
    let stage = dest.join(format!(".ws-{suffix}"));
    fs::create_dir(&stage).map_err(err)?;
    let result = (|| {
        let note = format!(
            "# 有条件交付\n\n审批记录 {} · {}\n\n{}\n",
            r["id"],
            r["created"],
            r["limitations"].as_str().unwrap_or("")
        );
        fs::write(stage.join("使用限制与待补证事项.md"), note).map_err(err)?;
        for (name, hash) in &paths {
            copy_new(&runner::artifact_dir(&b.workspace, t), &stage, &t.id, name).map_err(err)?;
            if crate::watch_folders::sha256_file(&stage.join(&t.id).join(name))? != *hash {
                return Err("文件在导出过程中变化".into());
            }
        }
        let tx = c.unchecked_transaction().map_err(err)?;
        c.execute(
            "INSERT INTO kb_exports VALUES(?,?,?,?)",
            params![
                r["id"].as_str(),
                db::now_string(),
                knowledge::digest(r["files"].to_string()),
                package
            ],
        )
        .map_err(err)?;
        let target = dest.join(&package);
        if target.exists() {
            return Err("目标已存在".into());
        }
        fs::rename(&stage, &target).map_err(err)?;
        tx.commit()
            .map_err(|e| format!("已导出 {package}，登记失败 {e}"))?;
        Ok(json!({"package":package}))
    })();
    if result.is_err() && stage.exists() {
        let _ = fs::remove_dir_all(stage);
    }
    result
}

#[tauri::command]
pub async fn conditional_delivery(
    state: State<'_, AppState>,
    app: AppHandle,
    id: String,
    action: String,
    input: Value,
) -> Res<Value> {
    let b = prepare(&state, vec![id], true)?;
    let db = state.db.clone();
    let config = state.config.clone();
    let should_emit = action != "inspect" && action != "export";
    let result = tokio::task::spawn_blocking(move || {
        let (_, task) = &b.tasks[0];
        let t = task.as_ref().map_err(Clone::clone)?;
        let cfg = config.read().map_err(|_| "配置不可用")?;
        if cfg.workspace_root != b.workspace {
            return Err("工作区已变化".into());
        }
        let c = db.lock().map_err(|_| "数据库不可用")?;
        let current = db::get_task(&c, &t.id)?.ok_or("任务不存在")?;
        if current.revision != t.revision {
            return Err("任务已变化，请刷新".into());
        }
        action_for_task(&c, &b, t, &action, &input)
    })
    .await
    .map_err(err)??;
    if should_emit {
        let _ = app.emit("tasks-changed", ());
    }
    Ok(result)
}

fn action_for_task(
    c: &Connection,
    b: &Batch,
    t: &db::Task,
    action: &str,
    input: &Value,
) -> Res<Value> {
    let previous = receipt(c, t)?;
    if action == "export" {
        let r = previous.ok_or("请先审批")?;
        if r["id"] != input["id"] {
            return Err("审批已变化".into());
        }
        return export(
            c,
            b,
            t,
            &r,
            Path::new(input["destination"].as_str().ok_or("缺少目录")?),
        );
    }
    let proof = evidence(c, t)?;
    if action == "inspect" {
        let files = list(b, t)?;
        let mut rows = Vec::new();
        for f in files.items.iter().filter(|f| f.size > 0) {
            let hash = crate::watch_folders::sha256_file(
                &runner::artifact_dir(&b.workspace, t).join(&f.rel_path),
            )?;
            rows.push(json!({"path":f.rel_path,"size":f.size,"digest":hash}));
        }
        return Ok(
            json!({"revision":t.revision,"files":rows,"truncated":files.truncated,"evidence":proof,"receipt":previous}),
        );
    }
    if input["revision"] != t.revision || input["evidence"] != proof {
        return Err("版本或证据已改变，请重新核对".into());
    }
    let limits = input["limitations"].as_str().unwrap_or("").trim();
    if action == "settle" {
        let r = previous.ok_or("没有待补证事项")?;
        if limits.is_empty() || input["id"] != r["id"] {
            return Err("请核对补证并填写依据".into());
        }
        let tx = c.unchecked_transaction().map_err(err)?;
        // 重跑后可能有多轮审批。结清范围内的每张补证单都必须已完成且自身已结清。
        let unresolved: Option<String> = c.query_row(
            "SELECT k.followup FROM kb_deliveries k LEFT JOIN tasks t ON t.id=k.followup
             WHERE k.task=? AND k.settled IS NULL AND k.followup IS NOT NULL
               AND (t.id IS NULL OR t.status<>'done' OR t.project_id IS NOT ?
                    OR EXISTS(SELECT 1 FROM kb_deliveries d WHERE d.task=k.followup AND d.settled IS NULL))
             LIMIT 1",
            params![t.id,t.project_id], |row| row.get(0)
        ).optional().map_err(err)?;
        if let Some(todo) = unresolved {
            return Err(format!(
                "关联补证待办尚未完成、未结清或已移除，请核对 {todo}"
            ));
        }
        c.execute(
            "UPDATE kb_deliveries SET settled=?,settlement_note=? WHERE task=? AND settled IS NULL",
            params![db::now_string(), limits, t.id],
        )
        .map_err(err)?;
        for id in &t.context_doc_ids {
            if !knowledge::view(c, id)?
                .lines
                .iter()
                .all(|l| l.2 == "confirmed" || l.2 == "reference")
            {
                return Err("仍有关键依据待核实".into());
            }
        }
        if knowledge::needs_review(c, &t.id) {
            return Err("仍有未核实或版本已变更的依据，请重新核实或退回重做".into());
        }
        tx.commit().map_err(err)?;
        return Ok(json!({"settled":true}));
    }
    if action != "approve" {
        return Err("操作无效".into());
    }
    let files: Manifest = serde_json::from_value(input["files"].clone()).map_err(err)?;
    if files != manifest(b, t, &files.keys().cloned().collect::<Vec<_>>())? {
        return Err("文件已变化，请重新核对".into());
    }
    approve(
        c,
        t,
        input["choice"].as_str().unwrap_or(""),
        limits,
        &files,
        &proof,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_is_bound_to_files_and_followup_is_atomic() {
        for choice in ["wait", "finish"] {
            let root = tempfile::tempdir().unwrap();
            let dest = tempfile::tempdir().unwrap();
            let c = db::init(&root.path().join("t.db")).unwrap();
            let mut t = db::Task::new("月报".into(), String::new(), None, false, vec![]);
            t.status = "waiting_review".into();
            db::insert_task(&c, &t).unwrap();
            let batch = Batch {
                workspace: root.path().to_owned(),
                tasks: vec![],
                private_names: HashSet::new(),
            };
            let path = runner::output_dir_for(root.path(), &t.id);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("报告.md"), "有条件交付").unwrap();
            let files = manifest(&batch, &t, &["报告.md".into()]).unwrap();
            if choice == "finish" {
                c.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON tasks BEGIN SELECT RAISE(ABORT,'模拟失败'); END;").unwrap();
                assert!(approve(&c, &t, choice, "缺件", &files, "[]").is_err());
                assert_eq!(
                    db::get_task(&c, &t.id).unwrap().unwrap().status,
                    "waiting_review"
                );
                c.execute_batch("DROP TRIGGER fail").unwrap();
            }
            let r = approve(&c, &t, choice, "缺件，限内部核对", &files, "[]").unwrap();
            assert!(approve(&c, &t, choice, "重复", &files, "[]").is_err());
            assert_eq!(
                db::task_status_counts(&c).unwrap().all,
                if choice == "wait" { 1 } else { 2 }
            );
            let t = db::get_task(&c, &t.id).unwrap().unwrap();
            assert_eq!(
                t.status,
                if choice == "wait" {
                    "waiting_review"
                } else {
                    "done"
                }
            );
            assert!(knowledge::conditional(&c, &t.id));
            let result = export(&c, &batch, &t, &r, dest.path()).unwrap();
            let package = dest.path().join(result["package"].as_str().unwrap());
            assert!(package.join("使用限制与待补证事项.md").exists());
            assert!(package.join(&t.id).join("报告.md").exists());
            fs::write(path.join("报告.md"), "已经变化").unwrap();
            assert!(export(&c, &batch, &t, &r, dest.path()).is_err());
            let input = json!({"revision":t.revision,"id":r["id"],"evidence":"[]","limitations":"核实补件"});
            if let Some(todo) = r["followup"].as_str() {
                assert!(action_for_task(&c, &batch, &t, "settle", &input).is_err());
                assert!(knowledge::conditional(&c, &t.id));
                db::set_task_status(&c, todo, "done", Some(100)).unwrap();
            }
            action_for_task(&c, &batch, &t, "settle", &input).unwrap();
            assert!(!knowledge::conditional(&c, &t.id));
        }
    }
}
