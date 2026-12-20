use std::fs;
#[cfg(not(target_os = "windows"))]
use std::os::unix::process::CommandExt;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use std::process::Stdio;

use serde_json::json;

use tokio::process::Command as TokioCommand;

use crate::config::ToolDef;

#[allow(dead_code)]
pub(crate) fn quote_arg_windows(arg: &str) -> String {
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
pub(crate) fn quote_arg_unix(arg: &str) -> String {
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
pub(crate) fn resolve_executable(exe: &str) -> String {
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
pub(crate) fn resolve_executable(exe: &str) -> String {
    let trimmed = exe.trim();
    if trimmed.is_empty() || trimmed.contains('/') {
        return trimmed.to_string();
    }
    if Path::new(trimmed).is_file() {
        return trimmed.to_string();
    }
    match locate_executable(trimmed) {
        Some(path) => path.to_string_lossy().to_string(),
        None => trimmed.to_string(),
    }
}

/// 按名字在 PATH 与常见安装目录里找真实可执行文件。
///
/// GUI 进程继承的是极简 PATH，`codex`、`claude` 这类装在 ~/.local/bin 的命令
/// 直接查 PATH 会漏掉；探测与启动都复用这份目录列表，避免两处结果不一致。
#[cfg(not(target_os = "windows"))]
pub fn locate_executable(name: &str) -> Option<PathBuf> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('/') {
        let path = PathBuf::from(trimmed);
        return path.is_file().then_some(path);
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
            return Some(candidate);
        }
    }
    None
}

/// 在 macOS 应用目录里按名字匹配 .app 包。
///
/// desktop 模式的 executable 通常写应用名（workbuddy / trae-cn / claude-desktop），
/// 它既不是 PATH 里的命令，也不是 .app 内的真实可执行文件名，只能交给 `open -a`。
#[cfg(target_os = "macos")]
pub fn find_macos_app(name: &str) -> Option<PathBuf> {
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

/// 从 `.app/Contents/MacOS/<二进制>` 这类内部路径反推出所在的应用包。
/// 配置里写完整可执行文件路径时，探测结果应展示应用包而不是内部二进制。
#[cfg(target_os = "macos")]
pub fn app_bundle_from_path(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|part| {
            part.extension()
                .map(|ext| ext.eq_ignore_ascii_case("app"))
                .unwrap_or(false)
                && part.exists()
        })
        .map(Path::to_path_buf)
}

/// macOS / Linux 下为子进程补齐常见工具目录（Homebrew、nvm、npm 全局、~/.local/bin 等），
/// 防止从 Finder / .app 启动时继承极简 PATH 导致 `lark-cli`、`node` 等命令 `not found`。
#[cfg(not(target_os = "windows"))]
fn enhanced_unix_path() -> String {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for sys in ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"] {
        let p = PathBuf::from(sys);
        if p.is_dir() {
            dirs.push(p);
        }
    }
    if let Some(home) = dirs::home_dir() {
        for rel in [
            ".local/bin",
            ".npm-global/bin",
            ".volta/bin",
            ".bun/bin",
            ".cargo/bin",
            "bin",
        ] {
            let p = home.join(rel);
            if p.is_dir() {
                dirs.push(p);
            }
        }
        // 兼容 nvm 安装的 Node / 全局 CLI（如 lark-cli），取最新版本 bin 目录
        let nvm_versions = home.join(".nvm").join("versions").join("node");
        if let Ok(entries) = std::fs::read_dir(&nvm_versions) {
            let mut bins: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path().join("bin"))
                .filter(|p| p.is_dir())
                .collect();
            bins.sort();
            if let Some(latest) = bins.pop() {
                dirs.push(latest);
            }
        }
    }
    if let Some(existing) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&existing) {
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    std::env::join_paths(dirs)
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|_| "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin".to_string())
}

fn is_agy_print_flag(arg: &str) -> bool {
    arg == "-p"
        || arg == "--print"
        || arg == "--prompt"
        || arg.starts_with("-p=")
        || arg.starts_with("--print=")
        || arg.starts_with("--prompt=")
}

