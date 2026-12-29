use rusqlite::{params, Connection, OptionalExtension};

use super::{now_string, TaskRun};

// --------------------------------------------------------------------- runs

pub fn insert_run(
    conn: &Connection,
    task_id: &str,
    tool_key: &str,
    mode: &str,
    log_path: &str,
) -> Result<i64, String> {
    conn.execute(
        "INSERT INTO task_runs (task_id, tool_key, mode, pid, exit_code, log_path, started_at, finished_at)
         VALUES (?1, ?2, ?3, NULL, NULL, ?4, ?5, NULL)",
        params![task_id, tool_key, mode, log_path, now_string()],
    )
    .map_err(|e| format!("写入执行记录失败: {e}"))?;
    Ok(conn.last_insert_rowid())
}

pub fn set_run_pid(conn: &Connection, run_id: i64, pid: u32) -> Result<(), String> {
    conn.execute(
        "UPDATE task_runs SET pid=?1 WHERE id=?2",
        params![pid as i64, run_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn latest_open_run(conn: &Connection, task_id: &str) -> Result<Option<i64>, String> {
    conn.query_row(
        "SELECT id FROM task_runs WHERE task_id=?1 AND finished_at IS NULL ORDER BY id DESC LIMIT 1",
        params![task_id],
        |row| row.get::<_, i64>(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn finish_run(conn: &Connection, run_id: i64, exit_code: i32) -> Result<(), String> {
    conn.execute(
        "UPDATE task_runs SET exit_code=?1, finished_at=?2 WHERE id=?3",
        params![exit_code, now_string(), run_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_task_runs(conn: &Connection, task_id: &str) -> Result<Vec<TaskRun>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, task_id, tool_key, mode, pid, exit_code, log_path, started_at, finished_at
             FROM task_runs WHERE task_id=?1 ORDER BY id DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![task_id], |row| {
            Ok(TaskRun {
                id: row.get(0)?,
                task_id: row.get(1)?,
                tool_key: row.get(2)?,
                mode: row.get(3)?,
                pid: row.get(4)?,
                exit_code: row.get(5)?,
                log_path: row.get(6)?,
                started_at: row.get(7)?,
                finished_at: row.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 外部执行来源（桌面 AI / MCP 客户端）遗留的进行中记录。
/// 这类执行不依赖应用进程，应用重启时任务很可能仍在 AI 应用里跑。
#[derive(Debug, Clone)]
pub struct ExternalRun {
    pub task_id: String,
    pub tool_key: String,
    pub mode: String,
    pub output_dir: Option<String>,
}

/// 应用启动或切换工作区时，把上次异常退出遗留的本地执行任务复位。
///
/// 只复位本应用自己拉起的 CLI 与云端执行：桌面 AI 与 MCP 客户端在应用退出后仍可能
/// 继续执行，把它们标成失败会与实际状态不符，还会关闭 run 记录导致 claimToken
/// 失效，AI 后续无法回传进度或提交完成。外部执行保留 running，由调用方接管。
pub fn reset_interrupted_tasks(conn: &Connection) -> Result<usize, String> {
    let now = now_string();
    // 先收尾失效的执行记录：CLI 是本应用的子进程，随应用退出而中断；
    // 非 running 任务上遗留的记录（含已结束任务的桌面 / MCP 记录）也一并关闭。
    conn.execute(
        "UPDATE task_runs SET exit_code=-1, finished_at=?1
         WHERE finished_at IS NULL
           AND (mode IN ('cli','cloud','cloud_llm') OR task_id NOT IN (SELECT id FROM tasks WHERE status='running'))",
        params![now],
    )
    .map_err(|e| format!("复位中断执行记录失败: {e}"))?;
    // 仍有未结束的外部执行记录时保留 running，其余复位为失败
    let changed = conn
        .execute(
            "UPDATE tasks SET status='failed', progress=0, updated_at=?1
             WHERE status='running'
               AND NOT EXISTS (
                 SELECT 1 FROM task_runs r
                 WHERE r.task_id=tasks.id AND r.finished_at IS NULL
                   AND r.mode IN ('desktop','mcp')
               )",
            params![now],
        )
        .map_err(|e| format!("复位中断任务失败: {e}"))?;
    Ok(changed)
}

/// 列出仍在外部执行中的任务，供应用启动后重新接管占位与产物监听
pub fn list_external_runs(conn: &Connection) -> Result<Vec<ExternalRun>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT t.id, COALESCE(r.tool_key, t.assigned_tool, 'mcp'), r.mode, t.output_dir
             FROM tasks t JOIN task_runs r ON r.task_id=t.id
             WHERE t.status='running' AND r.finished_at IS NULL
               AND r.mode IN ('desktop','mcp')
             ORDER BY r.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ExternalRun {
                task_id: row.get(0)?,
                tool_key: row.get(1)?,
                mode: row.get(2)?,
                output_dir: row.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}
