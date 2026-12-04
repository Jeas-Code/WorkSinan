use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command as TokioCommand;
use tokio::sync::mpsc;

use crate::config::{ConfigBundle, ToolDef};
use crate::db::{self, Task};
use crate::workspace;

/// 后端向前端/系统推送事件的抽象，便于桌面端与命令行自检共用同一套执行器
pub trait EventSink: Send + Sync {
    fn log(&self, task_id: &str, line: &str);
    fn status(&self, task_id: &str, status: &str, progress: i64);
    fn notify(&self, title: &str, body: &str);
    fn output_changed(&self, _task_id: &str) {}
    fn clipboard(&self, _text: &str) {}
}

#[derive(Debug, Clone)]
pub struct RunningProc {
    pub pid: u32,
    pub tool_key: String,
    pub aborted: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Usage {
    input_tokens: i64,
    output_tokens: i64,
    cost_usd: f64,
}

impl Usage {
    fn merge(&mut self, other: Usage) {
        self.input_tokens = self.input_tokens.max(other.input_tokens);
        self.output_tokens = self.output_tokens.max(other.output_tokens);
        self.cost_usd = self.cost_usd.max(other.cost_usd);
    }
}

struct StreamLine {
    stderr: bool,
    line: String,
}

pub fn output_dir_for(workspace_root: &Path, task_id: &str) -> PathBuf {
    workspace_root.join("outputs").join(task_id)
}

fn append_log(path: &Path, line: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn context_file_name(tool: &ToolDef) -> String {
    let configured = tool.context_file.clone().unwrap_or_else(|| "AGENTS.md".to_string());
    Path::new(&configured)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "AGENTS.md".to_string())
}

fn build_context_content(task: &Task, docs: &[(String, String, String)]) -> String {
    let mut out = String::new();
    out.push_str("# WorkSinan 任务上下文\n\n");
    out.push_str("## 任务信息\n\n");
    out.push_str(&format!("- 任务 ID: {}\n", task.id));
    out.push_str(&format!("- 任务标题: {}\n", task.title));
    out.push_str(&format!("- 创建时间: {}\n", task.created_at));
    out.push_str(&format!("- 自动执行: {}\n", if task.auto_run { "是" } else { "否" }));
    out.push_str("\n## 任务描述\n\n");
    if task.description.trim().is_empty() {
        out.push_str("（未填写详细描述）\n");
    } else {
        out.push_str(task.description.trim());
        out.push('\n');
    }
    out.push_str("\n## 关联知识库 / 会议文档\n\n");
    if docs.is_empty() {
        out.push_str("（本次任务未关联文档）\n");
    } else {
        for (rel_path, title, content) in docs {
            out.push_str(&format!("### {title}\n\n"));
            out.push_str(&format!("> 来源: {rel_path}\n\n"));
            out.push_str(content.trim());
            out.push_str("\n\n---\n\n");
        }
    }
    out.push_str("\n> 本文件由 WorkSinan 自动生成，用于向 AI 工具注入任务上下文。\n");
    out
}

fn load_context_docs(
    conn: &Connection,
    root: &Path,
    task: &Task,
) -> Result<Vec<(String, String, String)>, String> {
    let mut result = Vec::new();
    for id in &task.context_doc_ids {
        if let Some(doc) = db::get_document_by_id(conn, id)? {
            let content = workspace::read_document(root, &doc.rel_path)
                .unwrap_or_else(|e| format!("（读取失败: {e}）"));
            result.push((doc.rel_path.clone(), doc.title.clone(), content));
        }
    }
    Ok(result)
}

fn build_prompt(task: &Task, context_file: &str, output_dir: &Path) -> String {
    let title = task.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let desc = task
        .description
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "你是 WorkSinan 派发的执行代理。任务：{title}。说明：{desc}。完整上下文已写入当前工作目录的 {context_file}，请先阅读该文件。所有产物请写入当前工作目录 {}，完成后在 RESULT.md 中写入 200 字以内的完成摘要。任务ID：{}",
        output_dir.to_string_lossy(),
        task.id
    )
}

struct TemplateVars {
    prompt: String,
    output_dir: String,
    workspace_root: String,
    context_file: String,
    task_id: String,
    title: String,
}

fn substitute(template: &str, vars: &TemplateVars) -> String {
    template
        .replace("{prompt}", &vars.prompt)
        .replace("{output_dir}", &vars.output_dir)
        .replace("{workspace_root}", &vars.workspace_root)
        .replace("{context_file}", &vars.context_file)
        .replace("{task_id}", &vars.task_id)
        .replace("{title}", &vars.title)
}

