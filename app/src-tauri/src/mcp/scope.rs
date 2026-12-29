//! 在读取摘要和正文前按真实调用来源选择可见文档。模型传入的 project_id 不能授予权限。
use super::McpShared;
use crate::{db, projects};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{path::Path, sync::Arc};

pub(crate) fn is_document(name: &str) -> bool {
    matches!(
        name,
        "list_workspace_docs" | "search_workspace_docs" | "read_workspace_doc"
    )
}

fn documents(
    c: &Connection,
    root: &Path,
    project: Option<&str>,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    if let Some(pid) = project {
        projects::active(c, pid)?;
    }
    let param = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim();
    if name == "read_workspace_doc" {
        let path = if param("rel_path").is_empty() {
            param("path")
        } else {
            param("rel_path")
        };
        let id: String = c
            .query_row("SELECT id FROM documents WHERE rel_path=?1", [path], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or("资料未授权或已失效")?;
        return crate::knowledge::scoped(c, root, &id, project);
    }
    let search = name == "search_workspace_docs";
    let query = param("query").to_lowercase();
    if search && query.is_empty() {
        return Err("请输入检索关键词".into());
    }
    let kind = param("doc_type");
    if !matches!(kind, "" | "knowledge" | "meeting") {
        return Err("文档类型无效".into());
    }
    let tag = param("tag").to_lowercase();
    let limit = args["limit"]
        .as_u64()
        .unwrap_or(if search { 10 } else { 50 })
        .clamp(1, if search { 30 } else { 200 }) as usize;
    // 固定版的检索、摘要和更新时间均来自授权时的快照，不能借原文索引泄露后续版本。
    let mut stmt = c
        .prepare(
            "SELECT d.id,d.rel_path,d.doc_type,
            CASE WHEN g.mode='fixed' THEN '' ELSE d.title END,
            CASE WHEN g.mode='fixed' THEN '' ELSE d.tags END,
            CASE WHEN g.mode='fixed' THEN g.updated_at ELSE d.updated_at END,
            COALESCE(g.snapshot,d.body,'')
        FROM documents d LEFT JOIN share_grants g ON g.document_id=d.id AND g.project_id=?1
        WHERE (d.project_id IS ?1 OR g.document_id IS NOT NULL)
          AND (?2='' OR d.doc_type=?2) ORDER BY 6 DESC,d.id",
        )
        .map_err(|e| e.to_string())?;
    let mut rows = stmt
        .query(params![project, kind])
        .map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut total = 0usize;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let field = |i: usize| row.get::<_, String>(i).map_err(|e| e.to_string());
        let path = field(1)?;
        let mut title = field(3)?;
        let tags = field(4)?;
        let updated = field(5)?;
        if !tags.to_lowercase().contains(&tag)
            || updated.as_str() < param("updated_after")
            || (!param("updated_before").is_empty() && updated.as_str() > param("updated_before"))
        {
            continue;
        }
        let body = if title.is_empty() {
            crate::knowledge::snapshot_context(&field(6)?)
        } else {
            crate::knowledge::view(c, &field(0)?)?.context()
        };
        if title.is_empty() {
            title = "共享文档（固定版本）".into()
        }
        if search
            && !format!("{title} {tags} {body}")
                .to_lowercase()
                .contains(&query)
        {
            continue;
        }
        total += 1;
        if items.len() >= limit {
            continue;
        }
        let summary: String = body.chars().take(180).collect();
        items.push(
            json!({"id":field(0)?,"relPath":path,"docType":field(2)?,"title":title,
            "tags":tags,"updatedAt":updated,"summary":summary,"snippet":summary}),
        );
    }
    Ok(if search {
        json!({"query":param("query"),"searchMode":"scoped","total":total,"hits":items})
    } else {
        json!({"total":total,"returned":items.len(),"docs":items})
    }
    .to_string())
}

