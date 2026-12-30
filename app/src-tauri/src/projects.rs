#[cfg(test)]
#[path = "projects_test.rs"]
mod tests;
use crate::{db, runner, workspace, AppSink, AppState};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;
use tauri::{AppHandle, Emitter, State};

type Res<T> = Result<T, String>;
fn sql(e: rusqlite::Error) -> String {
    e.to_string()
}
fn locked(state: &AppState) -> Res<std::sync::MutexGuard<'_, Connection>> {
    state.db.lock().map_err(|_| "数据库不可用".into())
}
fn changed(app: &AppHandle) {
    let _ = app.emit("projects-changed", ());
    let _ = app.emit("tasks-changed", json!({"reason":"projects"}));
}
fn records(c: &Connection, q: &str) -> Res<Vec<Value>> {
    let mut stmt = c.prepare(q).map_err(sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(sql)?;
    rows.map(|s| serde_json::from_str(&s.map_err(sql)?).map_err(|e| e.to_string()))
        .collect()
}
fn check_mode(mode: &str) -> Res<()> {
    if matches!(mode, "conservative" | "smart" | "autonomous") {
        Ok(())
    } else {
        Err("无效的自治模式".into())
    }
}
pub fn active(c: &Connection, id: &str) -> Res<()> {
    if !c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1 AND archived=0)",
            [id],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sql)?
    {
        return Err("项目不存在或已归档".into());
    }
    Ok(())
}

