mod artifacts;
pub(crate) mod checkpoint;
mod cloud;
pub(crate) mod context;
mod desktop;
pub(crate) mod process;
mod usage;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::mpsc;

use crate::config::{ConfigBundle, ToolDef};
use crate::db::{self, Task};

pub(crate) use artifacts::read_artifact_in_dir;
pub use artifacts::{artifact_dir, list_artifacts, read_artifact, ArtifactInfo, ArtifactListing};
pub use context::{
    output_dir_for, prepare_context, prepare_context_with_limit, prepare_context_with_options,
};
pub use desktop::{adopt_external_runs, complete_desktop_task};
#[cfg(not(target_os = "windows"))]
pub use process::locate_executable;
pub use process::shell_command;
#[cfg(target_os = "macos")]
pub use process::{app_bundle_from_path, find_macos_app};
pub use usage::{
    parser_for_mode, AutoUsageParser, JsonUsageParser, ParsedUsage, TextUsageParser, Usage,
    UsageParser,
};

pub(crate) use context::{
    append_log, build_prompt, context_file_name, format_employee_context_section,
    recall_query_for_task, substitute, TemplateVars,
};
pub(crate) use desktop::{build_desktop_command, perform_auto_paste};
use desktop::{launch_desktop, release_desktop_slot, DesktopLaunchCtx};
pub(crate) use process::{
    apply_cli_model_override, build_cli_command, classify_cli_runtime_failure,
    claude_model_retry_candidates, is_claude_cli, mount_claude_mcp_config, stop_child_process,
    terminate_process_tree, CliRuntimeFailure,
};
use usage::{estimate_progress, parse_progress, publish_progress};

/// 后端向前端/系统推送事件的抽象，便于桌面端与命令行自检共用同一套执行器
pub trait EventSink: Send + Sync {
    fn log(&self, task_id: &str, line: &str);
    fn status(&self, task_id: &str, status: &str, progress: i64);
    fn notify(&self, title: &str, body: &str);
    fn output_changed(&self, _task_id: &str) {}
    fn chat_message_created(&self, _message: &db::ChatMessage) {}
    fn chat_message_updated(&self, _message: &db::ChatMessage) {}
    fn clipboard(&self, _text: &str) {}
    fn appearance_updated(&self, _payload: &serde_json::Value) {}
}

/// 统计当前运行中的真实任务数量（排除 `chat:` 前缀的群聊回复占位），
/// 避免群聊数字员工占满任务并发配额导致自己调用 `dispatch_task` 时被堵死。
pub fn active_task_count(running: &HashMap<String, RunningProc>) -> usize {
    running
        .keys()
        .filter(|key| !key.starts_with("chat:"))
        .count()
}

/// 规范化工作目录键，用于并发互斥比对（统一分隔符并去除尾部斜杠）
pub fn normalize_work_dir_key(dir: &str) -> String {
    let trimmed = dir.trim().replace('\\', "/");
    let stripped = trimmed.trim_end_matches('/');
    let base = if stripped.is_empty() {
        trimmed
    } else {
        stripped.to_string()
    };
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        base.to_lowercase()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        base
    }
}

/// 检查指定工作目录是否正被其他运行中的真实任务占用（排除 `chat:` 群聊占位与自身），
/// 返回占用该目录的任务 ID，用于防止多 CLI 任务并发改写同一本地仓库造成文件冲突。
pub fn work_dir_busy_by(
    running: &HashMap<String, RunningProc>,
    work_dir: &str,
    exclude_task_id: Option<&str>,
) -> Option<String> {
    let trimmed = work_dir.trim();
    if trimmed.is_empty() {
        return None;
    }
    let target = normalize_work_dir_key(trimmed);
    running.iter().find_map(|(key, proc)| {
        if key.starts_with("chat:") {
            return None;
        }
        if exclude_task_id == Some(key.as_str()) {
            return None;
        }
        let occupied = proc.work_dir.as_deref()?;
        if normalize_work_dir_key(occupied) == target {
            Some(key.clone())
        } else {
            None
        }
    })
}

/// 一次执行由谁发起。三种来源共享同一张占位表，但收尾路径完全不同：
/// CLI 靠子进程退出码、桌面靠用户手动确认、MCP 靠客户端的 complete/fail 回调。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    Cli,
    Cloud,
    Desktop,
    Mcp,
}

#[derive(Debug, Clone)]
pub struct RunningProc {
    pub pid: u32,
    pub tool_key: String,
    pub aborted: bool,
    pub kind: RunKind,
    /// 任务绑定的本地工作目录（用于同目录并发互斥，防止多任务同时写同一代码库）
    pub work_dir: Option<String>,
    /// 本次运行的唯一标识。桌面任务的监听线程只允许释放「自己那一轮」的占位，
    /// 否则用户完成任务后又重新派发时，旧监听线程超时会把新占位误删。
    pub token: Arc<()>,
    /// 中止即时唤醒句柄（watch 通道保证无遗漏唤醒），避免等待 2s ticker 轮询或漫长的 HTTP / 验收阻塞
    pub cancel: Arc<tokio::sync::watch::Sender<bool>>,
    /// 若本执行上下文派发了后台子任务（如群聊 cloud_llm 调 dispatch_task），记录以便联动中止
    pub child_task_ids: Vec<String>,
}

impl RunningProc {
    pub fn new(pid: u32, tool_key: String, kind: RunKind) -> Self {
        let (cancel_tx, _) = tokio::sync::watch::channel(false);
        Self {
            pid,
            tool_key,
            aborted: false,
            kind,
            work_dir: None,
            token: Arc::new(()),
            cancel: Arc::new(cancel_tx),
            child_task_ids: Vec::new(),
        }
    }

    pub fn with_work_dir(mut self, work_dir: Option<String>) -> Self {
        self.work_dir = work_dir
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self
    }

    pub fn with_token(mut self, token: Arc<()>) -> Self {
        self.token = token;
        self
    }
}

pub async fn wait_cancel(cancel: &tokio::sync::watch::Sender<bool>) {
    let mut rx = cancel.subscribe();
    let _ = rx.wait_for(|&v| v).await;
}

pub fn is_aborted(running: &Arc<Mutex<HashMap<String, RunningProc>>>, key: &str) -> bool {
    running
        .lock()
        .ok()
        .and_then(|map| map.get(key).map(|r| r.aborted))
        .unwrap_or(false)
}

pub fn register_child_task(
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    key: &str,
    task_id: &str,
) {
    if task_id.trim().is_empty() {
        return;
    }
    if let Ok(mut map) = running.lock() {
        if let Some(proc) = map.get_mut(key) {
            if !proc.child_task_ids.iter().any(|id| id == task_id) {
                proc.child_task_ids.push(task_id.to_string());
            }
        }
    }
}

struct StreamLine {
    stderr: bool,
    line: String,
}