pub(crate) fn scoped_document(
    state: &Arc<McpShared>,
    project: Option<&str>,
    name: &str,
    args: &Value,
) -> Option<Result<String, String>> {
    if !is_document(name) {
        return None;
    }
    let root = match state.cfg.read() {
        Ok(cfg) => cfg.workspace_root.clone(),
        Err(_) => return Some(Err("配置不可用".into())),
    };
    let c = match state.db.lock() {
        Ok(c) => c,
        Err(_) => return Some(Err("数据库不可用".into())),
    };
    if project.is_none() && !db::chat_topics::partitioned(&c) {
        return None;
    }
    Some(documents(&c, &root, project, name, args))
}

pub(crate) async fn execute(
    state: &Arc<McpShared>,
    project: Option<&str>,
    name: &str,
    args: &Value,
    readonly: bool,
) -> (String, bool) {
    match scoped_document(state, project, name, args) {
        Some(Ok(text)) => (text, false),
        Some(Err(message)) => (message, true),
        None => super::execute_tool_in_process_scoped(state, name, args, readonly).await,
    }
}

/// 未绑定内部会话的外部调用不接受模型自行声明的项目、目标、群消息作为授权依据。
pub(super) fn check_external(
    state: &Arc<McpShared>,
    name: &str,
    args: &Value,
) -> Result<(), String> {
    let c = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    if !projects::has_projects(&c)? {
        return Ok(());
    }
    let denied = || "当前操作需要项目授权，请在所属项目或话题内处理".to_string();
    match name {
        "get_task_result"
        | "post_task_review_note"
        | "reject_and_requeue_task"
        | "dispatch_task"
        | "claim_task" => {
            let id = args["task_id"].as_str().ok_or_else(denied)?;
            if db::get_task(&c, id)?
                .is_none_or(|task| task.project_id.is_some() || task.blocked.is_some())
            {
                return Err(denied());
            }
        }
        "list_canonical_facts"
        | "list_conflict_tickets"
        | "resolve_conflict_ticket"
        | "submit_fact_candidate"
        | "update_project_memory"
        | "get_goal_board"
        | "compile_goal_report"
        | "upsert_goal_milestones"
        | "request_goal_decision"
        | "distill_sop_draft"
        | "propose_playbook_sop" => return Err(denied()),
        "create_subtask"
            if [
                "source_message_id",
                "source_group_id",
                "goal_id",
                "milestone_id",
                "project_id",
            ]
            .iter()
            .any(|key| args.get(*key).is_some_and(|v| !v.is_null())) =>
        {
            return Err(denied())
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_search_uses_snapshot_and_revocation_applies_to_read_and_list() {
        let dir = tempfile::tempdir().unwrap();
        let c = db::init(&dir.path().join("scope.db")).unwrap();
        c.execute_batch("INSERT INTO projects(id,name) VALUES ('a','甲'),('b','乙');
            INSERT INTO documents(id,doc_type,title,rel_path,body) VALUES('d','knowledge','更新后的标题','knowledge/d.md','新版正文');
            UPDATE documents SET project_id='a' WHERE id='d';
            INSERT INTO share_grants VALUES('d','b','fixed','授权的原文','2026-01-01');").unwrap();
        let read = json!({"rel_path":"knowledge/d.md","project_id":"a"});
        let call = |pid: Option<&str>, name: &str, args: &Value| {
            documents(&c, dir.path(), pid, name, args)
        };
        assert!(call(None, "read_workspace_doc", &read).is_err());
        assert_eq!(
            call(Some("b"), "read_workspace_doc", &read).unwrap(),
            "授权的原文"
        );
        let list = call(Some("b"), "list_workspace_docs", &json!({})).unwrap();
        assert!(!list.contains("新版正文") && !list.contains("更新后的标题"));
        let found = call(Some("b"), "search_workspace_docs", &json!({"query":"授权"})).unwrap();
        assert!(found.contains("授权的原文"));
        c.execute("DELETE FROM share_grants", []).unwrap();
        assert!(call(Some("b"), "read_workspace_doc", &read).is_err());
        assert!(!call(Some("b"), "list_workspace_docs", &json!({}))
            .unwrap()
            .contains("d.md"));
    }
}
