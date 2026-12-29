//! 仅保留执行输入和产物清单的摘要。生成步骤的外部副作用不能靠进程退出码推断。
use super::{artifact_dir, list_artifacts, output_dir_for};
use crate::db::{self, Task};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

#[derive(Serialize, Deserialize)]
struct Spec {
    definition: Vec<u8>,
    before: Option<Vec<u8>>,
    verified: Option<Vec<u8>>,
}

fn digest(value: impl Serialize) -> Result<Vec<u8>> {
    Ok(Sha256::digest(serde_json::to_vec(&value).map_err(|e| e.to_string())?).to_vec())
}

fn definition(task: &Task) -> Result<Vec<u8>> {
    digest((
        (
            &task.id,
            &task.title,
            &task.description,
            &task.assigned_tool,
            &task.employee_id,
        ),
        (
            &task.work_dir,
            &task.output_dir,
            &task.verify_cmd,
            &task.project_id,
            &task.goal_id,
            &task.milestone_id,
        ),
        (
            &task.attachments,
            &task.depends_on,
            &task.weak_depends_on,
            &task.context_doc_ids,
            &task.clarification_answer,
        ),
    ))
}

// 排除旧轮次遗留的相同产物。无法完整核对时仍允许正常执行，但不提供断点恢复。
pub(crate) fn inventory(root: &Path, task: &Task) -> Result<(usize, Vec<u8>)> {
    let dir = artifact_dir(root, task);
    let base = dir.canonicalize().map_err(|_| "任务产物目录不可用")?;
    let expected = output_dir_for(root, &task.id);
    if base
        != expected
            .canonicalize()
            .map_err(|_| "无法确认任务产物目录")?
        || !base.starts_with(root.canonicalize().map_err(|_| "工作区不可用")?)
        || expected
            .symlink_metadata()
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
    {
        return Err("任务产物目录已变化".into());
    }
    let files = list_artifacts(root, task)?;
    if files.truncated {
        return Err("产物列表不完整，无法安全恢复".into());
    }
    const MAX_BYTES: u64 = 64 * 1024 * 1024;
    let mut remaining = MAX_BYTES;
    let mut buffer = vec![0; 32 * 1024];
    let mut entries = Vec::new();
    for item in files.items {
        if item.size == 0 || item.name == "REVIEW.md" {
            continue;
        }
        let path = base.join(&item.rel_path);
        let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_file()
            || !path
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(&base)
        {
            return Err("产物路径发生变化，请重新核对".into());
        }
        if meta.len() > remaining {
            return Err("产物合计超过 64 MiB，无法完整核对".into());
        }
        let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut size = 0;
        loop {
            let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            size += n as u64;
            remaining = remaining
                .checked_sub(n as u64)
                .ok_or("产物在读取过程中增长，超出校验范围")?;
            hash.update(&buffer[..n]);
        }
        let after = file.metadata().map_err(|e| e.to_string())?;
        if size != meta.len()
            || size != after.len()
            || meta.modified().ok() != after.modified().ok()
        {
            return Err("产物正在写入，请稍后重新核对".into());
        }
        // 仅凭大小、路径和时间戳不能判断交付内容是否来自本轮。
        entries.push(digest((item.rel_path, hash.finalize().to_vec()))?);
    }
    entries.sort();
    Ok((entries.len(), entries.concat()))
}