async fn read_stream<R: AsyncRead + Unpin>(
    reader: R,
    stderr: bool,
    tx: mpsc::UnboundedSender<StreamLine>,
) {
    let mut lines = BufReader::new(reader).lines();
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                if tx.send(StreamLine { stderr, line }).is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

fn fail_before_spawn(
    db: &Arc<Mutex<Connection>>,
    task_id: &str,
    run_id: i64,
    log_path: &Path,
    sink: &Arc<dyn EventSink>,
    message: &str,
) {
    let mut queued = false;
    if let Ok(conn) = db.lock() {
        let _ = db::finish_run(&conn, run_id, -1);
        if checkpoint::mark(&conn, run_id, "not_started").is_ok() {
            if let Ok(Some(t)) = db::get_task(&conn, task_id) {
                if t.status == "running"
                    && t.auto_run
                    && t.retry_count < t.max_retries
                    && crate::projects::effective_mode(&conn, &t)
                        .is_ok_and(|mode| mode != "conservative")
                {
                    queued = db::increment_task_retry(&conn, task_id, message).is_ok();
                }
            }
        }
        if !queued {
            let _ = db::set_task_status(&conn, task_id, "failed", Some(0));
        }
    }
    if queued {
        crate::scheduler::wake_tasks();
    }
    append_log(log_path, &format!("[WorkSinan] {message}"));
    sink.log(task_id, &format!("[WorkSinan] {message}"));
    sink.status(task_id, if queued { "todo" } else { "failed" }, 0);
    sink.notify(
        if queued {
            "工具未启动，任务已排入重试"
        } else {
            "任务派发失败"
        },
        message,
    );
}

pub async fn dispatch(
    db_handle: Arc<Mutex<Connection>>,
    cfg_handle: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    task_id: String,
    tool_key_override: Option<String>,
    sink: Arc<dyn EventSink>,
) -> Result<(), String> {
    dispatch_checked(
        db_handle,
        cfg_handle,
        running,
        task_id,
        tool_key_override,
        sink,
        None,
    )
    .await
}

/// 原地重跑已完成或失败的任务（保留原任务 ID 与历史记录，不复制为新待办）
pub async fn rerun(
    db_handle: Arc<Mutex<Connection>>,
    cfg_handle: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    task_id: String,
    tool_key_override: Option<String>,
    sink: Arc<dyn EventSink>,
) -> Result<(), String> {
    dispatch_inner(
        db_handle,
        cfg_handle,
        running,
        task_id,
        tool_key_override,
        sink,
        None,
        true,
    )
    .await
}

pub(crate) async fn dispatch_checked(
    db_handle: Arc<Mutex<Connection>>,
    cfg_handle: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    task_id: String,
    tool_key_override: Option<String>,
    sink: Arc<dyn EventSink>,
    waiver: Option<crate::projects::Waiver>,
) -> Result<(), String> {
    dispatch_inner(
        db_handle,
        cfg_handle,
        running,
        task_id,
        tool_key_override,
        sink,
        waiver,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_inner(
    db_handle: Arc<Mutex<Connection>>,
    cfg_handle: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    task_id: String,
    tool_key_override: Option<String>,
    sink: Arc<dyn EventSink>,
    waiver: Option<crate::projects::Waiver>,
    allow_rerun: bool,
) -> Result<(), String> {
    let bundle = cfg_handle
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();
    let workspace_root = bundle.workspace_root.clone();

    if let Ok(map) = running.lock() {
        if map.contains_key(&task_id) {
            return Err("该任务已在执行中".to_string());
        }
    }

    let (task, employee, tool_key, tool, fallback_notice, cloud_cfg_opt) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        let mut task = db::get_task(&conn, &task_id)?.ok_or_else(|| "任务不存在".to_string())?;
        if allow_rerun {
            if !matches!(task.status.as_str(), "done" | "failed") {
                return Err("仅能重跑已完成或失败任务".into());
            }
            if task.blocked.is_some() {
                return Err("任务当前已阻塞，请先解除阻塞再重跑".into());
            }
            if task.clarification_question.is_some() {
                return Err("请先回复澄清问题后再重跑".into());
            }
            if db::latest_open_run(&conn, &task_id)?.is_some() {
                return Err("仍有未结束的执行，请先核对回执".into());
            }
        } else {
            if !matches!(task.status.as_str(), "todo" | "failed") {
                return Err("仅能派发待办或失败任务".into());
            }
            checkpoint::guard_restart(&conn, &task)?;
        }
        crate::projects::guard(&conn, &task, waiver.as_ref())?;
        crate::goal_engine::policy::admission(&conn, &task)?;
        let conservative = crate::projects::effective_mode(&conn, &task)? == "conservative";
        task.autonomy_mode = Some(crate::projects::effective_mode(&conn, &task)?);
        if conservative || !task.auto_run {
            task.max_retries = 0;
        }
        if conservative {
            task.auto_approve = false;
        }
        let employee = task
            .employee_id
            .as_deref()
            .and_then(|eid| db::get_employee(&conn, eid).ok().flatten());
        let emp_cloud = employee
            .as_ref()
            .is_some_and(|e| e.runtime_mode == "cloud_llm");
        let key = tool_key_override
            .or_else(|| task.assigned_tool.clone())
            .or_else(|| emp_cloud.then(|| crate::config::CLOUD_LLM_TOOL_KEY.to_string()))
            .ok_or_else(|| "请先为任务选择 AI 工具".to_string())?;

        if key == crate::config::CLOUD_LLM_TOOL_KEY {
            let cloud_cfg = crate::cloud_llm::load_config(&workspace_root);
            if !cloud_cfg.is_chat_ready() {
                return Err(
                    "尚未配置云端大模型，请先前往「系统设置 → 云端大模型」配置服务地址、模型与密钥"
                        .to_string(),
                );
            }
            let virtual_tool = ToolDef {
                name: format!("云端大模型 ({})", cloud_cfg.model),
                mode: "cloud".to_string(),
                executable: cloud_cfg.model.clone(),
                args_template: Vec::new(),
                context_file: Some("AGENTS.md".to_string()),
                quota: None,
                mcp_enabled: false,
                auto_paste: false,
                auto_submit: false,
                auto_paste_delay_ms: None,
                mcp_short_prompt: false,
                usage_format: None,
                usage_aggregate: None,
                fallback_tools: Vec::new(),
                timeout_seconds: None,
            };
            (task, employee, key, virtual_tool, None, Some(cloud_cfg))
        } else {
            let mut selected_key = key;
            let mut selected_tool = bundle
                .tools
                .tools
                .get(&selected_key)
                .cloned()
                .ok_or_else(|| format!("工具配置不存在: {selected_key}"))?;
            let mut fallback_notice: Option<String> = None;
            let check = db::evaluate_quota(&conn, &selected_key, &selected_tool)?;
            if check.level == "exceeded" {
                if conservative {
                    return Err("保守模式下请手动选择其他已授权工具".into());
                }
                if let Some((fb_key, fb_tool)) = pick_fallback_cli_tool(
                    &conn,
                    &bundle.tools.tools,
                    &selected_tool.fallback_tools,
                    &[],
                ) {
                    fallback_notice = Some(format!(
                        "{} 额度已超限（{}），已自动降级切换为 {}",
                        selected_tool.name, check.message, fb_tool.name
                    ));
                    selected_key = fb_key;
                    selected_tool = fb_tool;
                } else {
                    return Err(format!(
                        "{} 额度已超限（{}），且无可用降级工具，请更换工具或重置统计",
                        selected_tool.name, check.message
                    ));
                }
            } else if !conservative
                && task.retry_count >= 1
                && !selected_tool.fallback_tools.is_empty()
            {
                // 自愈故障切换：非保守模式下重试时，若上一轮使用当前工具异常退出，自动轮换至健康备用 CLI 工具
                if let Ok(runs) = db::list_task_runs(&conn, &task.id) {
                    let prev_failed_same_tool = runs
                        .iter()
                        .find(|r| r.finished_at.is_some() || r.exit_code.is_some())
                        .is_some_and(|r| {
                            r.tool_key.as_deref() == Some(selected_key.as_str())
                                && r.exit_code.is_some_and(|c| c != 0)
                        });
                    if prev_failed_same_tool {
                        let mut failed_keys: Vec<String> = Vec::new();
                        for r in &runs {
                            if r.exit_code.is_some_and(|c| c != 0) {
                                if let Some(k) = r.tool_key.as_deref() {
                                    if !failed_keys.iter().any(|x| x == k) {
                                        failed_keys.push(k.to_string());
                                    }
                                }
                            }
                        }
                        if let Some((fb_key, fb_tool)) = pick_fallback_cli_tool(
                            &conn,
                            &bundle.tools.tools,
                            &selected_tool.fallback_tools,
                            &failed_keys,
                        ) {
                            fallback_notice = Some(format!(
                                "{} 上一轮执行异常（第 {} 次重试），已自动切换备用工具 {}",
                                selected_tool.name, task.retry_count, fb_tool.name
                            ));
                            selected_key = fb_key;
                            selected_tool = fb_tool;
                        }
                    }
                }
            }
            if selected_tool.mode != "cli" && selected_tool.mode != "desktop" {
                return Err(format!(
                    "工具 {} 的 mode 配置无效: {}",
                    selected_tool.name, selected_tool.mode
                ));
            }
            (
                task,
                employee,
                selected_key,
                selected_tool,
                fallback_notice,
                None,
            )
        }
    };

    if tool.mode == "cli" {
        if let Some(ref wd) = task.work_dir {
            if let Ok(map) = running.lock() {
                if let Some(busy_id) = work_dir_busy_by(&map, wd, Some(&task_id)) {
                    let short_busy: String = busy_id.chars().take(8).collect();
                    return Err(format!(
                        "工作目录 {wd} 正被其他运行中任务（{short_busy}）占用，请等待完成后再派发"
                    ));
                }
            }
        }
    }

    crate::knowledge::on_demand(&db_handle, &cfg_handle, &task.title).await;
    let query_embedding = if bundle.tools.scheduler.auto_context_limit > 0
        && !db_handle
            .lock()
            .map_err(|_| "数据库不可用")
            .and_then(|c| crate::projects::has_projects(&c).map_err(|_| "项目范围不可用"))?
    {
        let recall_query = recall_query_for_task(&task);
        crate::advisor::try_embed_query(&workspace_root, &recall_query).await
    } else {
        None
    };
    let context_file = context_file_name(&tool);
    let mut sources = Vec::new();
    let (out_dir, context_path) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        context::prepare_dispatch_context(
            &workspace_root,
            &conn,
            &task,
            &context_file,
            bundle.tools.scheduler.auto_context_limit,
            query_embedding
                .as_ref()
                .map(|(m, v)| (m.as_str(), v.as_slice())),
            &mut sources,
        )?
    };
    let log_path = out_dir.join("run.log");
    let run_dir = task
        .work_dir
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| out_dir.clone());
    if !run_dir.is_dir() {
        return Err(format!(
            "本地工作目录不存在或不可访问：{}",
            run_dir.display()
        ));
    }

    let local_mode = if cloud_cfg_opt.is_some() {
        Some("cloud")
    } else if tool.mode == "desktop" {
        None
    } else {
        Some("cli")
    };
    let baseline = if local_mode.is_some() {
        let root = workspace_root.clone();
        let mut snapshot = task.clone();
        snapshot.output_dir = Some(out_dir.to_string_lossy().into_owned());
        tokio::task::spawn_blocking(move || checkpoint::inventory(&root, &snapshot))
            .await
            .ok()
            .and_then(Result::ok)
            .map(|(_, fingerprint)| fingerprint)
    } else {
        None
    };

    let local_run_id = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        {
            let current = db::get_task(&conn, &task_id)?.ok_or("任务已删除")?;
            if crate::projects::effective_mode(&conn, &current)?
                != task.autonomy_mode.as_deref().unwrap_or("smart")
            {
                return Err("自治模式已变化，请重新派发".into());
            }
            crate::projects::guard(&conn, &current, waiver.as_ref())?;
            if current.revision != task.revision
                || current.status != task.status
                || current.updated_at != task.updated_at
                || current.goal_id != task.goal_id
            {
                return Err("任务已发生变更，请刷新".into());
            }
            crate::goal_engine::policy::admission(&conn, &current)?;
        }
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        if allow_rerun {
            // 先原地切回 todo（触发器自动清理过期知识库引用与 completed_at 并递增 revision），再派发为 running
            let now = db::now_string();
            let changed = tx
                .execute(
                    "UPDATE tasks
                     SET status='todo', progress=0, review_note=NULL, reviewed_at=NULL, retry_count=0, updated_at=?1
                     WHERE id=?2 AND status IN ('done','failed') AND revision=?3 AND blocked IS NULL AND clarification_question IS NULL",
                    rusqlite::params![now, task_id, task.revision],
                )
                .map_err(|e| format!("重置任务状态失败: {e}"))?;
            if changed != 1 {
                return Err("任务已发生变更，请刷新".into());
            }
            tx.execute(
                "INSERT INTO task_events(task_id,action,revision,detail,created_at) VALUES(?1,'rerun',?2,?3,?4)",
                rusqlite::params![task_id, task.revision + 1, task.status, now],
            )
            .map_err(|e| e.to_string())?;
        }
        crate::knowledge::replace_task_sources(&tx, &task, &sources)?;
        db::set_task_dispatch(&tx, &task_id, &tool_key, &out_dir.to_string_lossy())?;
        if let Some(w) = &waiver {
            tx.execute("INSERT INTO task_events(task_id,action,revision,detail,created_at) VALUES(?1,'waiver',?2,?3,?4)",rusqlite::params![task_id,w.revision,serde_json::json!({"reason":w.reason,"dependencies":w.dependencies}).to_string(),db::now_string()]).map_err(|e|e.to_string())?;
        }
        // 派发、放行与本轮检查点同一事务登记，异常退出不能沿用上轮产物。
        let id = local_mode
            .map(|mode| checkpoint::begin(&tx, &task_id, &tool_key, mode, &log_path, baseline))
            .transpose()?;
        tx.commit().map_err(|e| e.to_string())?;
        id
    };

    append_log(
        &log_path,
        &format!(
            "\n========== {} | 工具: {} ({}) | 模式: {} ==========",
            db::now_string(),
            tool.name,
            tool_key,
            tool.mode
        ),
    );
    let prompt = build_prompt(&task, &context_path, &out_dir, Some(&workspace_root));
    let vars = TemplateVars {
        prompt: prompt.clone(),
        output_dir: out_dir.to_string_lossy().to_string(),
        workspace_root: workspace_root.to_string_lossy().to_string(),
        // 与配置文档约定保持一致：{context_file} 展开为上下文文件的绝对路径
        context_file: context_path.to_string_lossy().to_string(),
        task_id: task.id.clone(),
        title: task.title.clone(),
        // 未指定本地目录时回退到产物目录，保证模板里的 {work_dir} 永远指向有效路径
        work_dir: run_dir.to_string_lossy().to_string(),
    };

    sink.log(
        &task_id,
        &format!(
            "[WorkSinan] 已生成上下文 {}，产物目录 {}，AI 工作目录 {}",
            context_path.display(),
            out_dir.display(),
            run_dir.display()
        ),
    );
    append_log(
        &log_path,
        &format!(
            "[WorkSinan] 上下文文件: {} | AI 工作目录: {}",
            context_path.display(),
            run_dir.display()
        ),
    );
    if let Some(notice) = fallback_notice {
        append_log(&log_path, &format!("[WorkSinan] {notice}"));
        sink.log(&task_id, &format!("[WorkSinan] {notice}"));
        let notify_title = if notice.contains("额度已超限") {
            "工具额度自动降级"
        } else {
            "故障自愈工具切换"
        };
        sink.notify(notify_title, &notice);
    }
    sink.status(&task_id, "running", 5);

    if let Some(cloud_cfg) = cloud_cfg_opt {
        return cloud::launch_cloud(cloud::CloudLaunchCtx {
            run_id: local_run_id.ok_or("云端轮次未登记")?,
            task,
            employee,
            cloud_cfg,
            workspace_root,
            out_dir,
            run_dir,
            context_path,
            log_path,
            db_handle,
            cfg_handle: cfg_handle.clone(),
            running,
            sink,
        });
    }

    if tool.mode == "desktop" {
        return launch_desktop(DesktopLaunchCtx {
            task: &task,
            tool: &tool,
            tool_key: &tool_key,
            vars: &vars,
            workspace_root: &workspace_root,
            out_dir: &out_dir,
            log_path: &log_path,
            db_handle: &db_handle,
            running: &running,
            sink: &sink,
        });
    }

    let run_id = local_run_id.ok_or("CLI 轮次未登记")?;

    let base_args: Vec<String> = tool
        .args_template
        .iter()
        .map(|a| substitute(a, &vars))
        .collect();
    let args = augment_cli_args(
        &tool.executable,
        base_args,
        &workspace_root,
        &task.attachments,
    );
    let mut cmd = build_cli_command(&tool, &args);
    // 指定了本地工作目录时，让 AI 工具直接以该项目为工作根目录，才能按任务读写代码
    cmd.current_dir(&run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let proc_entry =
        RunningProc::new(0, tool_key.clone(), RunKind::Cli).with_work_dir(task.work_dir.clone());
    let cancel = proc_entry.cancel.clone();
    if let Ok(mut map) = running.lock() {
        map.insert(task_id.clone(), proc_entry);
    }

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            if let Ok(mut map) = running.lock() {
                map.remove(&task_id);
            }
            let message = format!("启动子进程失败: {e}");
            fail_before_spawn(&db_handle, &task_id, run_id, &log_path, &sink, &message);
            return Err(message);
        }
    };

    let pid = child.id().unwrap_or(0);
    if pid > 0 {
        if let Ok(conn) = db_handle.lock() {
            let _ = db::set_run_pid(&conn, run_id, pid);
        }
    }
    if let Ok(mut map) = running.lock() {
        if let Some(proc) = map.get_mut(&task_id) {
            proc.pid = pid;
        }
    }

    append_log(&log_path, &format!("[WorkSinan] 子进程 PID: {pid}"));

    let timeout_seconds = tool
        .timeout_seconds
        .unwrap_or(bundle.tools.scheduler.default_timeout_seconds);
    let ctx = CliMonitorCtx {
        task_id: task_id.clone(),
        title: task.title.clone(),
        tool_key: tool_key.clone(),
        usage_mode: tool.usage_format.clone(),
        tool: tool.clone(),
        run_id,
        pid,
        out_dir: out_dir.clone(),
        run_dir: run_dir.clone(),
        verify_cmd: task.verify_cmd.clone(),
        auto_approve: task.auto_approve,
        workspace_root,
        timeout_seconds,
        employee_id: task.employee_id.clone(),
        goal_id: task.goal_id.clone(),
        source_group_id: task.source_group_id.clone(),
        source_message_id: task.source_message_id.clone(),
        log_path: log_path.clone(),
        db_handle: db_handle.clone(),
        running: running.clone(),
        cancel,
        sink: sink.clone(),
    };

    tokio::spawn(async move {
        monitor_cli(&mut child, ctx).await;
    });

    Ok(())
}