fn executable_stem(tool_executable: &str) -> String {
    let file_name = tool_executable
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// 运行期兼容修正：
/// 1. Claude Code CLI 使用 `-p`/`--print` 搭配 `--output-format stream-json` 时强制要求 `--verbose`；
/// 2. 非交互模式（`-p`/`--print`/`--prompt`）若未显式声明权限策略，为 Claude Code 与 Antigravity CLI
///    (`agy` / `jetski`) 自动补齐 `--dangerously-skip-permissions`，避免后台无终端审批时 MCP/写文件/终端工具被静默拒绝；
///    （注意：不再强行注入 `--model`，由用户本机 Claude Code 配置或 `tools.yaml` 显式 `--model` 决定）
/// 3. Codex CLI 非交互执行（`codex exec`）若未显式指定 `--skip-git-repo-check`，自动补齐该参数，
///    避免在未绑定 Git 仓库的工作目录（如悬浮助手临时目录、任务产物目录或普通文件夹）下直接报错退出。
pub(crate) fn normalize_cli_args(tool_executable: &str, args: &[String]) -> Vec<String> {
    let mut out = args.to_vec();
    let exe_stem = executable_stem(tool_executable);
    let is_claude = exe_stem == "claude";
    let is_agy = matches!(exe_stem.as_str(), "agy" | "jetski");
    let is_codex = exe_stem == "codex";
    let has_print = out
        .iter()
        .any(|a| a == "-p" || a == "--print" || a.starts_with("-p=") || a.starts_with("--print="));
    let has_stream_json = out.iter().enumerate().any(|(i, a)| {
        a == "--output-format=stream-json"
            || (a == "--output-format" && out.get(i + 1).map(String::as_str) == Some("stream-json"))
    });
    let has_verbose = out.iter().any(|a| a == "--verbose");
    if is_claude && has_print && has_stream_json && !has_verbose {
        if let Some(pos) = out
            .iter()
            .position(|a| a == "--output-format" || a == "--output-format=stream-json")
        {
            out.insert(pos, "--verbose".to_string());
        } else {
            out.push("--verbose".to_string());
        }
    }
    if is_claude && has_print {
        let has_perm_policy = out.iter().any(|a| {
            a == "--dangerously-skip-permissions"
                || a == "--permission-mode"
                || a.starts_with("--permission-mode=")
                || a == "--allowedTools"
                || a.starts_with("--allowedTools=")
        });
        if !has_perm_policy {
            out.push("--dangerously-skip-permissions".to_string());
        }
    }
    if is_agy {
        if let Some(print_pos) = out.iter().position(|a| is_agy_print_flag(a)) {
            let has_perm_policy = out.iter().enumerate().any(|(i, a)| {
                a == "--dangerously-skip-permissions"
                    || a == "--sandbox"
                    || a.eq_ignore_ascii_case("--mode=plan")
                    || (a == "--mode"
                        && out
                            .get(i + 1)
                            .is_some_and(|v| v.eq_ignore_ascii_case("plan")))
                    || (a.starts_with("--settings=") && a.contains("\"permissions\""))
                    || (a == "--settings"
                        && out
                            .get(i + 1)
                            .is_some_and(|v| v.contains("\"permissions\"")))
            });
            if !has_perm_policy {
                out.insert(print_pos, "--dangerously-skip-permissions".to_string());
            }
        }
    }
    if is_codex && out.first().map(String::as_str) == Some("exec") {
        let has_skip_git_check = out.iter().any(|a| a == "--skip-git-repo-check");
        if !has_skip_git_check {
            out.insert(1, "--skip-git-repo-check".to_string());
        }
    }
    out
}

pub(crate) fn is_claude_cli(tool_executable: &str) -> bool {
    executable_stem(tool_executable) == "claude"
}

/// 为 Claude Code CLI 自动生成并挂载本地 HTTP MCP 配置文件（`--mcp-config`），
/// 确保群聊、悬浮助手等非交互调用也能直接访问 WorkSinan MCP 工具。
pub(crate) fn mount_claude_mcp_config(
    executable: &str,
    mut args: Vec<String>,
    stage_dir: &Path,
    mcp_endpoint: &str,
    enable_workspace_mcp: bool,
) -> (Vec<String>, Option<PathBuf>) {
    if !enable_workspace_mcp || mcp_endpoint.trim().is_empty() || !is_claude_cli(executable) {
        return (args, None);
    }
    let already_configured = args
        .iter()
        .any(|a| a == "--mcp-config" || a.starts_with("--mcp-config="));
    if already_configured {
        return (args, None);
    }
    let mcp_cfg_path = stage_dir.join("mcp_config.json");
    let payload = json!({
        "mcpServers": {
            "worksinan": {
                "type": "http",
                "url": mcp_endpoint.trim()
            }
        }
    });
    if let Ok(content) = serde_json::to_string_pretty(&payload) {
        if fs::write(&mcp_cfg_path, content).is_ok() {
            args.push("--mcp-config".to_string());
            args.push(mcp_cfg_path.to_string_lossy().to_string());
            return (args, Some(mcp_cfg_path));
        }
    }
    (args, None)
}

/// 可自动自愈或跨工具降级的运行期 CLI 故障类型（区别于具体业务任务逻辑失败）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CliRuntimeFailure {
    ModelNotFound { failed_model: Option<String> },
    ProviderOrAuth,
}

