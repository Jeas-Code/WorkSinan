use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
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
    /// 把附件的真实文件写入剪贴板，用户可直接在 CLI / AI 客户端里 Ctrl+V
    fn clipboard_files(&self, _paths: &[PathBuf]) -> Result<(), String> {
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

#[derive(Debug, Clone, Copy, Default)]
struct Usage {
    input_tokens: i64,
    output_tokens: i64,
    cost_usd: f64,
}

impl Usage {
    fn merge(&mut self, other: Usage) {
        // 优先采用最后一条结构化汇总值：Claude Code / Codex 的 JSON 输出会在末尾给出累计用量
        if other.input_tokens > 0 {
            self.input_tokens = other.input_tokens;
        }
        if other.output_tokens > 0 {
            self.output_tokens = other.output_tokens;
        }
        if other.cost_usd > 0.0 {
            self.cost_usd = other.cost_usd;
        }
    }

    /// 逐条累加：适用于每轮只输出增量用量的 CLI（如 Codex 多轮事件流）
    fn add(&mut self, other: Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cost_usd += other.cost_usd;
    }

    fn is_empty(&self) -> bool {
        self.input_tokens == 0 && self.output_tokens == 0 && self.cost_usd == 0.0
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
    let configured = tool
        .context_file
        .clone()
        .unwrap_or_else(|| "AGENTS.md".to_string());
    Path::new(&configured)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "AGENTS.md".to_string())
}

fn build_context_content(
    task: &Task,
    docs: &[(String, String, String)],
    workspace_root: Option<&Path>,
) -> String {
    let mut out = String::new();
    out.push_str("# WorkSinan 任务上下文\n\n");
    out.push_str("## 任务信息\n\n");
    out.push_str(&format!("- 任务 ID: {}\n", task.id));
    out.push_str(&format!("- 任务标题: {}\n", task.title));
    out.push_str(&format!("- 创建时间: {}\n", task.created_at));
    out.push_str(&format!(
        "- 自动执行: {}\n",
        if task.auto_run { "是" } else { "否" }
    ));
    out.push_str("\n## 任务描述\n\n");
    if task.description.trim().is_empty() {
        out.push_str("（未填写详细描述）\n");
    } else {
        out.push_str(task.description.trim());
        out.push('\n');
    }
    out.push_str("\n## 本地工作目录\n\n");
    match task.work_dir.as_deref() {
        Some(dir) => {
            out.push_str(&format!("- 路径: {dir}\n"));
            out.push_str("- 用途: 本次任务以该目录为 AI 工作目录，可检索资料并按任务要求修改其中的项目文件。\n");
            out.push_str("- 约束: 只改动与任务相关的内容，不要删除或重写无关文件。\n");
        }
        None => out.push_str("（本次任务未指定本地工作目录）\n"),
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
    out.push_str("\n## 任务附件\n\n");
    if task.attachments.is_empty() {
        out.push_str("（本次任务没有附件）\n");
    } else {
        out.push_str("用户在任务描述里上传了以下图片 / 文件，可直接按路径读取：\n\n");
        for attachment in &task.attachments {
            let path = workspace_root
                .map(|root| {
                    crate::attachments::absolute_path(root, attachment)
                        .to_string_lossy()
                        .to_string()
                })
                .unwrap_or_else(|| attachment.rel_path.clone());
            out.push_str(&format!(
                "- {}（{}，{} 字节）\n  - 路径: {}\n",
                attachment.name, attachment.kind, attachment.size, path
            ));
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

fn build_prompt(task: &Task, context_path: &Path, output_dir: &Path) -> String {
    let title = task.title.split_whitespace().collect::<Vec<_>>().join(" ");
    // 描述、工作目录、附件清单、任务 ID 都已在上下文文件里，prompt 只保留
    // 「做什么 + 读哪个文件 + 产物写到哪」，避免同一份内容重复计费。
    format!(
        "你是 WorkSinan 派发的执行代理。本次任务：{title}。完整上下文（任务描述、本地工作目录、关联文档与附件清单）已写入 {}，请先阅读该文件并按其要求执行。交付产物请写入 {}（绝对路径），完成后在产物目录的 RESULT.md 中写入 200 字以内的完成摘要。",
        context_path.display(),
        output_dir.display()
    )
}

struct TemplateVars {
    prompt: String,
    output_dir: String,
    workspace_root: String,
    context_file: String,
    task_id: String,
    title: String,
    work_dir: String,
}

fn substitute(template: &str, vars: &TemplateVars) -> String {
    template
        .replace("{prompt}", &vars.prompt)
        .replace("{output_dir}", &vars.output_dir)
        .replace("{workspace_root}", &vars.workspace_root)
        .replace("{context_file}", &vars.context_file)
        .replace("{task_id}", &vars.task_id)
        .replace("{title}", &vars.title)
        .replace("{work_dir}", &vars.work_dir)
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

/// Windows 上把工具名解析为真实可执行文件路径。
///
/// Rust 的 `Command::new("codex")` 在 Windows 上不会按 PATHEXT 展开到 `codex.cmd`，
/// 会直接报 "program not found"。这里用 `where` 解析出真实路径，
/// 优先取 .exe，其次 .cmd/.bat。
#[cfg(target_os = "windows")]
fn resolve_executable(exe: &str) -> String {
    let trimmed = exe.trim();
    if trimmed.is_empty() {
        return trimmed.to_string();
    }
    // 已是完整路径（含盘符或分隔符）就直接用
    let p = Path::new(trimmed);
    if p.is_file() || trimmed.contains('\\') || trimmed.contains('/') {
        return trimmed.to_string();
    }
    let out = match std::process::Command::new("cmd")
        .arg("/C")
        .arg(format!("where {trimmed}"))
        .creation_flags(0x0800_0000)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    {
        Ok(o) if o.status.success() => o,
        _ => return trimmed.to_string(),
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let candidates: Vec<String> = text
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    // 优先 .exe，其次 .cmd/.bat，最后原样
    for want in [".exe", ".cmd", ".bat"] {
        if let Some(found) = candidates
            .iter()
            .find(|c| c.to_ascii_lowercase().ends_with(want))
        {
            return found.clone();
        }
    }
    candidates
        .first()
        .cloned()
        .unwrap_or_else(|| trimmed.to_string())
}

/// macOS/Linux 上把工具名解析为真实可执行文件路径。
///
/// 从 Finder / Launchpad 启动的应用继承的是极简 PATH（通常只有
/// /usr/bin:/bin:/usr/sbin:/sbin），`codex`、`workbuddy` 这类装在
/// ~/.local/bin、/opt/homebrew/bin 里的命令直接按名字 spawn 会报
/// "No such file or directory (os error 2)"。这里补查 PATH 与常见目录。
#[cfg(not(target_os = "windows"))]
fn resolve_executable(exe: &str) -> String {
    let trimmed = exe.trim();
    if trimmed.is_empty() || trimmed.contains('/') {
        return trimmed.to_string();
    }
    if Path::new(trimmed).is_file() {
        return trimmed.to_string();
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        for rel in [".local/bin", ".cargo/bin", ".bun/bin", "bin"] {
            dirs.push(home.join(rel));
        }
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    for dir in dirs {
        let candidate = dir.join(trimmed);
        if candidate.is_file() {
            return candidate.to_string_lossy().to_string();
        }
    }
    trimmed.to_string()
}

/// 在 macOS 应用目录里按名字匹配 .app 包。
///
/// desktop 模式的 executable 通常写应用名（workbuddy / trae-cn / claude-desktop），
/// 它既不是 PATH 里的命令，也不是 .app 内的真实可执行文件名，只能交给 `open -a`。
#[cfg(target_os = "macos")]
fn find_macos_app(name: &str) -> Option<PathBuf> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = Path::new(trimmed);
    if direct
        .extension()
        .map(|ext| ext.eq_ignore_ascii_case("app"))
        .unwrap_or(false)
        && direct.exists()
    {
        return Some(direct.to_path_buf());
    }
    let want = normalize_app_name(trimmed);
    if want.is_empty() {
        return None;
    }
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
    ];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("Applications"));
    }
    for root in roots {
        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path
                .extension()
                .map(|ext| ext.eq_ignore_ascii_case("app"))
                .unwrap_or(false)
            {
                continue;
            }
            let stem = match path.file_stem().and_then(|s| s.to_str()) {
                Some(stem) => stem,
                None => continue,
            };
            let normalized = normalize_app_name(stem);
            // claude-desktop -> claudedesktop -> claude，对应 Claude.app
            let want_base = want.trim_end_matches("desktop").trim_end_matches("app");
            let app_base = normalized
                .trim_end_matches("desktop")
                .trim_end_matches("app");
            if normalized == want || app_base == want_base {
                return Some(path);
            }
        }
    }
    None
}

/// 应用名归一化：忽略大小写、空格、连字符等差异
#[cfg(target_os = "macos")]
fn normalize_app_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn build_cli_command(tool: &ToolDef, args: &[String]) -> TokioCommand {
    #[cfg(target_os = "windows")]
    {
        // 背景：不要拼成一行交给 cmd /C 解析。
        // 中文 Windows 的 cmd 默认代码页是 936(GBK)，而 Rust 传出的命令行是
        // UTF-8 字节。经 cmd 解析时中文会先被按 GBK 解码成乱码，引号随之失效，
        // prompt「你是 WorkSinan 派发的执行代理…」被按空格拆成多个参数，
        // CLI 报 error: unexpected argument 'WorkSinan' found。
        //
        // 修法：先解析真实路径，再以参数数组直接传（不经 shell 重新解析）。
        // 只有 npm 的 .cmd/.bat 包装脚本必须经 cmd，但同样逐参数传入、
        // 不拼整行字符串。
        let exe = resolve_executable(&tool.executable);
        let lower = exe.to_ascii_lowercase();
        let is_batch = lower.ends_with(".cmd") || lower.ends_with(".bat");

        if is_batch {
            let mut cmd = TokioCommand::new("cmd");
            cmd.arg("/C").arg(&exe);
            cmd.args(args);
            cmd.creation_flags(0x0800_0000);
            return cmd;
        }

        let mut cmd = TokioCommand::new(&exe);
        cmd.args(args);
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
    if let Some(n) = json_number(
        value,
        &["output_tokens", "outputTokens", "completion_tokens"],
    ) {
        usage.output_tokens = n as i64;
    }
    if let Some(n) = json_number(value, &["estimated_cost_usd", "total_cost_usd", "cost_usd"]) {
        usage.cost_usd = n;
    }
    usage
}

fn parse_usage(line: &str, mode: Option<&str>) -> Option<(Usage, &'static str)> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix("[stderr]").unwrap_or(trimmed).trim();
    let mode = mode.unwrap_or("auto");

    if mode != "text" && trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            let usage = usage_from_value(&value);
            if !usage.is_empty() {
                return Some((usage, "json"));
            }
        }
    }
    if mode == "json" {
        return None;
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
    if usage.is_empty() {
        None
    } else {
        Some((usage, "text"))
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
    let context = build_context_content(task, &docs, Some(workspace_root));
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

    let mut usage = Usage::default();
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

                if let Some((u, source)) = parse_usage(&line, usage_mode.as_deref()) {
                    if usage_aggregate == "sum" {
                        usage.add(u);
                    } else {
                        usage.merge(u);
                    }
                    usage_source = source;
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

#[allow(clippy::too_many_arguments)]
fn launch_desktop(
    task: &Task,
    tool: &ToolDef,
    tool_key: &str,
    vars: &TemplateVars,
    workspace_root: &Path,
    out_dir: &Path,
    log_path: &Path,
    db_handle: &Arc<Mutex<Connection>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    sink: &Arc<dyn EventSink>,
) -> Result<(), String> {
    let args: Vec<String> = tool
        .args_template
        .iter()
        .map(|a| substitute(a, vars))
        .collect();

    // macOS 的桌面应用通常只能通过 .app 包启动：按名字直接 spawn 会因找不到
    // 可执行文件而报 os error 2，所以先匹配 .app，再用 open -a 唤起。
    // 其余平台仍按可执行文件/命令名启动，并把名字解析成真实路径。
    #[cfg(target_os = "macos")]
    let mut command = match find_macos_app(&tool.executable) {
        Some(app) => {
            let mut cmd = std::process::Command::new("/usr/bin/open");
            cmd.arg("-a").arg(&app);
            if !args.is_empty() {
                cmd.arg("--args").args(&args);
            }
            cmd
        }
        None => {
            let mut cmd = std::process::Command::new(resolve_executable(&tool.executable));
            cmd.args(&args);
            cmd
        }
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut cmd = std::process::Command::new(resolve_executable(&tool.executable));
        cmd.args(&args);
        cmd
    };
    let run_dir = task
        .work_dir
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| out_dir.to_path_buf());
    command
        .current_dir(&run_dir)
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
            let message = format!(
                "唤起桌面工具失败（{}）: {e}；请检查 executable 配置或改用完整路径",
                tool.executable
            );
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

    let mut desktop_run_id: Option<i64> = None;
    if let Ok(conn) = db_handle.lock() {
        let _ = db::set_task_output_dir(&conn, &task.id, &out_dir.to_string_lossy());
        // 桌面工具的执行过程不可观测，派发时只给「已交付、等待接手」的低位进度；
        // 后续由产物监听兜底推进，或由桌面 AI 通过 MCP report_progress 上报真实阶段。
        let _ = db::set_task_status(&conn, &task.id, "running", Some(DESKTOP_PROGRESS_QUEUED));
        // 桌面工具无法采集用量，标记为“不适用”，不再计入“未取到用量”告警
        let _ = db::add_quota_log(
            &conn,
            tool_key,
            Some(&task.id),
            0,
            0,
            0.0,
            1,
            "not_applicable",
        );
        if let Ok(run_id) = db::insert_run(
            &conn,
            &task.id,
            tool_key,
            "desktop",
            &log_path.to_string_lossy(),
        ) {
            let _ = db::set_run_pid(&conn, run_id, pid);
            desktop_run_id = Some(run_id);
        }
    }

    // 桌面工具同样要占住 running 位：否则并发上限统计不到它，
    // 中止/删除守卫也会把正在被外部 AI 处理的任务当成空闲任务。
    // 登记为 pid=0 的“外部进程”，不参与 kill，仅用于占位与状态判断。
    let slot_token = Arc::new(());
    if let Ok(mut map) = running.lock() {
        map.insert(
            task.id.clone(),
            RunningProc {
                pid: 0,
                tool_key: tool_key.to_string(),
                aborted: false,
                kind: RunKind::Desktop,
                token: slot_token.clone(),
            },
        );
    }

    // 本次执行记录的 run_id 就是 MCP 的 claimToken（verify_claim 只校验 latest_open_run）。
    // 把凭据写进上下文文件即可，prompt 里不再重复说明，避免同一段内容计费两次。
    let claim_hint = desktop_run_id.map(|run_id| {
        format!(
            "\n\n## 进度回传（MCP）\n\n\
             - claimToken: `{run_id}`\n\
             - 端点: `http://127.0.0.1:18765/mcp`（Streamable HTTP，JSON-RPC）\n\
             - 每完成一个阶段调用 `report_progress`，参数示例：\
             `{{\"task_id\":\"{}\",\"claim_token\":\"{run_id}\",\"progress\":40,\"message\":\"已完成 A 部分\"}}`\n\
             - 进度取值 5–95；全部完成时调用 `complete_task` 提交 200 字以内摘要，进度自动置 100\n\
             - 使用原生 MCP 客户端时把该端点加入 mcpServers；也可用 curl 直接 POST 到该端点\n",
            task.id
        )
    });
    if let Some(hint) = &claim_hint {
        // 上下文文件是 AI 最先读的文件之一，追加失败也不影响本次派发
        let context_path = out_dir.join(tool.context_file.as_deref().unwrap_or("AGENTS.md"));
        if let Ok(mut file) = OpenOptions::new().append(true).open(&context_path) {
            let _ = file.write_all(hint.as_bytes());
        }
        append_log(
            log_path,
            &format!(
                "[WorkSinan] MCP 进度回传凭证：claimToken={}",
                desktop_run_id.unwrap_or_default()
            ),
        );
    }
    let prompt_text = vars.prompt.clone();
    sink.clipboard(&prompt_text);

    // 桌面客户端里 Prompt 落在输入框后，附件还需要用户自己找文件；这里把附件
    // 真实文件写进剪贴板，用户直接在 AI 客户端里 Ctrl+V 就能一起带上。
    let mut attachment_note = String::new();
    if !task.attachments.is_empty() {
        let paths: Vec<PathBuf> = task
            .attachments
            .iter()
            .map(|item| crate::attachments::absolute_path(workspace_root, item))
            .filter(|path| path.exists())
            .collect();
        match sink.clipboard_files(&paths) {
            Ok(()) => {
                attachment_note = format!(
                    "，{} 个附件已复制到剪贴板（可直接 Ctrl+V 粘进对话框）",
                    paths.len()
                )
            }
            Err(_) => {
                attachment_note =
                    "，附件已写入工作区（可在任务卡片点「复制附件」再试一次）".to_string()
            }
        }
    }
    append_log(
        log_path,
        &format!(
            "[WorkSinan] 已唤起 {}，核心 Prompt 已复制到剪贴板{}，后台监听产物目录",
            tool.name, attachment_note
        ),
    );
    sink.log(
        &task.id,
        &format!(
            "[WorkSinan] 已唤起 {}，核心 Prompt 已复制到剪贴板{}，等待你在应用内生成产物",
            tool.name, attachment_note
        ),
    );
    sink.status(&task.id, "running", DESKTOP_PROGRESS_QUEUED);
    sink.notify(
        "已唤起桌面 AI 工具",
        &format!(
            "{} 已启动，Prompt 已复制到剪贴板，产物目录 {}",
            tool.name, vars.output_dir
        ),
    );

    spawn_desktop_watcher(
        out_dir.to_path_buf(),
        task.id.clone(),
        db_handle.clone(),
        running.clone(),
        sink.clone(),
        slot_token,
    );

    Ok(())
}

/// 监听桌面产物目录：检测到产物即推进进度；超时只退出监听，不释放占位。
/// 应用重启后由 [`adopt_external_runs`] 复用同一套监听继续跟踪。
fn spawn_desktop_watcher(
    watch_dir: PathBuf,
    watch_task: String,
    watch_run_id: Arc<Mutex<Connection>>,
    watch_running: Arc<Mutex<HashMap<String, RunningProc>>>,
    watch_sink: Arc<dyn EventSink>,
    watch_token: Arc<()>,
) {
    std::thread::spawn(move || {
        use notify::{RecursiveMode, Watcher};
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = match notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        }) {
            Ok(w) => w,
            Err(_) => {
                release_desktop_slot(
                    &watch_run_id,
                    &watch_task,
                    &watch_running,
                    Some(&watch_token),
                );
                return;
            }
        };
        if watcher
            .watch(&watch_dir, RecursiveMode::NonRecursive)
            .is_err()
        {
            release_desktop_slot(
                &watch_run_id,
                &watch_task,
                &watch_running,
                Some(&watch_token),
            );
            return;
        }
        let started = Instant::now();
        // macOS 的 FSEvents 会把监听启动前刚发生的目录/文件变更补发过来，
        // 用启动时刻过滤，避免把上下文文件当成“已有产物”直接推到 80%。
        let watch_begin = std::time::SystemTime::now();
        let mut notified = false;
        let mut seen_artifacts = 0usize;
        // 一次写入通常会产生 create + modify 两条事件，按路径去重才能数清「第几份产物」
        let mut seen_paths: HashSet<PathBuf> = HashSet::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(event)) => {
                    for path in event.paths {
                        if !is_new_artifact(&path, watch_begin) {
                            continue;
                        }
                        watch_sink.output_changed(&watch_task);
                        if !seen_paths.insert(path) {
                            continue;
                        }
                        seen_artifacts += 1;
                        // 产物落盘说明桌面 AI 确实在产出：把低位占位换成真实推进。
                        // 目标值只进不退，避免覆盖 AI 通过 MCP 上报的更高进度。
                        let target = if seen_artifacts == 1 {
                            DESKTOP_PROGRESS_ARTIFACT
                        } else {
                            DESKTOP_PROGRESS_MULTI
                        };
                        if let Ok(conn) = watch_run_id.lock() {
                            bump_desktop_progress(&conn, &watch_task, target, &watch_sink);
                        }
                        if !notified {
                            notified = true;
                            watch_sink.notify("检测到新产物", "桌面 AI 工具正在向产物目录写入文件");
                        }
                    }
                }
                Ok(Err(_)) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // 超过监听窗口仍未收到「完成任务」指令时，认为外部 AI 已结束；
                    // 但用户如果已经手动完成并重新派发，新一轮的占位不能被这里清掉，
                    // 所以超时只退出监听，不释放占位（用户仍可点击「标记完成」收尾）。
                    if started.elapsed() > Duration::from_secs(DESKTOP_WATCH_SECONDS) {
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    release_desktop_slot(
                        &watch_run_id,
                        &watch_task,
                        &watch_running,
                        Some(&watch_token),
                    );
                    break;
                }
            }
        }
    });
}

