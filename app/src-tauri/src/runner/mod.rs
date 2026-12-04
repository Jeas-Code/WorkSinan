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
pub use context::{output_dir_for, prepare_context};
pub use desktop::{adopt_external_runs, complete_desktop_task};
#[cfg(not(target_os = "windows"))]
pub use process::locate_executable;
pub use process::shell_command;
#[cfg(target_os = "macos")]
pub use process::{app_bundle_from_path, find_macos_app};
pub use usage::{
    AutoUsageParser, JsonUsageParser, ParsedUsage, TextUsageParser, Usage, UsageParser,
};

#[cfg(test)]
use artifacts::{base64_encode, ARTIFACT_MAX_DEPTH};
use context::{append_log, build_prompt, context_file_name, substitute, TemplateVars};
#[cfg(test)]
use context::{build_context_content, clipboard_payload, load_context_docs};
#[cfg(test)]
use desktop::is_new_artifact;
use desktop::{launch_desktop, release_desktop_slot};
#[cfg(test)]
use process::quote_arg_windows;
#[cfg(all(test, target_os = "windows"))]
use process::resolve_executable;
use process::{build_cli_command, kill_pid};
use usage::{estimate_progress, parse_progress, parse_usage, publish_progress};

/// 后端向前端/系统推送事件的抽象，便于桌面端与命令行自检共用同一套执行器
pub trait EventSink: Send + Sync {
    fn log(&self, task_id: &str, line: &str);
    fn status(&self, task_id: &str, status: &str, progress: i64);
    fn notify(&self, title: &str, body: &str);
    fn output_changed(&self, _task_id: &str) {}
    fn clipboard(&self, _text: &str) {}
    /// 一次性把 Prompt 文本与附件真实文件写入剪贴板。
    ///
    /// 必须原子写入：先写 Prompt、再写附件会把 Prompt 覆盖成只剩路径。
    fn clipboard_task(&self, _text: &str, _files: &[PathBuf]) -> Result<(), String> {
        Err("当前环境不支持复制文件".to_string())
    }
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
            token: Arc::new(()),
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