struct CliMonitorCtx {
    task_id: String,
    title: String,
    tool_key: String,
    usage_mode: Option<String>,
    tool: ToolDef,
    run_id: i64,
    pid: u32,
    out_dir: PathBuf,
    run_dir: PathBuf,
    verify_cmd: Option<String>,
    auto_approve: bool,
    workspace_root: PathBuf,
    timeout_seconds: u64,
    employee_id: Option<String>,
    goal_id: Option<String>,
    source_group_id: Option<String>,
    source_message_id: Option<String>,
    log_path: PathBuf,
    db_handle: Arc<Mutex<Connection>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    cancel: Arc<tokio::sync::watch::Sender<bool>>,
    sink: Arc<dyn EventSink>,
}

/// 执行任务配置的自动验收门禁命令（最多等待 600 秒，支持实时手动中止并整组回收子进程）
pub(crate) async fn run_verify_command(
    run_dir: &Path,
    cmd_line: &str,
    log_path: &Path,
    task_id: &str,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    cancel: &tokio::sync::watch::Sender<bool>,
    sink: &Arc<dyn EventSink>,
) -> Result<(), String> {
    if is_aborted(running, task_id) {
        return Err("自动验收已被手动中止".to_string());
    }
    let header = format!("[WorkSinan] 开始自动验收门禁：{cmd_line}");
    append_log(log_path, &header);
    sink.log(task_id, &header);

    let mut cmd = shell_command(cmd_line);
    cmd.current_dir(run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("启动验收命令失败: {e}"))?;
    let verify_pid = child.id().unwrap_or(0);
    if let Ok(mut map) = running.lock() {
        if let Some(proc) = map.get_mut(task_id) {
            proc.pid = verify_pid;
        }
    }
    if is_aborted(running, task_id) {
        let _ = stop_child_process(&mut child, verify_pid).await;
        return Err("自动验收已被手动中止".to_string());
    }

    let (tx, mut rx) = mpsc::unbounded_channel::<StreamLine>();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        tokio::spawn(async move { read_stream(stdout, false, tx).await });
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        tokio::spawn(async move { read_stream(stderr, true, tx).await });
    }
    drop(tx);

    let mut recent: std::collections::VecDeque<String> =
        std::collections::VecDeque::with_capacity(24);
    let timeout = tokio::time::sleep(Duration::from_secs(600));
    tokio::pin!(timeout);
    let mut timed_out = false;
    let mut aborted_now = false;

    loop {
        tokio::select! {
            item = rx.recv() => {
                let Some(item) = item else { break };
                let trimmed = item.line.trim();
                if !trimmed.is_empty() {
                    if recent.len() >= 20 {
                        recent.pop_front();
                    }
                    recent.push_back(item.line.clone());
                    let tagged = format!("[verify] {}", item.line);
                    append_log(log_path, &tagged);
                    sink.log(task_id, &tagged);
                }
            }
            _ = wait_cancel(cancel) => {
                aborted_now = true;
                break;
            }
            _ = &mut timeout => {
                timed_out = true;
                break;
            }
        }
    }

    if aborted_now || is_aborted(running, task_id) {
        let _ = stop_child_process(&mut child, verify_pid).await;
        return Err("自动验收已被手动中止".to_string());
    }
    if timed_out {
        let _ = stop_child_process(&mut child, verify_pid).await;
        return Err("自动验收命令执行超过 10 分钟，已超时中止".to_string());
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("等待验收命令退出失败: {e}"))?;
    if status.success() {
        let ok_msg = "[WorkSinan] 自动验收门禁通过";
        append_log(log_path, ok_msg);
        sink.log(task_id, ok_msg);
        Ok(())
    } else {
        let code = status.code().unwrap_or(-1);
        let excerpt = recent.into_iter().collect::<Vec<_>>().join("\n");
        Err(format!(
            "自动验收命令 `{cmd_line}` 失败（退出码 {code}）：\n{excerpt}"
        ))
    }
}