/// 判断文件变更事件是否代表本次执行新产出的交付物：
/// - 目录事件（macOS 会给监听目录本身发事件）和隐藏文件不算；
/// - 脚手架文件（上下文、日志、结果摘要）不算；
/// - 监听启动前就存在的历史文件不算（FSEvents 会补发启动前的变更）。
fn is_new_artifact(path: &Path, started_at: std::time::SystemTime) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some(name) = path.file_name().map(|n| n.to_string_lossy()) else {
        return false;
    };
    if name.starts_with('.') {
        return false;
    }
    if matches!(
        name.as_ref(),
        "run.log" | "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" | "RESULT.md"
    ) {
        return false;
    }
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .map(|modified| modified.duration_since(started_at).is_ok())
        .unwrap_or(false)
}

/// 应用重启后接管仍在外部执行的任务：恢复 running 占位并重新挂上产物监听。
/// 外部执行在应用退出后仍会继续，不能按「中断」复位，否则 UI 会显示失败、
/// MCP claimToken 也会失效，AI 无法回传进度或提交完成。
/// 返回接管的任务数。
pub fn adopt_external_runs(
    workspace_root: &Path,
    db_handle: &Arc<Mutex<Connection>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    sink: &Arc<dyn EventSink>,
) -> usize {
    let runs = match db_handle.lock() {
        Ok(conn) => db::list_external_runs(&conn).unwrap_or_default(),
        Err(_) => return 0,
    };
    let mut adopted = 0usize;
    for run in runs {
        let kind = if run.mode == "desktop" {
            RunKind::Desktop
        } else {
            RunKind::Mcp
        };
        let token = Arc::new(());
        // 同一任务可能残留多条未结束的外部执行记录：已占位就跳过，
        // 避免覆盖正在跟踪的 token、重复挂监听。
        let inserted = match running.lock() {
            Ok(mut map) => {
                if map.contains_key(&run.task_id) {
                    false
                } else {
                    map.insert(
                        run.task_id.clone(),
                        RunningProc {
                            pid: 0,
                            tool_key: run.tool_key.clone(),
                            aborted: false,
                            kind,
                            token: token.clone(),
                        },
                    );
                    true
                }
            }
            Err(_) => false,
        };
        if !inserted {
            continue;
        }
        adopted += 1;
        if kind != RunKind::Desktop {
            continue;
        }
        let out_dir = run
            .output_dir
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| output_dir_for(workspace_root, &run.task_id));
        if fs::create_dir_all(&out_dir).is_err() {
            continue;
        }
        spawn_desktop_watcher(
            out_dir,
            run.task_id.clone(),
            db_handle.clone(),
            running.clone(),
            sink.clone(),
            token,
        );
    }
    adopted
}