#[tauri::command]
pub fn list_projects(state: State<'_, AppState>) -> Res<Vec<Value>> {
    records(&*locked(&state)?,"SELECT json_object('id',id,'name',name,'archived',json(CASE WHEN archived=1 THEN 'true' ELSE 'false' END),'mode',mode,'workDir',work_dir) FROM projects ORDER BY archived,name")
}
#[tauri::command]
pub fn create_project(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    work_dir: Option<String>,
    mode: String,
) -> Res<Value> {
    check_mode(&mode)?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err("请输入 1–120 字的项目名称".into());
    }
    let work_dir = work_dir.filter(|s| !s.trim().is_empty());
    if work_dir
        .as_ref()
        .is_some_and(|p| !Path::new(p).is_absolute() || !Path::new(p).is_dir())
    {
        return Err("请选择存在的项目目录".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    locked(&state)?
        .execute(
            "INSERT INTO projects(id,name,mode,work_dir) VALUES(?1,?2,?3,?4)",
            params![id, name, mode, work_dir],
        )
        .map_err(|e| format!("创建项目失败，请检查是否重名：{e}"))?;
    changed(&app);
    Ok(json!({"id":id,"name":name,"archived":false,"mode":mode,"workDir":work_dir}))
}
#[tauri::command]
pub fn configure_project(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    mode: String,
) -> Res<()> {
    check_mode(&mode)?;
    if locked(&state)?
        .execute(
            "UPDATE projects SET mode=?1 WHERE id=?2 AND archived=0",
            params![mode, id],
        )
        .map_err(sql)?
        != 1
    {
        return Err("无法修改已归档项目".into());
    }
    changed(&app);
    Ok(())
}
fn overview(c: &Connection) -> Res<Value> {
    let items=records(c,"SELECT json_object('id',t.id,'conditional',EXISTS(SELECT 1 FROM kb_deliveries k WHERE k.task=t.id AND k.settled IS NULL),'title',t.title,'status',t.status,'projectId',t.project_id,'employeeId',t.employee_id,'tags',json(CASE WHEN json_valid(t.tags) THEN t.tags ELSE '[]' END),'sourceGroupId',t.source_group_id,'goalId',t.goal_id,'topicId',t.topic_id,'question',t.clarification_question,'blocked',t.blocked,'source',t.source_key,'updatedAt',t.updated_at,'completedAt',t.completed_at,'workDir',t.work_dir,'mode',COALESCE(t.autonomy_mode,p.mode,'smart')) FROM tasks t LEFT JOIN projects p ON p.id=t.project_id ORDER BY t.updated_at DESC,t.id")?;
    let decisions=records(c,"SELECT json_object('id',d.id,'goalId',d.goal_id,'reason',d.reason) FROM goal_decisions d JOIN goals g ON g.id=d.goal_id WHERE g.status='active' AND d.answer IS NULL AND d.version=COALESCE((SELECT MAX(version) FROM goal_policies WHERE goal_id=g.id),0) ORDER BY d.created_at")?;
    let today = db::today_date_string();
    let completed = items
        .iter()
        .filter(|t| {
            t["status"] == "done"
                && t["completedAt"]
                    .as_str()
                    .is_some_and(|d| d.starts_with(&today))
        })
        .count();
    let running = items.iter().filter(|t| t["status"] == "running").count();
    Ok(
        json!({"items":items,"today":completed,"running":running,"conflicts":db::count_open_conflict_tickets(c),"decisions":decisions}),
    )
}
#[tauri::command]
pub fn workspace_overview(state: State<'_, AppState>) -> Res<Value> {
    overview(&*locked(&state)?)
}

fn assign(c: &Connection, ids: &[String], project: &str, remember: bool) -> Res<()> {
    let tx = c.unchecked_transaction().map_err(sql)?;
    active(&tx, project)?;
    let batch = uuid::Uuid::new_v4().to_string();
    for id in ids {
        let task = db::get_task(&tx, id)?.ok_or("任务已删除")?;
        if task.status == "running" || task.blocked.as_deref() == Some("cancelled") {
            return Err(format!("「{}」当前不可转移", task.title));
        }
        if task.topic_id.is_some() || task.goal_id.is_some() {
            return Err("请从目标或话题管理关联工作".into());
        }
        if task
            .context_doc_ids
            .iter()
            .any(|doc| !allowed_doc(&tx, Some(project), doc).unwrap_or(false))
        {
            return Err(format!("「{}」含未授权资料，请先共享或移除", task.title));
        }
        tx.execute(
            "UPDATE tasks SET project_id=?1,blocked=NULL,updated_at=?2 WHERE id=?3",
            params![project, db::now_string(), id],
        )
        .map_err(sql)?;
        tx.execute("INSERT INTO project_assignments(batch,kind,object_id,old_project,new_project,changed_at) VALUES(?1,'task',?2,?3,?4,?5)",params![batch,id,task.project_id,project,db::now_string()]).map_err(sql)?;
        if let Some(source) = task.source_key.filter(|_| remember) {
            tx.execute("INSERT INTO source_bindings VALUES(?1,?2,?3) ON CONFLICT(source_key) DO UPDATE SET project_id=excluded.project_id,updated_at=excluded.updated_at",params![source,project,db::now_string()]).map_err(sql)?;
        }
    }
    tx.commit().map_err(sql)
}
#[tauri::command]
pub fn assign_projects(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
    project_id: String,
    remember: bool,
) -> Res<()> {
    assign(&*locked(&state)?, &ids, &project_id, remember)?;
    changed(&app);
    Ok(())
}
#[tauri::command]
pub fn assign_goal(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    project_id: String,
) -> Res<()> {
    let c = locked(&state)?;
    let tx = c.unchecked_transaction().map_err(sql)?;
    active(&tx, &project_id)?;
    let blocked:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE goal_id=?1 AND (status='running' OR topic_id IS NOT NULL OR (project_id IS NOT NULL AND project_id<>?2)))",params![id,project_id],|r|r.get(0)).map_err(sql)?;
    if blocked {
        return Err("目标包含运行中、已有话题或其他项目的任务".into());
    }
    if tx
        .execute(
            "UPDATE goals SET project_id=?1 WHERE id=?2 AND project_id IS NULL",
            params![project_id, id],
        )
        .map_err(sql)?
        != 1
    {
        return Err("目标已有归属或已移除".into());
    }
    tx.execute(
        "UPDATE tasks SET project_id=?1, updated_at=?3 WHERE goal_id=?2",
        params![project_id, id, db::now_string()],
    )
    .map_err(sql)?;
    tx.commit().map_err(sql)?;
    drop(c);
    changed(&app);
    let _ = app.emit("goals-changed", json!({"goalId":id}));
    Ok(())
}
pub fn insert_event(
    c: &Connection,
    t: &mut db::Task,
    source: Option<String>,
    event: Option<&str>,
) -> Res<()> {
    let tx = c.unchecked_transaction().map_err(sql)?;
    if let (Some(key), Some(event)) = (&source, event.map(str::trim).filter(|v| !v.is_empty())) {
        let count = tx
            .execute(
                "INSERT OR IGNORE INTO source_events VALUES(?1,?2,?3)",
                params![key, event, t.id],
            )
            .map_err(sql)?;
        if count == 0 {
            let id: String = tx
                .query_row(
                    "SELECT task_id FROM source_events WHERE source_key=?1 AND event_key=?2",
                    params![key, event],
                    |r| r.get(0),
                )
                .map_err(sql)?;
            *t = db::get_task(&tx, &id)?.ok_or("原任务已删除，请核对来源事件")?;
            return Ok(());
        }
    }
    bind_source(&tx, t, source)?;
    db::insert_task(&tx, t)?;
    tx.commit().map_err(sql)
}
pub fn bind_source(c: &Connection, t: &mut db::Task, source: Option<String>) -> Res<()> {
    t.source_key = source;
    if t.project_id.is_some() {
        return Ok(());
    }
    if let Some(key) = &t.source_key {
        t.project_id=c.query_row("SELECT p.id FROM source_bindings s JOIN projects p ON s.project_id=p.id WHERE p.archived=0 AND s.source_key=?1",[key],|r|r.get(0)).optional().map_err(sql)?;
    }
    if t.project_id.is_none() && has_projects(c)? {
        t.blocked = Some("pending_project".into());
    }
    Ok(())
}
pub fn has_projects(c: &Connection) -> Res<bool> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM projects)", [], |r| r.get(0))
        .map_err(sql)
}
fn archive(c: &Connection, id: &str, preview: bool) -> Res<Vec<String>> {
    let tx = c.unchecked_transaction().map_err(sql)?;
    active(&tx, id)?;
    let blockers = {
        let mut stmt=tx.prepare("SELECT '任务 · '||title FROM tasks WHERE project_id=?1 AND status<>'done' AND COALESCE(blocked,'')<>'cancelled'
        UNION ALL SELECT '目标 · '||title FROM goals WHERE project_id=?1 AND status NOT IN ('archived','completed')
        UNION ALL SELECT '话题执行 · '||t.name FROM chat_topics t JOIN chat_messages m ON m.topic_id=t.id WHERE t.project_id=?1 AND m.status IN ('pending','running','streaming','queued')
        UNION ALL SELECT '自动来源 · '||source_key FROM source_bindings WHERE project_id=?1").map_err(sql)?;
        let rows = stmt
            .query_map([id], |r| r.get::<_, String>(0))
            .map_err(sql)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql)?
    };
    if !preview && blockers.is_empty() {
        tx.execute(
            "UPDATE projects SET archived=1,archived_at=?1 WHERE id=?2",
            params![db::now_string(), id],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
    }
    Ok(blockers)
}
#[tauri::command]
pub fn archive_project(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    preview: bool,
) -> Res<Vec<String>> {
    let blockers = archive(&*locked(&state)?, &id, preview)?;
    if !preview && blockers.is_empty() {
        changed(&app);
    }
    Ok(blockers)
}
#[tauri::command]
pub fn restore_project(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    locked(&state)?
        .execute(
            "UPDATE projects SET archived=0,archived_at=NULL WHERE id=?1",
            [id],
        )
        .map_err(sql)?;
    changed(&app);
    Ok(())
}
#[tauri::command]
pub fn cancel_work(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    if locked(&state)?.execute("UPDATE tasks SET blocked='cancelled',auto_run=0,status='failed',clarification_question=NULL,review_note='已由用户取消',updated_at=?1 WHERE id=?2 AND status NOT IN ('done','running') AND COALESCE(blocked,'')<>'cancelled' AND goal_id IS NULL",params![db::now_string(),id]).map_err(sql)?!=1 {
        return Err("任务已结束、属于目标或仍在运行，请先在原入口处理".into())
    }
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn unbind_source(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    source: String,
) -> Res<()> {
    locked(&state)?
        .execute(
            "DELETE FROM source_bindings WHERE project_id=?1 AND source_key=?2",
            params![id, source],
        )
        .map_err(sql)?;
    changed(&app);
    Ok(())
}
#[tauri::command]
pub fn project_documents(state: State<'_, AppState>) -> Res<Vec<Value>> {
    records(&*locked(&state)?,"SELECT json_object('id',id,'title',title,'relPath',rel_path,'projectId',project_id) FROM documents ORDER BY updated_at DESC")
}
#[tauri::command]
pub fn assign_document(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    project_id: String,
) -> Res<()> {
    let c = locked(&state)?;
    active(&c, &project_id)?;
    if c.execute(
        "UPDATE documents SET project_id=?1 WHERE id=?2 AND (project_id IS NULL OR project_id=?1)",
        params![project_id, id],
    )
    .map_err(sql)?
        != 1
    {
        return Err("文档已归属其他项目，请使用共享".into());
    }
    drop(c);
    changed(&app);
    Ok(())
}
#[tauri::command]
pub fn compare_grant(state: State<'_, AppState>, id: String, project_id: String) -> Res<Value> {
    let root = state
        .config
        .read()
        .map_err(|_| "配置不可用")?
        .workspace_root
        .clone();
    let c = locked(&state)?;
    let doc = db::get_document_by_id(&c, &id)?.ok_or("文档不存在")?;
    let source = workspace::read_document(&root, &doc.rel_path)?;
    let fixed: Option<String> = c
        .query_row(
            "SELECT snapshot FROM share_grants WHERE document_id=?1 AND project_id=?2",
            params![id, project_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?
        .flatten();
    Ok(json!({"source":source,"fixed":fixed}))
}
#[tauri::command]
pub fn list_grants(state: State<'_, AppState>) -> Res<Vec<Value>> {
    records(
        &*locked(&state)?,
        "SELECT json_object('id',document_id,'projectId',project_id,'mode',mode) FROM share_grants",
    )
}
fn grant(c: &Connection, root: &Path, id: &str, project: &str, mode: &str) -> Res<()> {
    if mode == "revoke" {
        c.execute(
            "DELETE FROM share_grants WHERE document_id=?1 AND project_id=?2",
            params![id, project],
        )
        .map_err(sql)?;
        return Ok(());
    }
    active(c, project)?;
    let (path, owner): (String, Option<String>) = c
        .query_row(
            "SELECT rel_path,project_id FROM documents WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(sql)?;
    if let Some(ref from) = owner {
        active(c, from)?;
        if from == project {
            return Err("无需向所属项目共享".into());
        }
    }
    let content = match mode {
        "fixed" => Some(workspace::read_document(root, &path)?),
        "live" => None,
        _ => return Err("无效的版本模式".into()),
    };
    c.execute("INSERT INTO share_grants(document_id,project_id,mode,snapshot,updated_at) VALUES(?1,?2,?3,?4,?5)
        ON CONFLICT(document_id,project_id) DO UPDATE SET mode=excluded.mode,snapshot=excluded.snapshot,updated_at=excluded.updated_at",
        params![id,project,mode,content,db::now_string()]).map_err(sql)?;
    Ok(())
}
#[tauri::command]
pub fn share_document(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    project_id: String,
    mode: String,
) -> Res<()> {
    let root = state
        .config
        .read()
        .map_err(|_| "配置不可用")?
        .workspace_root
        .clone();
    grant(&*locked(&state)?, &root, &id, &project_id, &mode)?;
    changed(&app);
    Ok(())
}
pub fn allowed_doc(c: &Connection, project: Option<&str>, doc: &str) -> Res<bool> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM documents d WHERE d.id=?1 AND (d.project_id IS ?2 OR EXISTS(SELECT 1 FROM share_grants WHERE document_id=d.id AND project_id=?2)))",params![doc,project],|r|r.get(0)).map_err(sql)
}
pub fn read_document(c: &Connection, root: &Path, project: Option<&str>, doc: &str) -> Res<String> {
    if let Some(pid) = project {
        active(c, pid)?;
    }
    if !allowed_doc(c, project, doc)? {
        return Err("资料未授权或已失效".into());
    }
    let (path,snapshot):(String,Option<String>)=c.query_row("SELECT d.rel_path,g.snapshot FROM documents d LEFT JOIN share_grants g ON g.document_id=d.id AND g.project_id=?2 WHERE d.id=?1",params![doc,project],|r|Ok((r.get(0)?,r.get(1)?))).map_err(sql)?;
    snapshot.map_or_else(|| workspace::read_document(root, &path), Ok)
}
#[tauri::command]
pub fn meeting_tasks(state: State<'_, AppState>, document_id: String) -> Res<Vec<Value>> {
    let c = locked(&state)?;
    let mut stmt=c.prepare("SELECT t.id,l.todo_key,t.status,t.blocked FROM meeting_task_links l JOIN tasks t ON t.id=l.task_id WHERE l.document_id=?1").map_err(sql)?;
    let rows=stmt.query_map([document_id],|r|{
        let key:String=r.get(1)?;
        let (line,text)=key.split_once(':').unwrap_or(("0",""));
        Ok(json!({"taskId":r.get::<_,String>(0)?,"line":line.parse::<usize>().unwrap_or_default(),"text":text,"status":r.get::<_,String>(2)?}))
    }).map_err(sql)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(sql)
}
#[tauri::command]
pub fn tasks_by_id(state: State<'_, AppState>, ids: Vec<String>) -> Res<Vec<db::Task>> {
    let c = locked(&state)?;
    ids.iter()
        .filter_map(|id| db::get_task(&c, id).transpose())
        .collect()
}
pub fn effective_mode(c: &Connection, t: &db::Task) -> Res<String> {
    if let Some(m) = &t.autonomy_mode {
        check_mode(m)?;
        return Ok(m.clone());
    }
    if let Some(pid) = &t.project_id {
        return c
            .query_row("SELECT mode FROM projects WHERE id=?1", [pid], |r| r.get(0))
            .map_err(sql);
    }
    Ok("smart".into())
}

#[derive(Clone)]
pub struct Waiver {
    pub revision: i64,
    pub reason: String,
    pub dependencies: Vec<(String, i64)>,
}
pub fn guard(c: &Connection, t: &db::Task, waiver: Option<&Waiver>) -> Res<()> {
    if let Some(reason) = &t.blocked {
        return Err(match reason.as_str() {
            "cancelled" => "任务已取消",
            "pending_project" => "请先确认任务所属项目",
            _ => "任务存在阻塞项",
        }
        .into());
    }
    if let Some(pid) = &t.project_id {
        active(c, pid)?;
        let root: Option<String> = c
            .query_row("SELECT work_dir FROM projects WHERE id=?1", [pid], |r| {
                r.get(0)
            })
            .map_err(sql)?;
        if let Some(dir) = &t.work_dir {
            let p = Path::new(dir)
                .canonicalize()
                .map_err(|_| "任务目录不可用")?;
            let base = Path::new(
                root.as_deref()
                    .ok_or("此项目未指定工作目录，请先配置或清空任务目录")?,
            )
            .canonicalize()
            .map_err(|_| "项目目录不可用")?;
            if !p.starts_with(base) {
                return Err("任务目录超出项目范围".into());
            }
        }
    }
    if has_projects(c)? {
        for id in &t.context_doc_ids {
            if !allowed_doc(c, t.project_id.as_deref(), id)? {
                return Err("关联资料未授权或已失效，请检查资料共享".into());
            }
        }
    }
    if let Some(w) = waiver {
        if w.revision != t.revision || w.reason.trim().is_empty() {
            return Err("任务已变化或未提供放行原因".into());
        }
    }
    for dep in &t.depends_on {
        let d = db::get_task(c, dep)?.ok_or("前置任务已丢失")?;
        if d.project_id != t.project_id || t.goal_id.is_some() && t.goal_id != d.goal_id {
            return Err("前置任务跨项目或跨目标".into());
        }
        if d.status != "done"
            && !(t.weak_depends_on.contains(dep)
                && waiver.is_some_and(|w| w.dependencies.contains(&(dep.clone(), d.revision))))
        {
            return Err(format!("前置任务尚未完成：{}", d.title));
        }
    }
    Ok(())
}
#[tauri::command]
pub async fn waive_and_run(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    revision: i64,
    reason: String,
    dependencies: Vec<(String, i64)>,
    tool_key: Option<String>,
) -> Res<()> {
    if reason.trim().is_empty() || dependencies.is_empty() {
        return Err("请核对放行清单并填写原因".into());
    }
    runner::dispatch_checked(
        state.db.clone(),
        state.config.clone(),
        state.running.clone(),
        id,
        tool_key,
        std::sync::Arc::new(AppSink { app }),
        Some(Waiver {
            revision,
            reason,
            dependencies,
        }),
    )
    .await
}