/// 执行长期目标里程碑的独立验收门禁命令（带超时保护与整组进程回收）
pub async fn run_milestone_verify_command(
    run_dir: &Path,
    cmd_line: &str,
    timeout_secs: u64,
) -> Result<String, String> {
    let mut cmd = shell_command(cmd_line);
    cmd.current_dir(run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动里程碑验收命令失败: {e}"))?;
    let verify_pid = child.id().unwrap_or(0);

    let (tx, mut rx) = mpsc::unbounded_channel::<StreamLine>();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        tokio::spawn(async move { read_stream(stdout, false, tx).await });
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        tokio::spawn(async move { read_stream(stderr, true, tx).await });
    }
    drop(tx);

    let mut recent: std::collections::VecDeque<String> =
        std::collections::VecDeque::with_capacity(24);
    let effective_timeout = timeout_secs.max(5);
    let timeout = tokio::time::sleep(Duration::from_secs(effective_timeout));
    tokio::pin!(timeout);
    let mut timed_out = false;

    loop {
        tokio::select! {
            item = rx.recv() => {
                let Some(item) = item else { break };
                let trimmed = item.line.trim();
                if !trimmed.is_empty() {
                    if recent.len() >= 20 {
                        recent.pop_front();
                    }
                    recent.push_back(item.line);
                }
            }
            _ = &mut timeout => {
                timed_out = true;
                break;
            }
        }
    }

    if timed_out {
        let _ = stop_child_process(&mut child, verify_pid).await;
        return Err(format!(
            "里程碑验收命令 `{cmd_line}` 执行超过 {effective_timeout} 秒，已超时中止"
        ));
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("等待里程碑验收命令退出失败: {e}"))?;
    let excerpt = recent.into_iter().collect::<Vec<_>>().join("\n");
    if status.success() {
        Ok(excerpt)
    } else {
        let code = status.code().unwrap_or(-1);
        Err(format!(
            "里程碑验收命令 `{cmd_line}` 失败（退出码 {code}）：\n{excerpt}"
        ))
    }
}