    let (task, tool_key, tool) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &task_id)?.ok_or_else(|| "任务不存在".to_string())?;
        let key = tool_key_override
            .or_else(|| task.assigned_tool.clone())
            .ok_or_else(|| "请先为任务选择 AI 工具".to_string())?;
        let tool = bundle
            .tools
            .tools
            .get(&key)
            .cloned()
            .ok_or_else(|| format!("工具配置不存在: {key}"))?;
        let check = db::evaluate_quota(&conn, &key, &tool)?;
        if check.level == "exceeded" {
            return Err(format!(
                "{} 额度已超限（{}），请更换工具或重置统计",
                tool.name, check.message
            ));
        }
        if tool.mode != "cli" && tool.mode != "desktop" {
            return Err(format!(
                "工具 {} 的 mode 配置无效: {}",
                tool.name, tool.mode
            ));
        }
        (task, key, tool)
    };

    let context_file = context_file_name(&tool);
    let (out_dir, context_path) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        prepare_context(&workspace_root, &conn, &task, &context_file)?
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
    let prompt = build_prompt(&task, &context_path, &out_dir);
    let vars = TemplateVars {
        prompt: prompt.clone(),
        output_dir: out_dir.to_string_lossy().to_string(),
        workspace_root: workspace_root.to_string_lossy().to_string(),
        context_file: context_file.clone(),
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
    sink.status(&task_id, "running", 5);

    if tool.mode == "desktop" {
        return launch_desktop(
            &task,
            &tool,
            &tool_key,
            &vars,
            &workspace_root,
            &out_dir,
            &log_path,
            &db_handle,
            &running,
            &sink,
        );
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

    let args: Vec<String> = tool
        .args_template
        .iter()
        .map(|a| substitute(a, &vars))
        .collect();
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
            RunningProc::new(pid, tool_key.clone(), RunKind::Cli),
        );
    }

    append_log(&log_path, &format!("[WorkSinan] 子进程 PID: {pid}"));

    let monitor_db = db_handle.clone();
    let monitor_running = running.clone();
    let monitor_sink = sink.clone();
    let monitor_task_id = task_id.clone();
    let monitor_tool_key = tool_key.clone();
    let monitor_tool = tool.clone();
    let monitor_usage_mode = tool.usage_format.clone();
    let monitor_title = task.title.clone();
    let monitor_log = log_path.clone();

    tokio::spawn(async move {
        monitor_cli(
            &mut child,
            monitor_task_id,
            monitor_title,
            monitor_tool_key,
            monitor_usage_mode,
            monitor_tool,
            run_id,
            monitor_log,
            monitor_db,
            monitor_running,
            monitor_sink,
        )
        .await;
    });

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn monitor_cli(
    child: &mut tokio::process::Child,
    task_id: String,
    title: String,
    tool_key: String,
    usage_mode: Option<String>,
    tool: ToolDef,
    run_id: i64,
    log_path: PathBuf,
    db_handle: Arc<Mutex<Connection>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    sink: Arc<dyn EventSink>,
) {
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

                if let Some(parsed) = parse_usage(&line, usage_mode.as_deref()) {
                    // 累计事件取最后一条；增量事件逐条累加，最后按配置二选一，
                    // 避免 Codex 同时输出 total 与 last 时被重复计算。
                    if !parsed.cumulative.is_empty() {
                        cumulative.merge(parsed.cumulative);
                    }
                    if !parsed.incremental.is_empty() {
                        incremental.add(parsed.incremental);
                    }
                    usage_source = parsed.source;
                }
                // 工具自身输出百分比时优先采用（只前进、不到 100）
                if let Some(progress) = parse_progress(&line) {
                    if progress > last_progress && progress < 100 {
                        last_progress = progress;
                        publish_progress(&db_handle, &sink, &task_id, progress);
                    }
                }
            }
            _ = ticker.tick() => {
                // 无百分比输出时按运行时长缓慢推进，最高到 92%，完成后再置 100%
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

    let (status, progress) = if aborted {
        ("failed", last_progress)
    } else if exit_code == 0 {
        ("waiting_review", 100)
    } else {
        ("failed", last_progress)
    };

    // 按配置选择统计口径：sum 优先用增量累加；last 优先用工具给出的累计值。
    // 若工具只输出其中一种，则自动回退到另一种，避免整轮用量为 0。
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
        let _ = db::set_task_status(&conn, &task_id, status, Some(progress));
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
    } else if exit_code == 0 {
        sink.notify("任务执行完成", &format!("「{title}」已完成，等待审核产物"));
    } else {
        sink.notify(
            "任务执行失败",
            &format!("「{title}」退出码 {exit_code}，请查看运行日志"),
        );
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

#[cfg(test)]
mod tests {
    use super::{
        base64_encode, list_artifacts, parse_usage, quote_arg_windows, ARTIFACT_MAX_DEPTH,
    };
    use crate::db::Task;
    use std::fs;
    use std::path::PathBuf;

    /// 中文和空格必须被整体加引号，否则会被命令行按空格拆成多个参数
    #[test]
    fn windows_quotes_args_containing_cjk_and_spaces() {
        let prompt = "你是 WorkSinan 派发的执行代理。任务：测试";
        let quoted = quote_arg_windows(prompt);
        assert!(
            quoted.starts_with('"') && quoted.ends_with('"'),
            "应整体加引号"
        );
        assert_eq!(&quoted[1..quoted.len() - 1], prompt, "引号内内容不应被改动");
    }

    /// 简单参数不应被加引号，避免 cmd 里多余引号干扰
    #[test]
    fn windows_leaves_plain_args_unquoted() {
        assert_eq!(quote_arg_windows("--json"), "--json");
        assert_eq!(quote_arg_windows("C:/a/b"), "C:/a/b");
    }

    /// 包含 cmd 特殊字符时必须加引号，防止命令注入或解析错乱
    #[test]
    fn windows_quotes_shell_special_chars() {
        for s in ["a&b", "a|b", "a<b", "a>b", "a^b", "a(b)c"] {
            let q = quote_arg_windows(s);
            assert!(q.starts_with('"') && q.ends_with('"'), "{s} 应被加引号");
        }
    }

    /// Codex 的 token_count 事件同时给出累计与增量，必须分别归入两种口径，
    /// 否则 sum 模式会把累计值也累加一遍，导致用量翻倍。
    #[test]
    fn parses_codex_token_count_cumulative_and_incremental() {
        let line = r#"{"type":"token_count","info":{"total_token_usage":{"input_tokens":1200,"cached_input_tokens":900,"output_tokens":80,"total_tokens":1280},"last_token_usage":{"input_tokens":300,"cached_input_tokens":200,"output_tokens":20,"total_tokens":320},"model_context_window":100000}}"#;
        let parsed = parse_usage(line, Some("json")).expect("应能解析 token_count");
        assert_eq!(parsed.cumulative.input_tokens, 1200);
        assert_eq!(parsed.cumulative.output_tokens, 80);
        assert_eq!(parsed.incremental.input_tokens, 300);
        assert_eq!(parsed.incremental.output_tokens, 20);
        assert_eq!(parsed.source, "json");
    }

    /// Claude Code 的终态事件是整轮累计值，缓存 token 要并入输入；
    /// 费用字段 total_cost_usd 不能被漏掉。
    #[test]
    fn parses_claude_result_event_with_cache_and_cost() {
        let line = r#"{"type":"result","subtype":"success","usage":{"input_tokens":100,"cache_read_input_tokens":5000,"cache_creation_input_tokens":200,"output_tokens":60},"total_cost_usd":0.0123}"#;
        let parsed = parse_usage(line, Some("json")).expect("应能解析 result");
        assert_eq!(parsed.cumulative.input_tokens, 5300);
        assert_eq!(parsed.cumulative.output_tokens, 60);
        assert!((parsed.cumulative.cost_usd - 0.0123).abs() < 1e-9);
        assert!(parsed.incremental.is_empty());
    }

    /// assistant 消息只带单轮增量，供 sum 模式累加
    #[test]
    fn parses_claude_assistant_message_as_incremental() {
        let line = r#"{"type":"assistant","message":{"role":"assistant","usage":{"input_tokens":12,"output_tokens":34}}}"#;
        let parsed = parse_usage(line, Some("json")).expect("应能解析 assistant");
        assert_eq!(parsed.incremental.input_tokens, 12);
        assert_eq!(parsed.incremental.output_tokens, 34);
        assert!(parsed.cumulative.is_empty());
    }

    /// 普通日志行不应被误判为用量
    #[test]
    fn ignores_non_usage_lines() {
        assert!(parse_usage(
            "{\"type\":\"thread.started\",\"thread_id\":\"x\"}",
            Some("json")
        )
        .is_none());
        assert!(parse_usage("正在分析代码…", None).is_none());
    }

    /// 工具名应能解析到真实可执行文件（npm 的 .cmd 包装脚本）
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_resolves_npm_wrapper_to_real_path() {
        // node 是本项目（Tauri + npm）的构建前提，CI 与开发机都必然存在；
        // codex 等 AI CLI 并非必装，不能作为测试前提（CI 上就因此失败过）。
        let resolved = super::resolve_executable("node");
        assert!(
            std::path::Path::new(&resolved).is_file(),
            "node 应解析为真实文件，实际得到 {resolved}"
        );

        // 找不到的命令原样返回，由系统在启动时报错，解析阶段不做兜底猜测
        let missing = "worksinan-definitely-missing-tool";
        assert_eq!(super::resolve_executable(missing), missing);
    }

    fn sample_task(output_dir: PathBuf) -> Task {
        Task {
            id: "task-1".to_string(),
            title: "测试任务".to_string(),
            description: String::new(),
            status: "done".to_string(),
            assigned_tool: None,
            auto_run: false,
            context_doc_ids: Vec::new(),
            attachments: Vec::new(),
            work_dir: None,
            tags: Vec::new(),
            output_dir: Some(output_dir.to_string_lossy().to_string()),
            progress: 100,
            review_note: None,
            reviewed_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn context_lists_work_dir_files_and_skips_noisy_dirs() {
        let dir = tempfile::tempdir().expect("临时目录");
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::create_dir_all(root.join("node_modules").join("pkg")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("README.md"), "readme").unwrap();
        fs::write(root.join("src").join("main.ts"), "main").unwrap();
        fs::write(root.join("docs").join("guide.md"), "guide").unwrap();
        fs::write(root.join("node_modules").join("pkg").join("index.js"), "x").unwrap();
        fs::write(root.join(".git").join("config"), "x").unwrap();

        let mut task = sample_task(root.join("out"));
        task.work_dir = Some(root.to_string_lossy().to_string());
        let context = super::build_context_content(&task, &[], Some(root));

        assert!(context.contains("README.md"), "顶层文件应出现在清单里");
        assert!(context.contains("src/main.ts"), "子目录文件应出现在清单里");
        assert!(
            context.contains("docs/guide.md"),
            "普通子目录应出现在清单里"
        );
        assert!(
            !context.contains("node_modules"),
            "构建目录不应展开，否则上下文会被撑爆"
        );
        assert!(!context.contains(".git/"), "版本库内部文件不应出现在清单里");
    }

    #[test]
    fn context_includes_knowledge_and_meeting_documents() {
        let dir = tempfile::tempdir().expect("临时目录");
        fs::create_dir_all(dir.path().join("data/knowledge")).unwrap();
        fs::create_dir_all(dir.path().join("data/meetings")).unwrap();
        fs::write(
            dir.path().join("data/knowledge/spec.md"),
            "---\ntitle: 需求文档\n---\n\n知识库正文",
        )
        .unwrap();
        fs::write(
            dir.path().join("data/meetings/sync.md"),
            "---\ntitle: 同步会议\n---\n\n会议纪要正文",
        )
        .unwrap();
        let conn = crate::db::init(&dir.path().join("test.db")).expect("初始化数据库");
        let docs = crate::workspace::sync_documents(&conn, dir.path()).expect("同步文档");

        let mut task = sample_task(dir.path().join("out"));
        task.context_doc_ids = docs.iter().map(|doc| doc.id.clone()).collect();
        let loaded = super::load_context_docs(&conn, dir.path(), &task).expect("加载文档");
        let context = super::build_context_content(&task, &loaded, Some(dir.path()));

        assert!(context.contains("知识库正文"), "知识库正文必须进入上下文");
        assert!(
            context.contains("会议纪要正文"),
            "会议纪要正文必须进入上下文"
        );
        assert!(context.contains("knowledge/spec.md"), "应标明知识库来源");
        assert!(context.contains("meetings/sync.md"), "应标明会议来源");
    }

    #[test]
    fn context_flags_missing_linked_documents() {
        let dir = tempfile::tempdir().expect("临时目录");
        let conn = crate::db::init(&dir.path().join("test.db")).expect("初始化数据库");
        let mut task = sample_task(dir.path().join("out"));
        task.context_doc_ids = vec!["missing-doc-id".to_string()];

        let docs = super::load_context_docs(&conn, dir.path(), &task).expect("加载文档");
        let context = super::build_context_content(&task, &docs, Some(dir.path()));

        assert!(
            context.contains("missing-doc-id"),
            "找不到的关联文档必须显式标注，不能静默省略"
        );
    }

    #[test]
    fn prompt_mentions_work_dir_and_all_context_sections() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut task = sample_task(out.clone());
        task.work_dir = Some(dir.path().to_string_lossy().to_string());

        let prompt = super::build_prompt(&task, &out.join("AGENTS.md"), &out);
        assert!(prompt.contains(dir.path().to_string_lossy().as_ref()));
        assert!(prompt.contains("本地工作目录文件清单"));
        assert!(prompt.contains("关联知识库 / 会议文档正文"));
        assert!(prompt.contains("任务附件清单"));
    }

    #[test]
    fn prompt_includes_task_description() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut task = sample_task(out.clone());
        task.description = "额度与工具监控很多数据项不准确，需要修正完善功能。".to_string();

        let prompt = super::build_prompt(&task, &out.join("AGENTS.md"), &out);
        assert!(
            prompt.contains("额度与工具监控很多数据项不准确，需要修正完善功能。"),
            "任务描述必须直接出现在 Prompt 里: {prompt}"
        );
    }

    #[test]
    fn prompt_omits_empty_description_cleanly() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let task = sample_task(out.clone());

        let prompt = super::build_prompt(&task, &out.join("AGENTS.md"), &out);
        assert!(!prompt.contains("任务描述："), "没有描述时不应出现空字段");
    }

    #[test]
    fn prompt_includes_tags_and_review_note() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut task = sample_task(out.clone());
        task.tags = vec!["紧急".to_string(), "后端".to_string()];
        task.review_note = Some("缺少数据来源".to_string());

        let prompt = super::build_prompt(&task, &out.join("AGENTS.md"), &out);
        assert!(prompt.contains("任务标签：紧急 / 后端。"));
        assert!(prompt.contains("上次审核意见（打回原因）：缺少数据来源。"));
    }

    #[test]
    fn context_includes_tags_and_review_note() {
        let dir = tempfile::tempdir().expect("临时目录");
        let mut task = sample_task(dir.path().join("out"));
        task.tags = vec!["紧急".to_string(), "后端".to_string()];
        task.review_note = Some("缺少数据来源".to_string());

        let context = super::build_context_content(&task, &[], Some(dir.path()));
        assert!(context.contains("- 标签: 紧急 / 后端"));
        assert!(context.contains("## 上次审核意见（打回原因）"));
        assert!(context.contains("缺少数据来源"));
    }

    #[test]
    fn context_flags_missing_attachment_file() {
        let dir = tempfile::tempdir().expect("临时目录");
        let mut task = sample_task(dir.path().join("out"));
        task.attachments = vec![crate::db::Attachment {
            id: "a1".to_string(),
            name: "missing.png".to_string(),
            rel_path: "data/attachments/task/missing.png".to_string(),
            size: 12,
            kind: "image".to_string(),
        }];

        let context = super::build_context_content(&task, &[], Some(dir.path()));
        assert!(
            context.contains("文件不存在"),
            "丢失的附件必须显式标注: {context}"
        );
    }

    #[test]
    fn base64_encoding_matches_rfc4648() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn clipboard_payload_keeps_prompt_and_attachment_paths() {
        let files = vec![PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b.md")];
        let payload = super::clipboard_payload("完整的任务 Prompt", &files);

        assert!(
            payload.starts_with("完整的任务 Prompt"),
            "Prompt 必须保留在最前面"
        );
        assert!(payload.contains("/tmp/a.png"));
        assert!(payload.contains("/tmp/b.md"));
    }

    #[test]
    fn clipboard_payload_returns_prompt_when_no_attachments() {
        assert_eq!(super::clipboard_payload("只有 Prompt", &[]), "只有 Prompt");
    }
    #[test]
    fn artifact_listing_sorts_result_first_and_skips_internal_files() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        fs::create_dir_all(out.join("sub")).expect("创建子目录");
        fs::write(out.join("a.md"), "a").unwrap();
        fs::write(out.join("RESULT.md"), "r").unwrap();
        fs::write(out.join("sub").join("b.md"), "b").unwrap();
        // AGENTS.md / run.log 属于内部文件，不应出现在产物列表里
        fs::write(out.join("AGENTS.md"), "ctx").unwrap();
        fs::write(out.join("run.log"), "log").unwrap();

        let listing = list_artifacts(dir.path(), &sample_task(out)).expect("列出产物");
        let rel_paths: Vec<_> = listing
            .items
            .iter()
            .map(|item| item.rel_path.clone())
            .collect();
        assert_eq!(rel_paths, vec!["RESULT.md", "a.md", "sub/b.md"]);
        assert!(!listing.truncated, "目录很浅时不应误报截断");
    }

    #[test]
    fn artifact_listing_flags_depth_truncation() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut deep = out.clone();
        for level in 0..(ARTIFACT_MAX_DEPTH + 2) {
            deep = deep.join(format!("d{level}"));
        }
        fs::create_dir_all(&deep).expect("创建深层目录");
        fs::write(deep.join("hidden.md"), "x").unwrap();
        fs::write(out.join("RESULT.md"), "r").unwrap();

        let listing = list_artifacts(dir.path(), &sample_task(out)).expect("列出产物");
        assert_eq!(listing.items.len(), 1, "超过层数上限的文件不列出");
        assert!(listing.truncated, "超过层数上限必须标记截断，界面才能提示");
        assert_eq!(listing.max_depth, ARTIFACT_MAX_DEPTH);
    }

    #[test]
    fn artifact_listing_ignores_empty_deep_dirs() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut deep = out.clone();
        for level in 0..(ARTIFACT_MAX_DEPTH + 2) {
            deep = deep.join(format!("d{level}"));
        }
        fs::create_dir_all(&deep).expect("创建深层空目录");
        fs::write(out.join("RESULT.md"), "r").unwrap();

        let listing = list_artifacts(dir.path(), &sample_task(out)).expect("列出产物");
        assert!(
            !listing.truncated,
            "超过层数的空目录里没有文件，不应误报截断"
        );
    }

    #[test]
    fn artifact_listing_is_empty_when_output_dir_missing() {
        let dir = tempfile::tempdir().expect("临时目录");
        let missing = dir.path().join("nope");
        let listing = list_artifacts(dir.path(), &sample_task(missing)).expect("列出产物");
        assert!(listing.items.is_empty());
        assert!(!listing.truncated);
    }

    /// 桌面产物监听只应把“监听开始后新写入的真实文件”算作产物；
    /// 目录事件、脚手架文件、隐藏文件和启动前的历史文件都不能推进进度。
    #[test]
    fn artifact_detection_ignores_directory_scaffold_and_history() {
        let dir = tempfile::tempdir().expect("临时目录");
        let root = dir.path();
        fs::write(root.join("old.md"), "old").unwrap();
        // Windows NTFS 文件时间戳按 ~15.6ms 系统时钟滴答更新，可能略滞后于 SystemTime::now()，
        // 在 watch_begin 前后各留出大于一个时钟周期的间隔，避免边界偶发失败。
        std::thread::sleep(std::time::Duration::from_millis(40));
        let watch_begin = std::time::SystemTime::now();
        std::thread::sleep(std::time::Duration::from_millis(40));
        fs::write(root.join("new.md"), "new").unwrap();
        fs::write(root.join("AGENTS.md"), "x").unwrap();
        fs::write(root.join("run.log"), "x").unwrap();
        fs::write(root.join(".DS_Store"), "x").unwrap();
        fs::create_dir(root.join("sub")).unwrap();

        assert!(
            !super::is_new_artifact(root, watch_begin),
            "监听目录本身不是产物"
        );
        assert!(
            !super::is_new_artifact(&root.join("sub"), watch_begin),
            "子目录不是产物"
        );
        assert!(
            !super::is_new_artifact(&root.join("old.md"), watch_begin),
            "启动前的历史文件不是产物"
        );
        assert!(
            !super::is_new_artifact(&root.join("AGENTS.md"), watch_begin),
            "上下文文件不是产物"
        );
        assert!(
            !super::is_new_artifact(&root.join("run.log"), watch_begin),
            "运行日志不是产物"
        );
        assert!(
            !super::is_new_artifact(&root.join(".DS_Store"), watch_begin),
            "隐藏文件不是产物"
        );
        assert!(
            super::is_new_artifact(&root.join("new.md"), watch_begin),
            "监听开始后写入的文件应算产物"
        );
    }
}
