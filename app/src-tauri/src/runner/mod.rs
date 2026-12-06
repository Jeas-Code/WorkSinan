mod artifacts;
mod context;
mod desktop;
mod process;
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
use desktop::{launch_desktop, release_desktop_slot, DesktopLaunchCtx};
pub(crate) use process::{build_cli_command, kill_pid};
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
    /// 一次性把 Prompt 文本与附件真实文件写入剪贴板。
    ///
    /// 必须原子写入：先写 Prompt、再写附件会把 Prompt 覆盖成只剩路径。
    fn clipboard_task(&self, _text: &str, _files: &[PathBuf]) -> Result<(), String> {
        Err("当前环境不支持复制文件".to_string())
    }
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
}

impl RunningProc {
    pub fn new(pid: u32, tool_key: String, kind: RunKind) -> Self {
        Self {
            pid,
            tool_key,
            aborted: false,
            kind,
            work_dir: None,
            token: Arc::new(()),
        }
    }

    pub fn with_work_dir(mut self, work_dir: Option<String>) -> Self {
        self.work_dir = work_dir
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self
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
    if let Ok(conn) = db.lock() {
        let _ = db::finish_run(&conn, run_id, -1);
        let _ = db::set_task_status(&conn, task_id, "failed", Some(0));
    }
    append_log(log_path, &format!("[WorkSinan] {message}"));
    sink.log(task_id, &format!("[WorkSinan] {message}"));
    sink.status(task_id, "failed", 0);
    sink.notify("任务派发失败", message);
}

pub async fn dispatch(
    db_handle: Arc<Mutex<Connection>>,
    cfg_handle: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    task_id: String,
    tool_key_override: Option<String>,
    sink: Arc<dyn EventSink>,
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

    let (task, tool_key, tool, fallback_notice) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &task_id)?.ok_or_else(|| "任务不存在".to_string())?;
        let key = tool_key_override
            .or_else(|| task.assigned_tool.clone())
            .ok_or_else(|| "请先为任务选择 AI 工具".to_string())?;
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
            let mut switched = false;
            for fb_key in &selected_tool.fallback_tools {
                let Some(fb_tool) = bundle.tools.tools.get(fb_key) else {
                    continue;
                };
                if fb_tool.mode != "cli" {
                    continue;
                }
                if let Ok(fb_check) = db::evaluate_quota(&conn, fb_key, fb_tool) {
                    if fb_check.level != "exceeded" {
                        fallback_notice = Some(format!(
                            "{} 额度已超限（{}），已自动降级切换为 {}",
                            selected_tool.name, check.message, fb_tool.name
                        ));
                        selected_key = fb_key.clone();
                        selected_tool = fb_tool.clone();
                        switched = true;
                        break;
                    }
                }
            }
            if !switched {
                return Err(format!(
                    "{} 额度已超限（{}），且无可用降级工具，请更换工具或重置统计",
                    selected_tool.name, check.message
                ));
            }
        }
        if selected_tool.mode != "cli" && selected_tool.mode != "desktop" {
            return Err(format!(
                "工具 {} 的 mode 配置无效: {}",
                selected_tool.name, selected_tool.mode
            ));
        }
        (task, selected_key, selected_tool, fallback_notice)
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

    let query_embedding = if bundle.tools.scheduler.auto_context_limit > 0 {
        let recall_query = recall_query_for_task(&task);
        crate::advisor::try_embed_query(&workspace_root, &recall_query).await
    } else {
        None
    };
    let context_file = context_file_name(&tool);
    let (out_dir, context_path) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        prepare_context_with_options(
            &workspace_root,
            &conn,
            &task,
            &context_file,
            bundle.tools.scheduler.auto_context_limit,
            query_embedding
                .as_ref()
                .map(|(m, v)| (m.as_str(), v.as_slice())),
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

    {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        db::set_task_dispatch(&conn, &task_id, &tool_key, &out_dir.to_string_lossy())?;
    }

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
        sink.notify("工具额度自动降级", &notice);
    }
    sink.status(&task_id, "running", 5);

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

    let run_id = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        db::insert_run(
            &conn,
            &task_id,
            &tool_key,
            "cli",
            &log_path.to_string_lossy(),
        )?
    };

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

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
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
        map.insert(
            task_id.clone(),
            RunningProc::new(pid, tool_key.clone(), RunKind::Cli)
                .with_work_dir(task.work_dir.clone()),
        );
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
        max_retries: task.max_retries,
        retry_count: task.retry_count,
        timeout_seconds,
        employee_id: task.employee_id.clone(),
        source_group_id: task.source_group_id.clone(),
        source_message_id: task.source_message_id.clone(),
        log_path: log_path.clone(),
        db_handle: db_handle.clone(),
        running: running.clone(),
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
    max_retries: i64,
    retry_count: i64,
    timeout_seconds: u64,
    employee_id: Option<String>,
    source_group_id: Option<String>,
    source_message_id: Option<String>,
    log_path: PathBuf,
    db_handle: Arc<Mutex<Connection>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    sink: Arc<dyn EventSink>,
}