pub(crate) fn begin(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    tool: &str,
    mode: &str,
    log: &Path,
    before: Option<Vec<u8>>,
) -> Result<i64> {
    let task = db::get_task(tx, id)?.ok_or("任务不存在")?;
    if task.status != "running" {
        return Err("任务不再执行".into());
    }
    let spec = Spec {
        definition: definition(&task)?,
        before,
        verified: None,
    };
    let run_id = db::insert_run(tx, id, tool, mode, &log.to_string_lossy())?;
    tx.execute(
        "UPDATE task_runs SET recovery_phase='executing', recovery_spec=?1 WHERE id=?2",
        params![
            serde_json::to_string(&spec).map_err(|e| e.to_string())?,
            run_id
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(run_id)
}

pub(crate) fn mark(conn: &Connection, run_id: i64, phase: &str) -> Result<()> {
    let changed = conn
        .execute(
            "UPDATE task_runs SET recovery_phase=?1 WHERE id=?2 AND NOT EXISTS
        (SELECT 1 FROM task_runs r WHERE r.task_id=task_runs.task_id AND r.id>?2)",
            params![phase, run_id],
        )
        .map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("运行轮次已变化，不能覆盖新进度".into());
    }
    Ok(())
}

pub(crate) fn verified(conn: &Connection, run_id: i64, root: &Path, task: &Task) -> Result<()> {
    let mut spec = read_spec(conn, run_id)?;
    spec.verified = inventory(root, task).ok().map(|(_, files)| files);
    conn.execute(
        "UPDATE task_runs SET recovery_spec=?1 WHERE id=?2",
        params![
            serde_json::to_string(&spec).map_err(|e| e.to_string())?,
            run_id
        ],
    )
    .map_err(|e| e.to_string())?;
    mark(conn, run_id, "verified")
}

fn read_spec(conn: &Connection, run_id: i64) -> Result<Spec> {
    let value: String = conn
        .query_row(
            "SELECT recovery_spec FROM task_runs WHERE id=?1",
            [run_id],
            |r| r.get(0),
        )
        .map_err(|_| "没有可核对的执行快照")?;
    serde_json::from_str(&value).map_err(|_| "执行快照不可用".to_string())
}

pub(crate) fn latest(conn: &Connection, id: &str) -> Result<(i64, String)> {
    conn.query_row(
        "SELECT id, COALESCE(recovery_phase, 'unknown') FROM task_runs WHERE task_id=?1 ORDER BY id DESC LIMIT 1",
        [id], |r| Ok((r.get(0)?,r.get(1)?)),
    ).optional().map_err(|e|e.to_string()).map(|record| record.unwrap_or((0, "unknown".into())))
}

pub(crate) fn guard_restart(conn: &Connection, task: &Task) -> Result<()> {
    if task.status == "failed" && latest(conn, &task.id)?.1 != "not_started" {
        return Err("上轮可能已执行部分操作，请先在任务详情核对产物和回执".into());
    }
    Ok(())
}

pub(crate) fn validate(
    conn: &Connection,
    task: &Task,
    run_id: i64,
    phase: &str,
    files: &[u8],
) -> Result<bool> {
    if !matches!(phase, "generated" | "verifying" | "verified") {
        return Err("未收到生成完成回执，不能跳过生成步骤".into());
    }
    let spec = read_spec(conn, run_id)?;
    if spec.definition != definition(task)? {
        return Err("任务内容、目录或执行要求已变化，不能沿用旧检查点".into());
    }
    let before = spec.before.ok_or("上轮产物基线不完整")?;
    let (prior, invalid_before) = before.as_chunks::<32>();
    let (current, invalid_after) = files.as_chunks::<32>();
    if !invalid_before.is_empty() || !invalid_after.is_empty() {
        return Err("检查点清单不完整，须重新核对".into());
    }
    let old: HashSet<_> = prior.iter().collect();
    if !current.iter().any(|entry| !old.contains(entry)) {
        return Err("未检测到本轮新交付，请先核查历史文件".into());
    }
    let already_verified = phase == "verified" && spec.verified.as_deref() == Some(files);
    Ok(!already_verified
        && task
            .verify_cmd
            .as_ref()
            .is_some_and(|cmd| !cmd.trim().is_empty()))
}

pub(crate) fn can_retry_cloud(reason: &str, side_effects: bool) -> bool {
    !side_effects && reason.starts_with("云端模型返回 HTTP 429 ")
}