/// 桌面任务派发后的占位进度：表示「已交付、等待桌面 AI 接手」，不代表真实执行量。
const DESKTOP_PROGRESS_QUEUED: i64 = 10;
/// 监听窗口内首次检测到产物落盘时的兜底进度。
const DESKTOP_PROGRESS_ARTIFACT: i64 = 80;
/// 继续有新产物落盘时的兜底进度；真正的 100 仍需 complete_task 或人工确认。
const DESKTOP_PROGRESS_MULTI: i64 = 90;

/// 只进不退地推进桌面任务进度：桌面 AI 若已通过 MCP 报过更高值，这里保留原值。
fn bump_desktop_progress(conn: &Connection, task_id: &str, target: i64, sink: &Arc<dyn EventSink>) {
    let Ok(Some(task)) = db::get_task(conn, task_id) else {
        return;
    };
    if task.status != "running" || task.progress >= target {
        return;
    }
    let _ = db::set_task_progress(conn, task_id, target);
    sink.status(task_id, "running", target);
    sink.log(
        task_id,
        &format!("[WorkSinan] 产物已落盘，进度自动推进到 {target}%"),
    );
}

/// 桌面工具外部执行的监听时长：超过后自动释放占位
const DESKTOP_WATCH_SECONDS: u64 = 1800;