#[allow(dead_code)]
fn quote_arg_windows(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    if arg
        .chars()
        .any(|c| c.is_whitespace() || "\"&|<>^()".contains(c))
    {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

#[allow(dead_code)]
fn quote_arg_unix(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    if arg
        .chars()
        .all(|c| c.is_alphanumeric() || "-_./:=@%+,".contains(c))
    {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

fn build_cli_command(tool: &ToolDef, args: &[String]) -> TokioCommand {
    #[cfg(target_os = "windows")]
    {
        let mut line = quote_arg_windows(&tool.executable);
        for arg in args {
            line.push(' ');
            line.push_str(&quote_arg_windows(arg));
        }
        let mut cmd = TokioCommand::new("cmd");
        cmd.arg("/C").arg(line);
        cmd.creation_flags(0x0800_0000);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        let shell = if Path::new("/bin/zsh").exists() {
            "/bin/zsh"
        } else {
            "/bin/bash"
        };
        let mut line = quote_arg_unix(&tool.executable);
        for arg in args {
            line.push(' ');
            line.push_str(&quote_arg_unix(arg));
        }
        let mut cmd = TokioCommand::new(shell);
        cmd.arg("-l").arg("-c").arg(line);
        cmd
    }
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

fn json_number(value: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(n) = value.get(*key).and_then(|v| v.as_f64()) {
            return Some(n);
        }
    }
    None
}

fn usage_from_value(value: &Value) -> Usage {
    let mut usage = Usage::default();
    if let Some(v) = value.get("usage") {
        usage.merge(usage_from_value(v));
    }
    if let Some(v) = value.get("message").and_then(|m| m.get("usage")) {
        usage.merge(usage_from_value(v));
    }
    if let Some(n) = json_number(value, &["input_tokens", "inputTokens", "prompt_tokens"]) {
        usage.input_tokens = n as i64;
    }
    if let Some(n) = json_number(value, &["output_tokens", "outputTokens", "completion_tokens"]) {
        usage.output_tokens = n as i64;
    }
    if let Some(n) = json_number(
        value,
        &["estimated_cost_usd", "total_cost_usd", "cost_usd"],
    ) {
        usage.cost_usd = n;
    }
    usage
}

fn parse_usage(line: &str) -> Option<Usage> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix("[stderr]").unwrap_or(trimmed).trim();

    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            let usage = usage_from_value(&value);
            if usage.input_tokens > 0 || usage.output_tokens > 0 || usage.cost_usd > 0.0 {
                return Some(usage);
            }
        }
    }

    let lower = trimmed.to_lowercase();
    if !(lower.contains("token") || lower.contains("cost")) {
        return None;
    }

    fn number_after(text: &str, key: &str) -> Option<f64> {
        let pos = text.find(key)?;
        let rest = &text[pos + key.len()..];
        let mut num = String::new();
        let mut started = false;
        for ch in rest.chars() {
            if ch.is_ascii_digit() || ch == '.' {
                started = true;
                num.push(ch);
            } else if started {
                break;
            } else if ch == ':' || ch == '=' || ch.is_whitespace() {
                continue;
            } else {
                break;
            }
        }
        num.parse::<f64>().ok()
    }

    let mut usage = Usage::default();
    if let Some(n) = number_after(&lower, "input token") {
        usage.input_tokens = n as i64;
    } else if let Some(n) = number_after(&lower, "input_tokens") {
        usage.input_tokens = n as i64;
    }
    if let Some(n) = number_after(&lower, "output token") {
        usage.output_tokens = n as i64;
    } else if let Some(n) = number_after(&lower, "output_tokens") {
        usage.output_tokens = n as i64;
    }
    if let Some(n) = number_after(&lower, "cost") {
        usage.cost_usd = n;
    }
    if usage.input_tokens > 0 || usage.output_tokens > 0 || usage.cost_usd > 0.0 {
        Some(usage)
    } else {
        None
    }
}

/// 工具不输出百分比时的进度估算：随时间向 92% 渐近，避免进度条长时间停在 5%
fn estimate_progress(elapsed: Duration) -> i64 {
    let seconds = elapsed.as_secs_f64();
    let value = 10.0 + 82.0 * (1.0 - (-seconds / 150.0).exp());
    (value.round() as i64).clamp(10, 92)
}

fn publish_progress(
    db_handle: &Arc<Mutex<Connection>>,
    sink: &Arc<dyn EventSink>,
    task_id: &str,
    progress: i64,
) {
    if let Ok(conn) = db_handle.lock() {
        let _ = db::set_task_progress(&conn, task_id, progress);
    }
    sink.status(task_id, "running", progress);
}

fn parse_progress(line: &str) -> Option<i64> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let mut j = i;
            while j > 0 && bytes[j - 1].is_ascii_digit() {
                j -= 1;
            }
            if j < i {
                if let Ok(value) = line[j..i].parse::<i64>() {
                    return Some(value.clamp(0, 100));
                }
            }
        }
        i += 1;
    }
    None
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