async fn monitor_cli(child: &mut tokio::process::Child, ctx: CliMonitorCtx) {
    let CliMonitorCtx {
        task_id,
        title,
        tool_key,
        usage_mode,
        tool,
        run_id,
        pid,
        out_dir,
        run_dir,
        verify_cmd,
        auto_approve,
        workspace_root,
        timeout_seconds,
        employee_id,
        goal_id,
        source_group_id,
        source_message_id,
        log_path,
        db_handle,
        running,
        cancel,
        sink,
    } = ctx;
    let usage_parser = parser_for_mode(usage_mode.as_deref());
    let (tx, mut rx) = mpsc::unbounded_channel::<StreamLine>();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        tokio::spawn(async move { read_stream(stdout, false, tx).await });
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        tokio::spawn(async move { read_stream(stderr, true, tx).await });
    }
    drop(tx);

    let mut cumulative = Usage::default();
    let mut incremental = Usage::default();
    let mut usage_source = "unavailable";
    let usage_aggregate = tool
        .usage_aggregate
        .clone()
        .unwrap_or_else(|| "last".to_string());
    let mut last_progress: i64 = 5;
    let started = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_secs(2));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut timed_out = false;
    let mut aborted_in_loop = is_aborted(&running, &task_id);
    let mut recent_lines: std::collections::VecDeque<String> =
        std::collections::VecDeque::with_capacity(16);

    if !aborted_in_loop {
        loop {
            tokio::select! {
                item = rx.recv() => {
                    let Some(item) = item else { break };
                    let line = if item.stderr {
                        format!("[stderr] {}", item.line)
                    } else {
                        item.line
                    };
                    append_log(&log_path, &line);
                    sink.log(&task_id, &line);
                    if recent_lines.len() >= 15 {
                        recent_lines.pop_front();
                    }
                    recent_lines.push_back(line.clone());

                    if let Some(parsed) = usage_parser.parse_line(&line) {
                        if !parsed.cumulative.is_empty() {
                            cumulative.merge(parsed.cumulative);
                        }
                        if !parsed.incremental.is_empty() {
                            incremental.add(parsed.incremental);
                        }
                        usage_source = parsed.source;
                    }
                    if let Some(progress) = parse_progress(&line) {
                        if progress > last_progress && progress < 100 {
                            last_progress = progress;
                            publish_progress(&db_handle, &sink, &task_id, progress);
                        }
                    }
                }
                _ = wait_cancel(&cancel) => {
                    aborted_in_loop = true;
                    let msg = "[WorkSinan] 收到中止指令，正在结束子进程…";
                    append_log(&log_path, msg);
                    sink.log(&task_id, msg);
                    break;
                }
                _ = ticker.tick() => {
                    // 兜底检查中止标志，防止极少数竞态下错过唤醒
                    if is_aborted(&running, &task_id) {
                        aborted_in_loop = true;
                        let msg = "[WorkSinan] 收到中止指令，正在结束子进程…";
                        append_log(&log_path, msg);
                        sink.log(&task_id, msg);
                        break;
                    }
                    if timeout_seconds > 0 && started.elapsed().as_secs() >= timeout_seconds {
                        timed_out = true;
                        let msg = format!("[WorkSinan] 任务执行超过 {timeout_seconds} 秒，已触发超时熔断");
                        append_log(&log_path, &msg);
                        sink.log(&task_id, &msg);
                        break;
                    }
                    let estimated = estimate_progress(started.elapsed());
                    if estimated > last_progress {
                        last_progress = estimated;
                        publish_progress(&db_handle, &sink, &task_id, estimated);
                    }
                }
            }
        }
    }

    let exit_code = if aborted_in_loop || timed_out || is_aborted(&running, &task_id) {
        stop_child_process(child, pid).await
    } else {
        child.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1)
    };

    // CLI 正常退出时，如配置了自动验收命令则在工作目录执行门禁检查；
    // 期间保留 running 占位以支持用户随时中止验收子进程。
    let mut verify_error: Option<String> = None;
    if !is_aborted(&running, &task_id) && !timed_out && exit_code == 0 {
        let generation = db_handle
            .lock()
            .map_err(|_| "数据库不可用".to_string())
            .and_then(|c| checkpoint::mark(&c, run_id, "generated"));
        if let Err(err) = generation {
            verify_error = Some(err);
        } else if let Some(cmd) = verify_cmd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            publish_progress(&db_handle, &sink, &task_id, 95);
            let started = db_handle
                .lock()
                .map_err(|_| "数据库不可用".to_string())
                .and_then(|c| checkpoint::mark(&c, run_id, "verifying"));
            verify_error = match started {
                Err(err) => Some(err),
                Ok(()) => {
                    run_verify_command(&run_dir, cmd, &log_path, &task_id, &running, &cancel, &sink)
                        .await
                        .and_then(|()| {
                            let conn = db_handle.lock().map_err(|_| "数据库不可用")?;
                            let current = db::get_task(&conn, &task_id)?.ok_or("任务不存在")?;
                            checkpoint::verified(&conn, run_id, &workspace_root, &current)
                        })
                        .err()
                }
            };
        }
    }

    let aborted = is_aborted(&running, &task_id);
    if let Ok(mut map) = running.lock() {
        map.remove(&task_id);
    }

    // 有效产物校验：CLI 退出码为 0 时仍须在产物目录留下至少一个非空交付文件（如 RESULT.md），
    // 防止因权限受阻、环境缺失等静默空跑后误标为「待审核 / 已完成」。
    let artifact_error: Option<String> = if !aborted
        && !timed_out
        && exit_code == 0
        && verify_error.is_none()
        && !artifacts::has_deliverable_artifact(&out_dir)
    {
        Some(
            "CLI 退出码为 0，但产物目录未生成任何有效交付文件（如 RESULT.md），判定执行失败，请查看运行日志排查权限或环境问题"
                .to_string(),
        )
    } else {
        None
    };

    let failure_reason: Option<String> = if aborted {
        None
    } else if timed_out {
        Some(format!("执行超过 {timeout_seconds} 秒触发超时熔断"))
    } else if exit_code != 0 {
        let tail = recent_lines.iter().cloned().collect::<Vec<_>>().join("\n");
        Some(format!(
            "CLI 执行失败（退出码 {exit_code}），最近日志：\n{tail}"
        ))
    } else if verify_error.is_some() {
        verify_error
    } else {
        artifact_error
    };

    // CLI 已启动后退出码不能证明它没有改文件、发送消息或创建工作单。
    let (status, progress) = if aborted || failure_reason.is_some() {
        ("failed", last_progress)
    } else if auto_approve
        && db_handle
            .lock()
            .is_ok_and(|c| !crate::knowledge::needs_review(&c, &task_id))
    {
        ("done", 100)
    } else {
        ("waiting_review", 100)
    };

    let usage = if usage_aggregate == "sum" {
        if !incremental.is_empty() {
            incremental
        } else {
            cumulative
        }
    } else if !cumulative.is_empty() {
        cumulative
    } else {
        incremental
    };
    let final_usage_source = if usage.is_empty() {
        "unavailable"
    } else {
        usage_source
    };
    let quota_check = if let Ok(conn) = db_handle.lock() {
        let _ = db::finish_run(&conn, run_id, exit_code);
        let _ = db::add_run_quota_log(
            &conn,
            Some(run_id),
            &tool_key,
            Some(&task_id),
            usage.input_tokens,
            usage.output_tokens,
            usage.cost_usd,
            1,
            final_usage_source,
        );
        let total_cli_tokens = usage.input_tokens.saturating_add(usage.output_tokens);
        if let Some(ref gid) = goal_id {
            if total_cli_tokens > 0 {
                let _ = db::consume_goal_token_budget(
                    &conn,
                    gid,
                    total_cli_tokens,
                    &db::today_date_string(),
                );
            }
        }
        {
            if status == "done" && auto_approve {
                if let Err(err) = db::auto_complete(&conn, &task_id, "自动验收通过") {
                    eprintln!("自动验收未生效: {err}");
                }
            } else {
                let _ = db::set_task_status(&conn, &task_id, status, Some(progress));
                // 失败时把最新失败原因写入备注，避免卡片残留上一轮重试的过期报错
                if status == "failed" && !aborted {
                    if let Some(ref reason) = failure_reason {
                        let summary_note: String = reason.chars().take(260).collect();
                        let _ = db::set_task_review_note(&conn, &task_id, &summary_note);
                    }
                }
                // 微反思钩子：CLI 非手动中止且耗尽重试后仍失败时，自动沉淀一条待确认的避坑经验
                if status == "failed" && !aborted {
                    if let Some(ref reason) = failure_reason {
                        let first_line = reason
                            .lines()
                            .find(|l| !l.trim().is_empty())
                            .unwrap_or("执行异常")
                            .trim();
                        let clipped: String = first_line.chars().take(120).collect();
                        let scope_key = db::get_task(&conn, &task_id)
                            .ok()
                            .flatten()
                            .and_then(|t| t.work_dir.or_else(|| t.tags.into_iter().next()))
                            .unwrap_or_default();
                        let entry = format!(
                            "任务「{title}」使用 {tool_key} 执行失败（{clipped}），下次执行前需先核对环境或拆小步骤"
                        );
                        let _ = db::upsert_memory_item(
                            &conn,
                            "workflow",
                            &scope_key,
                            "执行失败教训",
                            &entry,
                            vec![task_id.clone()],
                            0.7,
                            "pending_confirm",
                        );
                    }
                }
            }
        }
        db::evaluate_quota(&conn, &tool_key, &tool).ok()
    } else {
        None
    };
    if let Some(check) = quota_check.as_ref() {
        notify_quota_threshold(&sink, &tool_key, &tool.name, check);
    }

    let summary = format!(
        "[WorkSinan] 执行结束：退出码 {exit_code}，状态 {status}，token 输入 {} / 输出 {}，预估费用 ${:.4}",
        usage.input_tokens, usage.output_tokens, usage.cost_usd
    );
    append_log(&log_path, &summary);
    sink.log(&task_id, &summary);
    sink.status(&task_id, status, progress);
    crate::scheduler::wake_tasks();

    if aborted {
        sink.notify("任务已中止", &format!("「{title}」已手动中止"));
    } else if status == "done" {
        sink.notify(
            "任务已自动验收完成",
            &format!("「{title}」已通过自动验收并归档"),
        );
    } else if status == "waiting_review" {
        sink.notify("任务执行完成", &format!("「{title}」已完成，等待审核产物"));
    } else {
        let detail = failure_reason
            .as_deref()
            .and_then(|s| s.lines().next())
            .unwrap_or("请查看运行日志");
        sink.notify("任务执行失败", &format!("「{title}」{detail}"));
    }

    // 若该任务源自某个群聊，且触发它的群聊消息已经结束（长耗时后台任务），
    // 自动向原群组补发一条简洁的执行结果汇报，避免任务跑完后群里无声无息。
    if !aborted {
        if let Some(group_id) = source_group_id {
            let reply_still_running = source_message_id.as_deref().is_some_and(|mid| {
                let key = format!("chat:{mid}");
                running
                    .lock()
                    .map(|m| m.contains_key(&key))
                    .unwrap_or(false)
            });
            if !reply_still_running {
                let short_tid: String = task_id.chars().take(8).collect();
                let status_label = match status {
                    "done" => "已完成",
                    "waiting_review" => "已完成（待审核）",
                    _ => "执行失败",
                };
                let result_excerpt = if status == "done" || status == "waiting_review" {
                    fs::read_to_string(out_dir.join("RESULT.md"))
                        .ok()
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .map(|t| {
                            let clipped: String = t.chars().take(1200).collect();
                            format!("\n\n{clipped}")
                        })
                        .unwrap_or_default()
                } else {
                    failure_reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| {
                            let clipped: String = s.chars().take(500).collect();
                            format!("\n\n失败原因：{clipped}")
                        })
                        .unwrap_or_default()
                };
                let content = format!(
                    "后台任务「{title}」（`{short_tid}`）**{status_label}**。{result_excerpt}"
                );
                let final_msg_status = if status == "failed" { "failed" } else { "done" };
                if let Ok(conn) = db_handle.lock() {
                    let task_scope = db::get_task(&conn, &task_id).ok().flatten();
                    let topic_id = task_scope.as_ref().and_then(|t| t.topic_id.clone());
                    let scope_ok = task_scope.as_ref().is_some_and(|t| {
                        db::chat_topics::source(&conn, &group_id, topic_id.as_deref())
                            .is_ok_and(|topic| topic.map(|t| t.project_id) == t.project_id)
                    });
                    if !scope_ok {
                        return;
                    }
                    if let Some(mid) = source_message_id.as_deref() {
                        // 原群聊消息若已被用户手动中止或删除，不再回写或补发新消息
                        if let Some(existing) = db::get_chat_message(&conn, mid).ok().flatten() {
                            if existing.status != "cancelled"
                                && existing.topic_id == topic_id
                                && existing.group_id == group_id
                            {
                                let mut linked = existing.linked_task_ids;
                                if !linked.iter().any(|x| x == &task_id) {
                                    linked.push(task_id.clone());
                                }
                                if let Some(updated) = db::update_chat_message(
                                    &conn,
                                    mid,
                                    &content,
                                    final_msg_status,
                                    &linked,
                                    &existing.tool_calls_log,
                                )
                                .ok()
                                .flatten()
                                {
                                    sink.chat_message_updated(&updated);
                                }
                            }
                        }
                    } else {
                        let now = db::now_string();
                        let (sender_type, sender_id) = match employee_id {
                            Some(eid) if !eid.trim().is_empty() => ("employee".to_string(), eid),
                            _ => ("system".to_string(), "system".to_string()),
                        };
                        let report = db::ChatMessage {
                            topic_id,
                            id: uuid::Uuid::new_v4().to_string(),
                            group_id,
                            sender_type,
                            sender_id,
                            content,
                            mentions: Vec::new(),
                            reply_to_id: None,
                            linked_task_ids: vec![task_id.clone()],
                            tool_calls_log: Vec::new(),
                            attachments: Vec::new(),
                            status: final_msg_status.to_string(),
                            created_at: now.clone(),
                            updated_at: now,
                        };
                        if db::insert_chat_message(&conn, &report).is_ok() {
                            sink.chat_message_created(&report);
                        }
                    }
                }
            }
        }
    }
}