/// 释放外部执行（桌面 / MCP）的 running 占位。
/// 传入 `expected` 时只释放「同一轮」占位：任务完成后被重新派发，旧监听线程
/// 不应把新一轮的占位一起删掉；`None` 表示用户主动操作（中止、人工完成）无条件释放。
fn release_desktop_slot(
    db_handle: &Arc<Mutex<Connection>>,
    task_id: &str,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    expected: Option<&Arc<()>>,
) {
    if let Ok(mut map) = running.lock() {
        let owns_slot = match map.get(task_id) {
            Some(proc) => match expected {
                Some(token) => Arc::ptr_eq(&proc.token, token),
                None => true,
            },
            None => false,
        };
        if owns_slot {
            map.remove(task_id);
        }
    }
    if let Ok(conn) = db_handle.lock() {
        if let Ok(Some(run_id)) = db::latest_open_run(&conn, task_id) {
            let _ = db::finish_run(&conn, run_id, 0);
        }
    }
}

/// 桌面工具执行完毕：用户点击「完成任务」后落 RESULT.md、结束执行记录并转为待审核。
/// 返回产物目录，便于前端立刻刷新。
pub fn complete_desktop_task(
    db_handle: &Arc<Mutex<Connection>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    root: &Path,
    task_id: &str,
    summary: &str,
) -> Result<(), String> {
    let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, task_id)?.ok_or_else(|| "任务不存在".to_string())?;
    // 桌面任务在外部执行期间保持 running；已有一次人工完成的记录仍是 running（进度 100），
    // 所以这里只排斥「不是 running」的状态。
    if task.status != "running" {
        return Err(format!(
            "任务状态为 {}，只有执行中的桌面任务可以手动完成",
            task.status
        ));
    }
    let tool_key = task
        .assigned_tool
        .clone()
        .unwrap_or_else(|| "mcp".to_string());
    // 必须由桌面工具占位：pid=0 的 MCP 领取同样在表里，但那条路径有自己的 complete_task
    let tracked = running
        .lock()
        .map(|map| {
            map.get(task_id)
                .map(|proc| proc.kind == RunKind::Desktop && proc.tool_key == tool_key)
                .unwrap_or(false)
        })
        .unwrap_or(false);
    if !tracked {
        return Err("该任务不是由桌面工具发起的执行，请使用审核按钮".to_string());
    }

    let out_dir: PathBuf = task
        .output_dir
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| output_dir_for(root, &task.id));
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建产物目录失败: {e}"))?;
    let summary_text = summary.trim();
    let content = format!(
        "# 桌面工具执行完成\n\n- 完成时间：{}\n- 摘要：{}\n",
        db::now_string(),
        if summary_text.is_empty() {
            "（未填写摘要，以产物目录中的文件为准）"
        } else {
            summary_text
        }
    );
    fs::write(out_dir.join("RESULT.md"), content)
        .map_err(|e| format!("写入 RESULT.md 失败: {e}"))?;

    let log_path = out_dir.join("run.log");
    append_log(
        &log_path,
        &format!("[WorkSinan] 桌面工具任务已由用户标记完成：{summary_text}"),
    );

    db::set_task_status(&conn, task_id, "waiting_review", Some(100))?;
    if let Ok(Some(run_id)) = db::latest_open_run(&conn, task_id) {
        let _ = db::finish_run(&conn, run_id, 0);
    }
    drop(conn);

    if let Ok(mut map) = running.lock() {
        map.remove(task_id);
    }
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
fn notify_quota_threshold(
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

// ------------------------------------------------------------------ 产物

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactInfo {
    pub name: String,
    pub rel_path: String,
    pub size: u64,
    pub modified_at: String,
    pub kind: String,
}

/// 产物清单。`truncated` 表示因为层数/数量上限有文件没被列出，
/// 界面必须据此提示「还有更多」，否则用户会以为是全部产物。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactListing {
    pub items: Vec<ArtifactInfo>,
    pub truncated: bool,
    pub max_files: usize,
    pub max_depth: usize,
}