fn extract_failed_model_name(text: &str) -> Option<String> {
    // 形式 1: `There's an issue with the selected model (gpt-6.1-terra[1m]).`
    if let Some(pos) = text.to_ascii_lowercase().find("selected model (") {
        let rest = &text[pos + "selected model (".len()..];
        if let Some(end) = rest.find(')') {
            let model = rest[..end].trim();
            if !model.is_empty() && model.len() <= 128 {
                return Some(model.to_string());
            }
        }
    }
    // 形式 2: `[claude-code:unrecognized_model] {"model":"gpt-6.1-terra[1m]",...}`
    if let Some(pos) = text.find("\"model\":\"") {
        let rest = &text[pos + "\"model\":\"".len()..];
        if let Some(end) = rest.find('"') {
            let model = rest[..end].trim();
            if !model.is_empty() && model.len() <= 128 {
                return Some(model.to_string());
            }
        }
    }
    None
}

/// 识别 CLI 输出中的「模型不存在 / 服务商鉴权或限流 / 无头权限受阻」等可自愈故障。
pub(crate) fn classify_cli_runtime_failure(
    stdout_lines: &[String],
    stderr_lines: &[String],
) -> Option<CliRuntimeFailure> {
    let mut combined = String::new();
    for line in stderr_lines.iter().chain(stdout_lines.iter()) {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            combined.push_str(trimmed);
            combined.push('\n');
        }
    }
    if combined.is_empty() {
        return None;
    }
    let lower = combined.to_ascii_lowercase();
    let is_model_err = lower.contains("unrecognized_model")
        || lower.contains("model_not_found")
        || lower.contains("there's an issue with the selected model")
        || lower.contains("invalid model")
        || lower.contains("model does not exist")
        || lower.contains("model unavailable")
        || (lower.contains("api_error_status\":404") && lower.contains("model"));
    if is_model_err {
        return Some(CliRuntimeFailure::ModelNotFound {
            failed_model: extract_failed_model_name(&combined),
        });
    }
    let is_provider_err = lower.contains("401 unauthorized")
        || lower.contains("403 forbidden")
        || lower.contains("authentication_error")
        || lower.contains("invalid api key")
        || lower.contains("invalid x-api-key")
        || lower.contains("credit balance is too low")
        || lower.contains("insufficient_quota")
        || lower.contains("quota exceeded")
        || lower.contains("rate limit")
        || lower.contains("429 too many requests")
        || lower.contains("selected model is at capacity")
        || lower.contains("overloaded_error")
        || lower.contains("no output produced");
    if is_provider_err {
        return Some(CliRuntimeFailure::ProviderOrAuth);
    }
    None
}