/// 中止任务。
/// - CLI 任务：立刻标记 `aborted`、唤醒等待协程（含验收阶段）、温和终止整棵进程树，并同步将库状态置为 `failed`；
/// - 桌面 / MCP 任务：释放占位并标记 `failed`；
/// - 僵尸状态兜底：若内存中已无占位但库里仍卡在 `running`，直接收口为 `failed`，避免界面永久卡死。
pub fn abort_task(
    db_handle: &Arc<Mutex<Connection>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    task_id: &str,
) -> Result<(), String> {
    let found = {
        let mut map = running.lock().map_err(|_| "运行状态不可用".to_string())?;
        map.get_mut(task_id).map(|proc| {
            proc.aborted = true;
            (proc.pid, proc.kind, proc.cancel.clone())
        })
    };

    let Some((pid, kind, cancel)) = found else {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        if let Some(task) = db::get_task(&conn, task_id)? {
            if task.status == "running" {
                if let Ok(Some(run_id)) = db::latest_open_run(&conn, task_id) {
                    let _ = db::finish_run(&conn, run_id, -1);
                }
                db::set_task_status(&conn, task_id, "failed", Some(task.progress))?;
                return Ok(());
            }
        }
        return Err("该任务当前没有正在运行的子进程".to_string());
    };

    cancel.send_replace(true);

    if kind == RunKind::Cloud {
        if let Ok(conn) = db_handle.lock() {
            let progress = db::get_task(&conn, task_id)
                .ok()
                .flatten()
                .map(|t| t.progress)
                .unwrap_or(0);
            let _ = db::set_task_status(&conn, task_id, "failed", Some(progress));
        }
        return Ok(());
    }

    if kind != RunKind::Cli {
        release_desktop_slot(db_handle, task_id, running, None);
        if let Ok(conn) = db_handle.lock() {
            let _ = db::set_task_status(&conn, task_id, "failed", Some(0));
        }
        return Ok(());
    }

    if pid > 0 {
        let _ = terminate_process_tree(pid);
    }
    if let Ok(conn) = db_handle.lock() {
        let progress = db::get_task(&conn, task_id)
            .ok()
            .flatten()
            .map(|t| t.progress)
            .unwrap_or(0);
        let _ = db::set_task_status(&conn, task_id, "failed", Some(progress));
    }
    Ok(())
}

pub fn read_task_log(workspace_root: &Path, task: &Task) -> String {
    let dir = task
        .output_dir
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| output_dir_for(workspace_root, &task.id));
    let path = dir.join("run.log");
    match fs::read(&path) {
        Ok(bytes) => {
            let start = bytes.len().saturating_sub(200_000);
            String::from_utf8_lossy(&bytes[start..]).to_string()
        }
        Err(_) => String::new(),
    }
}

// ------------------------------------------------------------------ 额度提醒

static QUOTA_ALERT_STATE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

/// 额度级别跨过阈值时发送系统通知，同一工具同一自然日同级别只提醒一次
pub(crate) fn notify_quota_threshold(
    sink: &Arc<dyn EventSink>,
    tool_key: &str,
    tool_name: &str,
    check: &db::QuotaCheck,
) {
    let state = QUOTA_ALERT_STATE.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut map) = state.lock() else { return };
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let key = format!("{tool_key}:{day}");
    if check.level == "ok" {
        map.remove(&key);
        return;
    }
    if map.get(&key).map(|v| v == &check.level).unwrap_or(false) {
        return;
    }
    map.insert(key, check.level.clone());
    if check.level == "exceeded" {
        sink.notify(
            "额度已超限",
            &format!(
                "{} 已超出额度（{}），后续派发将被拒绝",
                tool_name, check.message
            ),
        );
    } else {
        sink.notify(
            "额度接近上限",
            &format!(
                "{} 使用量已达到 {}%：{}",
                tool_name,
                (check.ratio * 100.0).round(),
                check.message
            ),
        );
    }
}

/// 派发 CLI 前自动补齐两项防遗漏参数：
/// 1. 对于支持 `--add-dir` 的 CLI（如 Codex / Claude Code），自动挂载 `{workspace_root}/data`
///    （包含附件目录 `data/attachments` 与知识库/会议原文），即使老的 tools.yaml 未显式配置也不受跨目录权限阻拦；
/// 2. 对于 `codex exec`，自动以 `-i <path>` 透传存在的图片附件，让模型直接视觉读取截图。
pub(crate) fn augment_cli_args(
    executable: &str,
    args: Vec<String>,
    workspace_root: &Path,
    attachments: &[db::Attachment],
) -> Vec<String> {
    let image_paths: Vec<PathBuf> = attachments
        .iter()
        .filter(|att| att.kind == "image")
        .map(|att| crate::attachments::absolute_path(workspace_root, att))
        .collect();
    augment_cli_args_with_image_paths(executable, args, workspace_root, &image_paths)
}