impl Default for ArtifactListing {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            truncated: false,
            max_files: ARTIFACT_MAX_FILES,
            max_depth: ARTIFACT_MAX_DEPTH,
        }
    }
}

fn artifact_kind(name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "md" | "markdown" => "markdown",
        "txt" | "log" | "json" | "jsonl" | "csv" | "tsv" | "yaml" | "yml" | "toml" | "xml"
        | "html" | "css" | "js" | "ts" | "tsx" | "jsx" | "rs" | "py" | "sh" | "ps1" => "text",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => "image",
        _ => "binary",
    }
}

fn is_hidden_artifact(name: &str) -> bool {
    matches!(name, "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" | "run.log")
}

pub fn artifact_dir(workspace_root: &Path, task: &Task) -> PathBuf {
    task.output_dir
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| output_dir_for(workspace_root, &task.id))
}

const ARTIFACT_MAX_DEPTH: usize = 3;
const ARTIFACT_MAX_FILES: usize = 500;
const IMAGE_PREVIEW_MAX_BYTES: u64 = 5 * 1024 * 1024;
const TEXT_PREVIEW_MAX_BYTES: u64 = 2 * 1024 * 1024;

/// 递归（有限深度）判断目录下是否存在会被列出的文件，用来区分
/// 「层数超限但里面确实还有内容」和「只是一串空目录」。
fn dir_has_visible_file(dir: &Path, depth: usize) -> bool {
    if depth > 8 {
        // 深到这个程度，保守认为还有内容，宁可多提示一次
        return true;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || is_hidden_artifact(&name) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if dir_has_visible_file(&path, depth + 1) {
                return true;
            }
            continue;
        }
        return true;
    }
    false
}