/// Claude Code 模型不可用（如 CC Switch / settings.json 中残留 `gpt-6.1-terra[1m]` 或失效模型名）时的
/// 自动自愈候选模型列表：
/// 1. 若原模型带 `[1m]` 等上下文后缀，先去掉后缀重试（兼容不支持 `[1m]` 别名的网关）；
/// 2. 回退到 Claude Code 内置别名 `sonnet`（官方账号走最新 Sonnet，CC Switch 网关走 `ANTHROPIC_DEFAULT_SONNET_MODEL`）。
pub(crate) fn claude_model_retry_candidates(failed_model: Option<&str>) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    let failed_norm = failed_model.map(|m| m.trim().to_ascii_lowercase());
    if let Some(raw) = failed_model.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(bracket) = raw.find('[') {
            let stripped = raw[..bracket].trim();
            if !stripped.is_empty()
                && failed_norm.as_deref() != Some(stripped.to_ascii_lowercase().as_str())
            {
                candidates.push(stripped.to_string());
            }
        }
    }
    if failed_norm.as_deref() != Some("sonnet")
        && !candidates.iter().any(|c| c.eq_ignore_ascii_case("sonnet"))
    {
        candidates.push("sonnet".to_string());
    }
    candidates
}

/// 覆写或追加 CLI 的 `--model` 参数（用于模型自愈重试）。
pub(crate) fn apply_cli_model_override(args: &[String], model: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 2);
    let mut i = 0usize;
    let mut replaced = false;
    while i < args.len() {
        if args[i] == "--model" {
            out.push("--model".to_string());
            out.push(model.to_string());
            replaced = true;
            i += if i + 1 < args.len() { 2 } else { 1 };
        } else if args[i].starts_with("--model=") {
            out.push(format!("--model={model}"));
            replaced = true;
            i += 1;
        } else {
            out.push(args[i].clone());
            i += 1;
        }
    }
    if !replaced {
        out.push("--model".to_string());
        out.push(model.to_string());
    }
    out
}

fn follow_agy_desktop_model(executable: &str, args: &mut Vec<String>, home: Option<&Path>) {
    if executable_stem(executable) != "agy"
        || !args.iter().any(|a| is_agy_print_flag(a))
        || args.iter().any(|a| {
            matches!(a.as_str(), "--model" | "--settings" | "-model")
                || a.starts_with("--model=")
                || a.starts_with("-model=")
                || a.starts_with("--settings=")
        })
    {
        return;
    }
    let Some(home) = home else { return };
    let path = home.join(".gemini/antigravity/antigravity_state.pbtxt");
    let Ok(state) = fs::read_to_string(path) else {
        return;
    };
    // agy 自行解析桌面端枚举（含推理档位），不在本地维护模型映射。
    let Some(model) = state
        .lines()
        .find_map(|line| line.strip_prefix("last_selected_agent_model:"))
        .map(str::trim)
    else {
        return;
    };
    if model.strip_prefix("MODEL_PLACEHOLDER_M").is_some_and(|id| {
        !id.is_empty() && id.len() <= 10 && id.bytes().all(|b| b.is_ascii_digit())
    }) {
        args.splice(0..0, ["--model".to_string(), model.to_string()]);
    }
}

pub(crate) fn build_cli_command(tool: &ToolDef, args: &[String]) -> TokioCommand {
    let mut effective_args = normalize_cli_args(&tool.executable, args);
    follow_agy_desktop_model(
        &tool.executable,
        &mut effective_args,
        dirs::home_dir().as_deref(),
    );
    #[cfg(target_os = "windows")]
    {
        let exe = resolve_executable(&tool.executable);
        let lower = exe.to_ascii_lowercase();
        let is_batch = lower.ends_with(".cmd") || lower.ends_with(".bat");

        if is_batch {
            let mut cmd = TokioCommand::new("cmd");
            cmd.arg("/C").arg(&exe);
            cmd.args(&effective_args);
            cmd.creation_flags(0x0800_0000);
            return cmd;
        }

        let mut cmd = TokioCommand::new(&exe);
        cmd.args(&effective_args);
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
        for arg in &effective_args {
            line.push(' ');
            line.push_str(&quote_arg_unix(arg));
        }
        let mut cmd = TokioCommand::new(shell);
        cmd.env("PATH", enhanced_unix_path());
        cmd.arg("-l").arg("-c").arg(line);
        // 让子进程自成进程组：中止时可按进程组整体回收，
        // 避免只杀掉登录 shell、真正的子进程变成孤儿继续执行。
        cmd.as_std_mut().process_group(0);
        cmd
    }
}