pub(crate) fn augment_cli_args_with_image_paths(
    executable: &str,
    mut args: Vec<String>,
    workspace_root: &Path,
    image_paths: &[PathBuf],
) -> Vec<String> {
    let data_dir = workspace_root.join("data").to_string_lossy().to_string();
    let data_dir_norm = data_dir.replace('\\', "/");
    if let Some(add_dir_idx) = args.iter().position(|a| a == "--add-dir") {
        let already_granted = args
            .windows(2)
            .any(|pair| pair[0] == "--add-dir" && pair[1].replace('\\', "/") == data_dir_norm);
        if !already_granted {
            let insert_at = (add_dir_idx + 2).min(args.len());
            args.insert(insert_at, data_dir);
            args.insert(insert_at, "--add-dir".to_string());
        }
    }

    let exe_stem = Path::new(executable)
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if exe_stem == "codex" && args.first().map(String::as_str) == Some("exec") {
        let existing_images: Vec<String> = image_paths
            .iter()
            .filter(|path| path.is_file())
            .map(|path| path.to_string_lossy().to_string())
            .collect();
        if !existing_images.is_empty() {
            let mut insert_at = 1usize;
            for img in existing_images {
                let already_passed = args
                    .windows(2)
                    .any(|pair| (pair[0] == "-i" || pair[0] == "--image") && pair[1] == img);
                if !already_passed {
                    args.insert(insert_at, "-i".to_string());
                    args.insert(insert_at + 1, img);
                    insert_at += 2;
                }
            }
        }
    }

    args
}