/// 执行任务配置的自动验收门禁命令（最多等待 600 秒）
async fn run_verify_command(
    run_dir: &Path,
    cmd_line: &str,
    log_path: &Path,
    task_id: &str,
    sink: &Arc<dyn EventSink>,
) -> Result<(), String> {
    let header = format!("[WorkSinan] 开始自动验收门禁：{cmd_line}");
    append_log(log_path, &header);
    sink.log(task_id, &header);

    let mut cmd = shell_command(cmd_line);
    cmd.current_dir(run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = tokio::time::timeout(Duration::from_secs(600), cmd.output())
        .await
        .map_err(|_| "自动验收命令执行超过 10 分钟，已超时中止".to_string())?
        .map_err(|e| format!("启动验收命令失败: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    let tail: Vec<&str> = combined
        .lines()
        .filter(|l| !l.trim().is_empty())
        .rev()
        .take(20)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    for line in &tail {
        let tagged = format!("[verify] {line}");
        append_log(log_path, &tagged);
        sink.log(task_id, &tagged);
    }
    if output.status.success() {
        let ok_msg = "[WorkSinan] 自动验收门禁通过";
        append_log(log_path, ok_msg);
        sink.log(task_id, ok_msg);
        Ok(())
    } else {
        let code = output.status.code().unwrap_or(-1);
        let excerpt = tail.join("\n");
        Err(format!(
            "自动验收命令 `{cmd_line}` 失败（退出码 {code}）：\n{excerpt}"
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
        max_retries,
        retry_count,
        timeout_seconds,
        employee_id,
        source_group_id,
        source_message_id,
        log_path,
        db_handle,
        running,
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
    let mut recent_lines: std::collections::VecDeque<String> =
        std::collections::VecDeque::with_capacity(16);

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
            _ = ticker.tick() => {
                if timeout_seconds > 0 && started.elapsed().as_secs() >= timeout_seconds {
                    timed_out = true;
                    let msg = format!("[WorkSinan] 任务执行超过 {timeout_seconds} 秒，已触发超时熔断");
                    append_log(&log_path, &msg);
                    sink.log(&task_id, &msg);
                    let _ = kill_pid(pid);
                    let _ = child.kill().await;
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

    let exit_status = child.wait().await;
    let exit_code = exit_status
        .as_ref()
        .ok()
        .and_then(|s| s.code())
        .unwrap_or(-1);

    let aborted = running
        .lock()
        .ok()
        .and_then(|map| map.get(&task_id).map(|r| r.aborted))
        .unwrap_or(false);
    if let Ok(mut map) = running.lock() {
        map.remove(&task_id);
    }

    // CLI 正常退出时，如配置了自动验收命令则在工作目录执行门禁检查
    let mut verify_error: Option<String> = None;
    if !aborted && !timed_out && exit_code == 0 {
        if let Some(cmd) = verify_cmd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            publish_progress(&db_handle, &sink, &task_id, 95);
            if let Err(err) = run_verify_command(&run_dir, cmd, &log_path, &task_id, &sink).await {
                verify_error = Some(err);
            }
        }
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

    let mut will_retry_attempt: Option<i64> = None;
    let (status, progress) = if aborted {
        ("failed", last_progress)
    } else if let Some(ref reason) = failure_reason {
        if retry_count < max_retries {
            let attempt = retry_count + 1;
            let retry_note = format!("自动自愈重试（第 {attempt}/{max_retries} 次）原因：{reason}");
            will_retry_attempt = Some(attempt);
            if let Ok(conn) = db_handle.lock() {
                let _ = db::increment_task_retry(&conn, &task_id, &retry_note);
            }
            ("todo", 0)
        } else {
            ("failed", last_progress)
        }
    } else if auto_approve {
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
        let _ = db::add_quota_log(
            &conn,
            &tool_key,
            Some(&task_id),
            usage.input_tokens,
            usage.output_tokens,
            usage.cost_usd,
            1,
            final_usage_source,
        );
        if will_retry_attempt.is_none() {
            if status == "done" && auto_approve {
                let _ = db::apply_review(&conn, &task_id, true, "自动验收通过");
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

    if aborted {
        sink.notify("任务已中止", &format!("「{title}」已手动中止"));
    } else if let Some(attempt) = will_retry_attempt {
        sink.notify(
            "任务将自动重试",
            &format!("「{title}」将进入第 {attempt}/{max_retries} 次自动修复重跑"),
        );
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
    if !aborted && will_retry_attempt.is_none() {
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
                    // 优先原地更新触发该任务的同一张消息卡片，避免在群聊中出现两条重复消息；
                    // 仅当原消息已被清空或不存在时，才补发一条新消息。
                    let updated_in_place = source_message_id.as_deref().and_then(|mid| {
                        let existing = db::get_chat_message(&conn, mid).ok().flatten()?;
                        let mut linked = existing.linked_task_ids;
                        if !linked.iter().any(|x| x == &task_id) {
                            linked.push(task_id.clone());
                        }
                        db::update_chat_message(
                            &conn,
                            mid,
                            &content,
                            final_msg_status,
                            &linked,
                            &existing.tool_calls_log,
                        )
                        .ok()
                        .flatten()
                    });
                    if let Some(updated) = updated_in_place {
                        sink.chat_message_updated(&updated);
                    } else {
                        let now = db::now_string();
                        let (sender_type, sender_id) = match employee_id {
                            Some(eid) if !eid.trim().is_empty() => ("employee".to_string(), eid),
                            _ => ("system".to_string(), "system".to_string()),
                        };
                        let report = db::ChatMessage {
                            id: uuid::Uuid::new_v4().to_string(),
                            group_id,
                            sender_type,
                            sender_id,
                            content,
                            mentions: Vec::new(),
                            reply_to_id: source_message_id,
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

/// 中止任务。CLI 子进程走 kill；桌面 / MCP 是无本地进程的外部执行（pid = 0），
/// 无法 kill，只能释放占位并把任务标记为失败，让用户重新派发。
pub fn abort_task(
    db_handle: &Arc<Mutex<Connection>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    task_id: &str,
) -> Result<(), String> {
    let (pid, kind) = {
        let mut map = running.lock().map_err(|_| "运行状态不可用".to_string())?;
        match map.get_mut(task_id) {
            Some(proc) => {
                proc.aborted = true;
                (proc.pid, proc.kind)
            }
            None => return Err("该任务当前没有正在运行的子进程".to_string()),
        }
    };

    if kind != RunKind::Cli || pid == 0 {
        release_desktop_slot(db_handle, task_id, running, None);
        if let Ok(conn) = db_handle.lock() {
            let _ = db::set_task_status(&conn, task_id, "failed", Some(0));
        }
        return Ok(());
    }
    kill_pid(pid)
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
    mut args: Vec<String>,
    workspace_root: &Path,
    attachments: &[db::Attachment],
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
        let image_paths: Vec<String> = attachments
            .iter()
            .filter(|att| att.kind == "image")
            .map(|att| crate::attachments::absolute_path(workspace_root, att))
            .filter(|path| path.is_file())
            .map(|path| path.to_string_lossy().to_string())
            .collect();
        if !image_paths.is_empty() {
            let mut insert_at = 1usize;
            for img in image_paths {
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
}