/// 向整棵进程树发送温和终止信号（Unix 按进程组 `SIGTERM`，Windows 用 `taskkill /T /F`）。
///
/// CLI 工具在 Unix 上由登录 shell（`/bin/zsh -l -c ...`）包裹启动，且通过 `process_group(0)`
/// 自成独立进程组；只按 PID 杀 shell 时真正干活的孙进程会变孤儿并继续占住 stdout/stderr 管道。
/// 若目标进程在发信号前已退出，返回 `Ok(())` 避免向前端误报「中止失败」。
pub(crate) fn terminate_process_tree(pid: u32) -> Result<(), String> {
    if pid == 0 {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        let output = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("执行 taskkill 失败: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        // Windows 下进程刚好先退出时 taskkill 会返回 128（找不到进程），视为已中止
        if output.status.code() == Some(128) {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("not found") || stderr.contains("没有找到") {
            return Ok(());
        }
        Err(format!("taskkill 退出码异常: {}", output.status))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let pgid = format!("-{pid}");
        let pid_text = pid.to_string();
        let group_ok = std::process::Command::new("kill")
            .args(["-TERM", &pgid])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        let direct_ok = std::process::Command::new("kill")
            .args(["-TERM", &pid_text])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if group_ok || direct_ok {
            return Ok(());
        }
        // 进程或进程组已不存在时视为已经结束，不再返回错误
        let still_alive = std::process::Command::new("kill")
            .args(["-0", &pid_text])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !still_alive {
            Ok(())
        } else {
            Err(format!("kill 进程组 {pid} 失败"))
        }
    }
}

/// 强制击杀整棵进程树（Unix 发送 `SIGKILL` 到进程组与直接 PID，Windows 调用 `taskkill /T /F`）。
pub(crate) fn force_kill_process_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .status();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let pgid = format!("-{pid}");
        let pid_text = pid.to_string();
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &pgid])
            .status();
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &pid_text])
            .status();
    }
}