/// 从 fallback_tools 列表中挑选首个可用且未超限的 CLI 备用工具，优先避开 skip_keys（如本任务已失败的工具）
fn pick_fallback_cli_tool(
    conn: &Connection,
    tools: &HashMap<String, ToolDef>,
    fallback_keys: &[String],
    skip_keys: &[String],
) -> Option<(String, ToolDef)> {
    for allow_skipped in [false, true] {
        for fb_key in fallback_keys {
            if !allow_skipped && skip_keys.iter().any(|k| k == fb_key) {
                continue;
            }
            let Some(fb_tool) = tools.get(fb_key) else {
                continue;
            };
            if fb_tool.mode != "cli" {
                continue;
            }
            if let Ok(fb_check) = db::evaluate_quota(conn, fb_key, fb_tool) {
                if fb_check.level != "exceeded" {
                    return Some((fb_key.clone(), fb_tool.clone()));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod cli_args_tests {
    use super::augment_cli_args;
    use crate::db::Attachment;
    use std::fs;

    #[test]
    fn augments_add_dir_for_data_and_passes_images_to_codex_exec() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let att_dir = root.join("data").join("attachments").join("t1");
        fs::create_dir_all(&att_dir).unwrap();
        let img = att_dir.join("bug.png");
        fs::write(&img, b"png").unwrap();

        let attachments = vec![
            Attachment {
                id: "1".to_string(),
                name: "bug.png".to_string(),
                rel_path: "data/attachments/t1/bug.png".to_string(),
                size: 3,
                kind: "image".to_string(),
            },
            Attachment {
                id: "2".to_string(),
                name: "missing.png".to_string(),
                rel_path: "data/attachments/t1/missing.png".to_string(),
                size: 3,
                kind: "image".to_string(),
            },
        ];

        let codex_args = augment_cli_args(
            "codex",
            vec![
                "exec".into(),
                "--add-dir".into(),
                root.join("outputs/t1").to_string_lossy().to_string(),
                "prompt".into(),
            ],
            root,
            &attachments,
        );
        assert_eq!(codex_args[0], "exec");
        assert_eq!(codex_args[1], "-i");
        assert_eq!(codex_args[2], img.to_string_lossy());
        assert!(
            codex_args
                .windows(2)
                .any(|p| p[0] == "--add-dir" && p[1] == root.join("data").to_string_lossy()),
            "应自动补齐 --add-dir data: {codex_args:?}"
        );
        assert!(
            !codex_args.iter().any(|a| a.contains("missing.png")),
            "不存在的图片不应注入 -i"
        );

        // Claude Code 同样自动补齐 --add-dir data，但不注入 codex 专属的 -i
        let claude_args = augment_cli_args(
            "claude",
            vec![
                "-p".into(),
                "prompt".into(),
                "--add-dir".into(),
                root.join("outputs/t1").to_string_lossy().to_string(),
            ],
            root,
            &attachments,
        );
        assert!(claude_args
            .windows(2)
            .any(|p| p[0] == "--add-dir" && p[1] == root.join("data").to_string_lossy()));
        assert!(!claude_args.iter().any(|a| a == "-i"));
    }

    #[test]
    fn work_dir_busy_by_detects_same_repo_and_ignores_chat_and_self() {
        let mut map = std::collections::HashMap::new();
        map.insert(
            "chat:msg-1".to_string(),
            super::RunningProc::new(0, "codex_cli".into(), super::RunKind::Cli)
                .with_work_dir(Some("/Users/dev/repo-a".into())),
        );
        map.insert(
            "task-a".to_string(),
            super::RunningProc::new(100, "codex_cli".into(), super::RunKind::Cli)
                .with_work_dir(Some("/Users/dev/repo-a/".into())),
        );

        assert_eq!(
            super::work_dir_busy_by(&map, "/Users/dev/repo-a", None).as_deref(),
            Some("task-a"),
            "尾部斜杠不同的同一目录应判定为被 task-a 占用"
        );
        assert!(
            super::work_dir_busy_by(&map, "/Users/dev/repo-a", Some("task-a")).is_none(),
            "排除自身 task_id 时不应误报占用"
        );
        assert!(
            super::work_dir_busy_by(&map, "/Users/dev/repo-b", None).is_none(),
            "不同工作目录允许并发执行"
        );
    }

    #[test]
    fn abort_task_recovers_stale_running_db_status_without_slot() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::init(&dir.path().join("abort_stale.db")).unwrap();
        let mut task = crate::db::Task::new("卡死任务".into(), String::new(), None, false, vec![]);
        task.status = "running".to_string();
        task.progress = 60;
        crate::db::insert_task(&conn, &task).unwrap();

        let db_handle = std::sync::Arc::new(std::sync::Mutex::new(conn));
        let running = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));

        super::abort_task(&db_handle, &running, &task.id).expect("僵尸 running 状态应可兜底中止");
        let saved = crate::db::get_task(&db_handle.lock().unwrap(), &task.id)
            .unwrap()
            .unwrap();
        assert_eq!(saved.status, "failed");
    }

    struct NoopSink;
    impl super::EventSink for NoopSink {
        fn log(&self, _task_id: &str, _line: &str) {}
        fn status(&self, _task_id: &str, _status: &str, _progress: i64) {}
        fn notify(&self, _title: &str, _body: &str) {}
    }

    fn test_config_bundle(root: &std::path::Path) -> crate::config::ConfigBundle {
        crate::config::ensure_layout(root).unwrap();
        let mut bundle = crate::config::load_config(root).unwrap();
        let (executable, args_template) = if cfg!(target_os = "windows") {
            // 与 MCP 的测试 CLI 一致，独立传入路径，避免 cmd 重新解释重定向和引号。
            (
                "node".to_string(),
                vec![
                    "-e".to_string(),
                    "require('fs').writeFileSync(require('path').join(process.argv[1], 'RESULT.md'), 'ok')".to_string(),
                    "{output_dir}".to_string(),
                ],
            )
        } else {
            (
                "/bin/sh".to_string(),
                vec![
                    "-c".to_string(),
                    "printf 'ok' > \"{output_dir}/RESULT.md\"".to_string(),
                ],
            )
        };
        bundle.tools.tools.insert(
            "test_cli".to_string(),
            crate::config::ToolDef {
                name: "测试 CLI".to_string(),
                mode: "cli".to_string(),
                executable,
                args_template,
                context_file: Some("AGENTS.md".to_string()),
                quota: None,
                mcp_enabled: false,
                auto_paste: false,
                auto_submit: false,
                auto_paste_delay_ms: None,
                mcp_short_prompt: false,
                usage_format: None,
                usage_aggregate: None,
                fallback_tools: Vec::new(),
                timeout_seconds: Some(15),
            },
        );
        bundle
    }

    #[tokio::test]
    async fn rerun_reuses_same_task_for_done_and_failed_without_cloning() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bundle = test_config_bundle(root);
        let conn = crate::db::init(&root.join("data").join("rerun.db")).unwrap();

        let mut done_task = crate::db::Task::new(
            "已完成任务".into(),
            "原始描述".into(),
            Some("test_cli".into()),
            false,
            vec![],
        );
        done_task.status = "done".to_string();
        done_task.progress = 100;
        done_task.review_note = Some("旧审核备注".to_string());
        done_task.retry_count = 2;
        let rel = "knowledge/rerun.md";
        std::fs::write(root.join("data").join(rel), "本月收入 120 万").unwrap();
        let doc = crate::workspace::sync_specific_documents(&conn, root, &[rel.to_string()])
            .unwrap()
            .remove(0);
        done_task.context_doc_ids.push(doc.id.clone());
        done_task.auto_approve = true;
        crate::db::insert_task(&conn, &done_task).unwrap();
        conn.execute(
            "INSERT INTO kb_task_sources VALUES(?,'obsolete',0,NULL)",
            [&done_task.id],
        )
        .unwrap();

        let mut failed_task = crate::db::Task::new(
            "已失败任务".into(),
            "失败描述".into(),
            Some("test_cli".into()),
            false,
            vec![],
        );
        failed_task.status = "failed".to_string();
        failed_task.progress = 40;
        failed_task.review_note = Some("上轮报错".to_string());
        crate::db::insert_task(&conn, &failed_task).unwrap();
        let prior_run =
            crate::db::insert_run(&conn, &failed_task.id, "test_cli", "cli", "run.log").unwrap();
        crate::db::finish_run(&conn, prior_run, 1).unwrap();
        super::checkpoint::mark(&conn, prior_run, "generated").unwrap();

        let db_handle = std::sync::Arc::new(std::sync::Mutex::new(conn));
        let cfg_handle = std::sync::Arc::new(std::sync::RwLock::new(bundle));
        let running = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let sink: std::sync::Arc<dyn super::EventSink> = std::sync::Arc::new(NoopSink);

        // 普通派发仍拒绝已完成任务，且仍拦截需要核对的失败任务
        assert!(super::dispatch(
            db_handle.clone(),
            cfg_handle.clone(),
            running.clone(),
            done_task.id.clone(),
            None,
            sink.clone(),
        )
        .await
        .is_err());
        assert!(super::dispatch(
            db_handle.clone(),
            cfg_handle.clone(),
            running.clone(),
            failed_task.id.clone(),
            None,
            sink.clone(),
        )
        .await
        .is_err());

        // 重跑已完成任务：原地重置并进入执行，不复制新任务
        super::rerun(
            db_handle.clone(),
            cfg_handle.clone(),
            running.clone(),
            done_task.id.clone(),
            None,
            sink.clone(),
        )
        .await
        .expect("已完成任务应可直接重跑");

        // 重跑失败任务：绕过重启核对门禁并创建新一轮执行
        super::rerun(
            db_handle.clone(),
            cfg_handle.clone(),
            running.clone(),
            failed_task.id.clone(),
            None,
            sink.clone(),
        )
        .await
        .expect("失败任务应可直接重跑");

        // 运行槽在状态落库前释放，等待两个任务真正收尾。
        for _ in 0..200 {
            {
                let conn = db_handle.lock().unwrap();
                if [&done_task.id, &failed_task.id]
                    .iter()
                    .all(|id| crate::db::get_task(&conn, id).unwrap().unwrap().status != "running")
                {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }

        let conn = db_handle.lock().unwrap();
        let total_tasks: i64 = conn
            .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(total_tasks, 2, "重跑不应复制出新任务");

        let saved_done = crate::db::get_task(&conn, &done_task.id).unwrap().unwrap();
        let saved_failed = crate::db::get_task(&conn, &failed_task.id)
            .unwrap()
            .unwrap();
        for task in [&saved_done, &saved_failed] {
            assert_eq!(
                task.status, "waiting_review",
                "重跑未正常送审：{:?}",
                task.review_note
            );
            assert_eq!(
                std::fs::read_to_string(super::output_dir_for(root, &task.id).join("RESULT.md"))
                    .unwrap(),
                "ok"
            );
        }
        let sources: String = conn
            .query_row(
                "SELECT coalesce(group_concat(doc),'') FROM kb_task_sources WHERE task=?",
                [&done_task.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sources, doc.id);
        assert!(crate::knowledge::needs_review(&conn, &done_task.id));
        assert_eq!(saved_done.retry_count, 0);
        assert!(saved_done.review_note.is_none());
        assert!(saved_done.revision >= 2);
        assert_eq!(
            crate::db::list_task_runs(&conn, &done_task.id)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            crate::db::list_task_runs(&conn, &failed_task.id)
                .unwrap()
                .len(),
            2
        );

        let rerun_events: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM task_events WHERE action='rerun'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rerun_events, 2);
    }

    #[tokio::test]
    async fn rerun_rejects_invalid_states_and_keeps_original_status_on_precheck_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bundle = test_config_bundle(root);
        let conn = crate::db::init(&root.join("data").join("rerun_guard.db")).unwrap();

        let todo_task = crate::db::Task::new(
            "待办任务".into(),
            String::new(),
            Some("test_cli".into()),
            false,
            vec![],
        );
        crate::db::insert_task(&conn, &todo_task).unwrap();

        let mut done_no_tool =
            crate::db::Task::new("无工具已完成".into(), String::new(), None, false, vec![]);
        done_no_tool.status = "done".to_string();
        crate::db::insert_task(&conn, &done_no_tool).unwrap();

        let mut blocked_failed = crate::db::Task::new(
            "阻塞失败".into(),
            String::new(),
            Some("test_cli".into()),
            false,
            vec![],
        );
        blocked_failed.status = "failed".to_string();
        blocked_failed.blocked = Some("cancelled".to_string());
        crate::db::insert_task(&conn, &blocked_failed).unwrap();

        let db_handle = std::sync::Arc::new(std::sync::Mutex::new(conn));
        let cfg_handle = std::sync::Arc::new(std::sync::RwLock::new(bundle));
        let running = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let sink: std::sync::Arc<dyn super::EventSink> = std::sync::Arc::new(NoopSink);

        assert!(super::rerun(
            db_handle.clone(),
            cfg_handle.clone(),
            running.clone(),
            todo_task.id.clone(),
            None,
            sink.clone(),
        )
        .await
        .is_err());

        assert!(super::rerun(
            db_handle.clone(),
            cfg_handle.clone(),
            running.clone(),
            blocked_failed.id.clone(),
            None,
            sink.clone(),
        )
        .await
        .is_err());

        assert!(super::rerun(
            db_handle.clone(),
            cfg_handle.clone(),
            running.clone(),
            done_no_tool.id.clone(),
            None,
            sink.clone(),
        )
        .await
        .is_err());

        // 前置校验失败时原状态保持 done，不被误改回 todo
        let saved = crate::db::get_task(&db_handle.lock().unwrap(), &done_no_tool.id)
            .unwrap()
            .unwrap();
        assert_eq!(saved.status, "done");
    }

    #[test]
    fn pick_fallback_cli_tool_rotates_on_retry_after_failure() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::init(&dir.path().join("fb.db")).unwrap();
        let mut tools = std::collections::HashMap::new();
        let mk = |name: &str, mode: &str| crate::config::ToolDef {
            name: name.to_string(),
            mode: mode.to_string(),
            executable: "echo".to_string(),
            args_template: Vec::new(),
            context_file: None,
            quota: None,
            mcp_enabled: false,
            auto_paste: false,
            auto_submit: false,
            auto_paste_delay_ms: None,
            mcp_short_prompt: false,
            usage_format: None,
            usage_aggregate: None,
            fallback_tools: Vec::new(),
            timeout_seconds: None,
        };
        tools.insert("desktop_only".to_string(), mk("Desktop", "desktop"));
        tools.insert("claude_cli".to_string(), mk("Claude Code", "cli"));
        tools.insert("antigravity_cli".to_string(), mk("Antigravity CLI", "cli"));

        let fallbacks = vec![
            "desktop_only".to_string(),
            "claude_cli".to_string(),
            "antigravity_cli".to_string(),
        ];
        // 首次降级跳过 desktop，命中 claude_cli
        let (k1, _) = super::pick_fallback_cli_tool(&conn, &tools, &fallbacks, &[]).unwrap();
        assert_eq!(k1, "claude_cli");

        // 若 claude_cli 也已失败过，则优先轮换至尚未失败的 antigravity_cli
        let (k2, _) =
            super::pick_fallback_cli_tool(&conn, &tools, &fallbacks, &["claude_cli".to_string()])
                .unwrap();
        assert_eq!(k2, "antigravity_cli");
    }
}