/// 创建产物目录并向其中写入上下文文件，返回 (产物目录, 上下文文件路径)
pub fn prepare_context(
    workspace_root: &Path,
    conn: &Connection,
    task: &Task,
    context_file: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let out_dir = output_dir_for(workspace_root, &task.id);
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建产物目录失败: {e}"))?;
    let docs = load_context_docs(conn, workspace_root, task)?;
    let context = build_context_content(task, &docs);
    let context_path = out_dir.join(context_file);
    fs::write(&context_path, context).map_err(|e| format!("写入上下文文件失败: {e}"))?;
    Ok((out_dir, context_path))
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
            return Err(format!("{} 额度已超限（{}），请更换工具或重置统计", tool.name, check.message));
        }
        if tool.mode != "cli" && tool.mode != "desktop" {
            return Err(format!("工具 {} 的 mode 配置无效: {}", tool.name, tool.mode));
        }
        (task, key, tool)
    };

    let context_file = context_file_name(&tool);
    let (out_dir, context_path) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        prepare_context(&workspace_root, &conn, &task, &context_file)?
    };
    let log_path = out_dir.join("run.log");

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
    let prompt = build_prompt(&task, &context_file, &out_dir);
    let vars = TemplateVars {
        prompt: prompt.clone(),
        output_dir: out_dir.to_string_lossy().to_string(),
        workspace_root: workspace_root.to_string_lossy().to_string(),
        context_file: context_file.clone(),
        task_id: task.id.clone(),
        title: task.title.clone(),
    };

    sink.log(
        &task_id,
        &format!(
            "[WorkSinan] 已生成上下文 {}，产物目录 {}",
            context_path.display(),
            out_dir.display()
        ),
    );
    append_log(
        &log_path,
        &format!("[WorkSinan] 上下文文件: {}", context_path.display()),
    );
    sink.status(&task_id, "running", 5);

    if tool.mode == "desktop" {
        return launch_desktop(
            &task,
            &tool,
            &tool_key,
            &vars,
            &out_dir,
            &log_path,
            &db_handle,
            &sink,
        );
    }

    let run_id = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        db::insert_run(&conn, &task_id, &tool_key, "cli", &log_path.to_string_lossy())?
    };

    let args: Vec<String> = tool
        .args_template
        .iter()
        .map(|a| substitute(a, &vars))
        .collect();
    let mut cmd = build_cli_command(&tool, &args);
    cmd.current_dir(&out_dir)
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
            RunningProc {
                pid,
                tool_key: tool_key.clone(),
                aborted: false,
            },
        );
    }

    append_log(&log_path, &format!("[WorkSinan] 子进程 PID: {pid}"));

    let monitor_db = db_handle.clone();
    let monitor_running = running.clone();
    let monitor_sink = sink.clone();
    let monitor_task_id = task_id.clone();
    let monitor_tool_key = tool_key.clone();
    let monitor_title = task.title.clone();
    let monitor_log = log_path.clone();

    tokio::spawn(async move {
        monitor_cli(
            &mut child,
            monitor_task_id,
            monitor_title,
            monitor_tool_key,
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

    let mut usage = Usage::default();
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

                if let Some(u) = parse_usage(&line) {
                    usage.merge(u);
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

    if let Ok(conn) = db_handle.lock() {
        let _ = db::finish_run(&conn, run_id, exit_code);
        let _ = db::add_quota_log(
            &conn,
            &tool_key,
            Some(&task_id),
            usage.input_tokens,
            usage.output_tokens,
            usage.cost_usd,
            1,
        );
        let _ = db::set_task_status(&conn, &task_id, status, Some(progress));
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

#[allow(clippy::too_many_arguments)]
fn launch_desktop(
    task: &Task,
    tool: &ToolDef,
    tool_key: &str,
    vars: &TemplateVars,
    out_dir: &Path,
    log_path: &Path,
    db_handle: &Arc<Mutex<Connection>>,
    sink: &Arc<dyn EventSink>,
) -> Result<(), String> {
    let args: Vec<String> = tool
        .args_template
        .iter()
        .map(|a| substitute(a, vars))
        .collect();

    let mut command = std::process::Command::new(&tool.executable);
    command
        .args(&args)
        .current_dir(out_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0000_0008);
    }

    let pid = match command.spawn() {
        Ok(child) => child.id(),
        Err(e) => {
            let message = format!("唤起桌面工具失败: {e}");
            if let Ok(conn) = db_handle.lock() {
                let _ = db::set_task_status(&conn, &task.id, "failed", Some(0));
            }
            append_log(log_path, &format!("[WorkSinan] {message}"));
            sink.log(&task.id, &format!("[WorkSinan] {message}"));
            sink.status(&task.id, "failed", 0);
            sink.notify("唤起桌面工具失败", &message);
            return Err(message);
        }
    };

    if let Ok(conn) = db_handle.lock() {
        let _ = db::set_task_output_dir(&conn, &task.id, &out_dir.to_string_lossy());
        let _ = db::set_task_status(&conn, &task.id, "waiting_review", Some(50));
        let _ = db::add_quota_log(&conn, tool_key, Some(&task.id), 0, 0, 0.0, 1);
        if let Ok(run_id) = db::insert_run(
            &conn,
            &task.id,
            tool_key,
            "desktop",
            &log_path.to_string_lossy(),
        ) {
            let _ = db::set_run_pid(&conn, run_id, pid);
            let _ = db::finish_run(&conn, run_id, 0);
        }
    }

    sink.clipboard(&vars.prompt);
    append_log(
        log_path,
        &format!(
            "[WorkSinan] 已唤起 {}，核心 Prompt 已复制到剪贴板，后台监听产物目录",
            tool.name
        ),
    );
    sink.log(
        &task.id,
        &format!(
            "[WorkSinan] 已唤起 {}，核心 Prompt 已复制到剪贴板，等待你在应用内生成产物",
            tool.name
        ),
    );
    sink.status(&task.id, "waiting_review", 50);
    sink.notify(
        "已唤起桌面 AI 工具",
        &format!(
            "{} 已启动，Prompt 已复制到剪贴板，产物目录 {}",
            tool.name, vars.output_dir
        ),
    );

    let watch_dir = out_dir.to_path_buf();
    let watch_task = task.id.clone();
    let watch_sink = sink.clone();
    std::thread::spawn(move || {
        use notify::{RecursiveMode, Watcher};
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = match notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        }) {
            Ok(w) => w,
            Err(_) => return,
        };
        if watcher.watch(&watch_dir, RecursiveMode::NonRecursive).is_err() {
            return;
        }
        let started = Instant::now();
        let mut notified = false;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(event)) => {
                    for path in event.paths {
                        if path
                            .file_name()
                            .map(|n| n == "run.log" || n == "AGENTS.md" || n == "CLAUDE.md" || n == "GEMINI.md")
                            .unwrap_or(false)
                        {
                            continue;
                        }
                        watch_sink.output_changed(&watch_task);
                        if !notified {
                            notified = true;
                            watch_sink.notify("检测到新产物", "桌面 AI 工具正在向产物目录写入文件");
                        }
                    }
                }
                Ok(Err(_)) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if started.elapsed() > Duration::from_secs(1800) {
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    Ok(())
}

fn kill_pid(pid: u32) -> Result<(), String> {
    if pid == 0 {
        return Err("未获取到子进程 PID".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let status = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .status()
            .map_err(|e| format!("执行 taskkill 失败: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("taskkill 退出码异常: {status}"))
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let status = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .map_err(|e| format!("执行 kill 失败: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("kill 退出码异常: {status}"))
        }
    }
}

pub fn abort_task(
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    task_id: &str,
) -> Result<(), String> {
    let pid = {
        let mut map = running.lock().map_err(|_| "运行状态不可用".to_string())?;
        match map.get_mut(task_id) {
            Some(proc) => {
                proc.aborted = true;
                proc.pid
            }
            None => return Err("该任务当前没有正在运行的子进程".to_string()),
        }
    };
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

/// 探测单个命令是否可执行（供工具状态监控使用）
pub fn shell_command(line: &str) -> TokioCommand {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = TokioCommand::new("cmd");
        cmd.arg("/C").arg(line);
        cmd.creation_flags(0x0800_0000);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        let shell = if Path::new("/bin/zsh").exists() {
            "/bin/zsh"
        } else {
            "/bin/bash"
        };
        let mut cmd = TokioCommand::new(shell);
        cmd.arg("-l").arg("-c").arg(line);
        cmd
    }
}