/// 确定性地中止并回收异步子进程：先发温和终止信号，最多等待 1.2 秒让子进程优雅退出；
/// 若仍未退出则同步对整棵进程树补发 `SIGKILL` 并回收，避免分离线程延迟发信号带来的 PID 复用隐患。
pub(crate) async fn stop_child_process(child: &mut tokio::process::Child, pid: u32) -> i32 {
    let _ = terminate_process_tree(pid);
    if let Ok(wait_res) =
        tokio::time::timeout(std::time::Duration::from_millis(1200), child.wait()).await
    {
        return wait_res.ok().and_then(|s| s.code()).unwrap_or(-1);
    }
    force_kill_process_tree(pid);
    let _ = child.kill().await;
    tokio::time::timeout(std::time::Duration::from_secs(2), child.wait())
        .await
        .ok()
        .and_then(|r| r.ok())
        .and_then(|s| s.code())
        .unwrap_or(-1)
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
        cmd.env("PATH", enhanced_unix_path());
        cmd.arg("-l").arg("-c").arg(line);
        // 让子进程自成进程组：中止时可按进程组整体回收，
        // 避免只杀掉登录 shell、真正的子进程变成孤儿继续执行。
        cmd.as_std_mut().process_group(0);
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::quote_arg_windows;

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

    /// Claude Code 使用 -p + stream-json 时必须自动补齐 --verbose 与非交互免审批开关，且不得强行注入 --model
    #[test]
    fn injects_verbose_and_permissions_for_claude_print_stream_json() {
        let args: Vec<String> = ["-p", "hello", "--output-format", "stream-json"]
            .into_iter()
            .map(String::from)
            .collect();
        let fixed = super::normalize_cli_args("claude", &args);
        assert_eq!(
            fixed,
            vec![
                "-p",
                "hello",
                "--verbose",
                "--output-format",
                "stream-json",
                "--dangerously-skip-permissions"
            ]
        );
        assert!(
            !fixed
                .iter()
                .any(|a| a == "--model" || a.starts_with("--model=")),
            "未配置 --model 时不应硬编码注入第三方模型"
        );

        let already = super::normalize_cli_args("claude", &fixed);
        assert_eq!(already, fixed, "已有参数时不应重复添加");

        // 若用户显式配置了 --allowedTools，则不强行追加 --dangerously-skip-permissions
        let scoped: Vec<String> = [
            "-p",
            "hello",
            "--model",
            "claude-sonnet-4-6",
            "--verbose",
            "--output-format",
            "stream-json",
            "--allowedTools",
            "Read,Write",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(super::normalize_cli_args("claude", &scoped), scoped);

        // 用户显式指定模型（含 --model=xxx 形式）时原样保留
        let explicit_eq: Vec<String> = ["-p", "hello", "--model=qwen3.8-flash"]
            .into_iter()
            .map(String::from)
            .collect();
        let normalized_eq = super::normalize_cli_args("claude", &explicit_eq);
        assert!(normalized_eq.iter().any(|a| a == "--model=qwen3.8-flash"));

        // 非打印模式（如 mcp serve）不属于后台派发路径，不注入额外参数
        let mcp_mode: Vec<String> = ["mcp", "serve"].into_iter().map(String::from).collect();
        assert_eq!(super::normalize_cli_args("claude", &mcp_mode), mcp_mode);

        // Antigravity CLI (agy) 不支持 --verbose，不应被误注入 Claude 专属参数
        let agy_args: Vec<String> = [
            "--output-format",
            "stream-json",
            "--dangerously-skip-permissions",
            "-p",
            "hello",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(super::normalize_cli_args("agy", &agy_args), agy_args);
        assert_eq!(
            super::normalize_cli_args("/Users/dev/.antigravity/bin/agy", &agy_args),
            agy_args
        );
    }

    /// agy 非交互模式应跟随桌面端最近选择的模型，且不覆盖显式 --model / --settings
    #[test]
    fn agy_follows_desktop_changes_without_overriding_explicit_settings() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".gemini/antigravity");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("antigravity_state.pbtxt");
        let run = |exe: &str, input: &[&str]| {
            let mut args = input.iter().map(|s| s.to_string()).collect();
            super::follow_agy_desktop_model(exe, &mut args, Some(home.path()));
            args
        };
        let print = ["-p", "hello"];
        assert_eq!(run("agy", &print), print);
        for model in ["MODEL_PLACEHOLDER_M404", "MODEL_PLACEHOLDER_M405"] {
            std::fs::write(&path, format!("last_selected_agent_model: {model}\r\n")).unwrap();
            assert_eq!(run("agy.exe", &print), ["--model", model, "-p", "hello"]);
        }
        for input in [
            vec!["--model", "custom", "-p", "hello"],
            vec!["--model=custom", "-p", "hello"],
            vec!["--settings", "{}", "-p", "hello"],
            vec!["models"],
        ] {
            assert_eq!(run("agy", &input), input);
        }
        assert_eq!(run("claude", &print), print);
        std::fs::write(
            &path,
            "last_selected_agent_model: MODEL_PLACEHOLDER_M1 --other",
        )
        .unwrap();
        assert_eq!(run("agy", &print), print);
    }

    /// Antigravity CLI (agy / jetski) 在非交互打印模式缺少权限策略时应自动补齐 --dangerously-skip-permissions
    #[test]
    fn injects_permissions_for_agy_headless_print_mode() {
        let to_vec =
            |items: &[&str]| -> Vec<String> { items.iter().map(|s| (*s).to_string()).collect() };

        assert_eq!(
            super::normalize_cli_args(
                r"C:\Users\dev\AppData\Local\agy\bin\agy.exe",
                &to_vec(&["--print", "hello"])
            ),
            to_vec(&["--dangerously-skip-permissions", "--print", "hello"])
        );

        assert_eq!(
            super::normalize_cli_args(
                "agy",
                &to_vec(&[
                    "--model",
                    "gemini-pro-orchestrator",
                    "--output-format",
                    "stream-json",
                    "-p",
                    "hello",
                ])
            ),
            to_vec(&[
                "--model",
                "gemini-pro-orchestrator",
                "--output-format",
                "stream-json",
                "--dangerously-skip-permissions",
                "-p",
                "hello",
            ])
        );

        assert_eq!(
            super::normalize_cli_args("agy", &to_vec(&["--prompt", "hello"])),
            to_vec(&["--dangerously-skip-permissions", "--prompt", "hello"])
        );

        // 显式指定了 --sandbox / --mode plan / --settings permissions 时不覆盖
        let sandboxed = to_vec(&["--sandbox", "--print", "hello"]);
        assert_eq!(super::normalize_cli_args("agy", &sandboxed), sandboxed);

        let plan_mode = to_vec(&["--mode", "plan", "-p", "hello"]);
        assert_eq!(super::normalize_cli_args("agy", &plan_mode), plan_mode);

        let plan_eq = to_vec(&["--mode=plan", "-p", "hello"]);
        assert_eq!(super::normalize_cli_args("agy", &plan_eq), plan_eq);

        let with_settings = to_vec(&[
            "--settings",
            r#"{"permissions":{"allow":["mcp(*)"]}}"#,
            "-p",
            "hello",
        ]);
        assert_eq!(
            super::normalize_cli_args("agy", &with_settings),
            with_settings
        );

        // Antigravity IDE 桌面端（antigravity）不应被注入 CLI 标志
        let ide_args = to_vec(&["-p", "work_dir"]);
        assert_eq!(
            super::normalize_cli_args("antigravity", &ide_args),
            ide_args
        );
    }

    /// Codex CLI 的 `codex exec` 必须自动补齐 `--skip-git-repo-check`，避免在非 Git 目录（如悬浮助手暂存目录）下失败
    #[test]
    fn injects_skip_git_repo_check_for_codex_exec() {
        let to_vec =
            |items: &[&str]| -> Vec<String> { items.iter().map(|s| (*s).to_string()).collect() };

        let base = to_vec(&["exec", "-s", "danger-full-access", "--json", "hello"]);
        let expected = to_vec(&[
            "exec",
            "--skip-git-repo-check",
            "-s",
            "danger-full-access",
            "--json",
            "hello",
        ]);
        assert_eq!(super::normalize_cli_args("codex", &base), expected);
        assert_eq!(
            super::normalize_cli_args("/opt/homebrew/bin/codex", &base),
            expected
        );
        assert_eq!(
            super::normalize_cli_args(r"C:\Users\dev\AppData\Roaming\npm\codex.cmd", &base),
            expected
        );

        // 幂等：已显式包含 --skip-git-repo-check 时不重复注入
        assert_eq!(super::normalize_cli_args("codex", &expected), expected);

        // 非 exec 子命令（如 codex app 唤起桌面端）不应被注入
        let desktop_args = to_vec(&["app", "/Users/dev/project"]);
        assert_eq!(
            super::normalize_cli_args("codex", &desktop_args),
            desktop_args
        );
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

    #[test]
    fn classifies_cli_runtime_failures_for_model_and_provider_errors() {
        let claude_terra_stdout = vec![
            r#"{"type":"result","is_error":true,"api_error_status":404,"result":"There's an issue with the selected model (gpt-6.1-terra[1m]). It may not exist or you may not have access to it. Run --model to pick a different model."}"#
                .to_string(),
        ];
        let claude_terra_stderr = vec![
            r#"[claude-code:unrecognized_model] {"model":"gpt-6.1-terra[1m]","query_source":"sdk"}"#
                .to_string(),
        ];
        assert_eq!(
            super::classify_cli_runtime_failure(&claude_terra_stdout, &claude_terra_stderr),
            Some(super::CliRuntimeFailure::ModelNotFound {
                failed_model: Some("gpt-6.1-terra[1m]".to_string())
            })
        );

        let claude_ds_stderr = vec![
            r#"[claude-code:unrecognized_model] {"model":"deepseek-v4.1-flash","query_source":"sdk"}"#
                .to_string(),
        ];
        assert_eq!(
            super::classify_cli_runtime_failure(&[], &claude_ds_stderr),
            Some(super::CliRuntimeFailure::ModelNotFound {
                failed_model: Some("deepseek-v4.1-flash".to_string())
            })
        );

        let auth_stdout = vec![
            r#"{"type":"turn.failed","error":{"message":"unexpected status 401 Unauthorized"}}"#
                .to_string(),
        ];
        assert_eq!(
            super::classify_cli_runtime_failure(&auth_stdout, &[]),
            Some(super::CliRuntimeFailure::ProviderOrAuth)
        );

        let capacity_stdout = vec![
            r#"{"type":"error","message":"Reconnecting... 1/2 (Selected model is at capacity.)"}"#
                .to_string(),
        ];
        assert_eq!(
            super::classify_cli_runtime_failure(&capacity_stdout, &[]),
            Some(super::CliRuntimeFailure::ProviderOrAuth)
        );

        let normal_err = vec!["cargo test failed: 1 test failed".to_string()];
        assert_eq!(super::classify_cli_runtime_failure(&normal_err, &[]), None);
    }

    #[test]
    fn builds_claude_model_retry_candidates_and_overrides_model_arg() {
        assert_eq!(
            super::claude_model_retry_candidates(Some("gpt-6.1-terra[1m]")),
            vec!["gpt-6.1-terra".to_string(), "sonnet".to_string()]
        );
        assert_eq!(
            super::claude_model_retry_candidates(Some("deepseek-v4.1-flash")),
            vec!["sonnet".to_string()]
        );
        assert!(super::claude_model_retry_candidates(Some("sonnet")).is_empty());
        assert_eq!(
            super::claude_model_retry_candidates(None),
            vec!["sonnet".to_string()]
        );

        let base = vec!["-p".to_string(), "hello".to_string()];
        assert_eq!(
            super::apply_cli_model_override(&base, "sonnet"),
            vec![
                "-p".to_string(),
                "hello".to_string(),
                "--model".to_string(),
                "sonnet".to_string()
            ]
        );
        let with_model = vec![
            "-p".to_string(),
            "hello".to_string(),
            "--model".to_string(),
            "gpt-6.1-terra[1m]".to_string(),
        ];
        assert_eq!(
            super::apply_cli_model_override(&with_model, "sonnet"),
            vec![
                "-p".to_string(),
                "hello".to_string(),
                "--model".to_string(),
                "sonnet".to_string()
            ]
        );
        let with_eq = vec!["-p".to_string(), "--model=bad".to_string()];
        assert_eq!(
            super::apply_cli_model_override(&with_eq, "sonnet"),
            vec!["-p".to_string(), "--model=sonnet".to_string()]
        );
    }

    #[test]
    fn mount_claude_mcp_config_only_mounts_for_claude_when_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let (args, mounted) = super::mount_claude_mcp_config(
            "/usr/local/bin/claude",
            vec!["-p".to_string(), "hi".to_string()],
            dir.path(),
            "http://127.0.0.1:18765/mcp",
            true,
        );
        let cfg_path = mounted.expect("Claude Code 应自动挂载 mcp_config.json");
        assert!(cfg_path.exists());
        assert!(args.iter().any(|a| a == "--mcp-config"));

        let (already_args, already_mounted) = super::mount_claude_mcp_config(
            "claude",
            args.clone(),
            dir.path(),
            "http://127.0.0.1:18765/mcp",
            true,
        );
        assert!(already_mounted.is_none());
        assert_eq!(already_args, args);

        let (codex_args, codex_mounted) = super::mount_claude_mcp_config(
            "codex",
            vec!["exec".to_string()],
            dir.path(),
            "http://127.0.0.1:18765/mcp",
            true,
        );
        assert!(codex_mounted.is_none());
        assert_eq!(codex_args, vec!["exec".to_string()]);
    }
}