fn collect_artifacts(
    dir: &Path,
    base: &Path,
    depth: usize,
    items: &mut Vec<ArtifactInfo>,
    truncated: &mut bool,
) {
    if items.len() >= ARTIFACT_MAX_FILES {
        *truncated = true;
        return;
    }
    if depth > ARTIFACT_MAX_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if items.len() >= ARTIFACT_MAX_FILES {
            *truncated = true;
            break;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if depth >= ARTIFACT_MAX_DEPTH {
                // 到了层数上限就不再下钻；只有里面确实还有可见文件时才标记「列表不全」，
                // 空目录不该让界面误报截断
                if dir_has_visible_file(&path, 0) {
                    *truncated = true;
                }
                continue;
            }
            collect_artifacts(&path, base, depth + 1, items, truncated);
            continue;
        }
        if !path.is_file() || is_hidden_artifact(&name) {
            continue;
        }
        let meta = entry.metadata().ok();
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified_at = meta
            .and_then(|m| m.modified().ok())
            .map(|t| {
                let dt: chrono::DateTime<chrono::Local> = t.into();
                dt.format("%Y-%m-%d %H:%M:%S").to_string()
            })
            .unwrap_or_default();
        let rel_path = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("/");
        items.push(ArtifactInfo {
            name,
            rel_path: rel_path.clone(),
            size,
            modified_at,
            kind: artifact_kind(&rel_path).to_string(),
        });
    }
}

/// 递归列出产物目录中的交付文件（最多 3 层、500 个，RESULT.md 置顶）
pub fn list_artifacts(workspace_root: &Path, task: &Task) -> Result<ArtifactListing, String> {
    let dir = artifact_dir(workspace_root, task);
    if !dir.exists() {
        return Ok(ArtifactListing::default());
    }
    let mut items = Vec::new();
    let mut truncated = false;
    collect_artifacts(&dir, &dir, 0, &mut items, &mut truncated);
    items.sort_by(|a, b| {
        let a_top = a.rel_path != "RESULT.md";
        let b_top = b.rel_path != "RESULT.md";
        a_top
            .cmp(&b_top)
            .then_with(|| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()))
    });
    Ok(ArtifactListing {
        items,
        truncated,
        ..ArtifactListing::default()
    })
}

/// 将字节编码为 base64，用于图片产物的内联预览
fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) as usize & 0x3f] as char);
        out.push(TABLE[(triple >> 12) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(triple >> 6) as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[triple as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn image_mime(rel_path: &str) -> &'static str {
    match Path::new(rel_path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => "image/png",
    }
}

/// 读取产物：文本返回原文，图片返回 data URL；二进制或超大文件返回明确错误
pub fn read_artifact(workspace_root: &Path, task: &Task, rel_path: &str) -> Result<String, String> {
    let rel = rel_path.trim().replace('\\', "/");
    if rel.is_empty()
        || rel.starts_with('/')
        || rel
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("非法产物路径".to_string());
    }
    let dir = artifact_dir(workspace_root, task);
    let path = dir.join(&rel);
    let canon_dir = dir
        .canonicalize()
        .map_err(|_| format!("产物目录不可用: {}", dir.display()))?;
    let canon = path
        .canonicalize()
        .map_err(|_| format!("产物不存在: {rel}"))?;
    if !canon.starts_with(&canon_dir) {
        return Err("检测到越权路径访问，已拒绝".to_string());
    }
    let meta = fs::metadata(&canon).map_err(|e| format!("读取产物信息失败: {e}"))?;
    if !meta.is_file() {
        return Err("只支持预览文件".to_string());
    }
    let kind = artifact_kind(&rel);
    if kind == "binary" {
        return Err("二进制产物不支持内联预览，请打开产物目录".to_string());
    }
    if kind == "image" {
        if meta.len() > IMAGE_PREVIEW_MAX_BYTES {
            return Err("图片超过 5MB，请打开产物目录查看".to_string());
        }
        let bytes = fs::read(&canon).map_err(|e| format!("读取产物失败: {e}"))?;
        return Ok(format!(
            "data:{};base64,{}",
            image_mime(&rel),
            base64_encode(&bytes)
        ));
    }
    if meta.len() > TEXT_PREVIEW_MAX_BYTES {
        return Err("文件超过 2MB，请打开产物目录查看".to_string());
    }
    let bytes = fs::read(&canon).map_err(|e| format!("读取产物失败: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

/// 探测单个命令是否可执行（供工具状态监控使用）
pub fn shell_command(line: &str) -> TokioCommand {
    #[cfg(target_os = "windows")]
    {
        // 同 build_cli_command：先切 UTF-8 代码页，避免中文参数被按 GBK 解码成乱码。
        let mut cmd = TokioCommand::new("cmd");
        cmd.arg("/C").arg(format!("chcp 65001 >nul & {line}"));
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

#[cfg(test)]
mod tests {
    use super::{base64_encode, list_artifacts, quote_arg_windows, ARTIFACT_MAX_DEPTH};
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
    fn base64_encoding_matches_rfc4648() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(&[0xff, 0xfe, 0xfd]), "//79");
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
        std::thread::sleep(std::time::Duration::from_millis(20));
        let watch_begin = std::time::SystemTime::now();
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
