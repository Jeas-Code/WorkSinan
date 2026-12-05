#[cfg(target_os = "macos")]
use std::fs;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::path::Path;
#[cfg(not(target_os = "windows"))]
use std::path::PathBuf;
#[cfg(target_os = "windows")]
use std::process::Stdio;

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

/// 运行期兼容修正：
/// 1. Claude Code CLI 使用 `-p`/`--print` 搭配 `--output-format stream-json` 时强制要求 `--verbose`；
/// 2. 非交互模式（`-p`）若未显式声明权限策略，自动补齐 `--dangerously-skip-permissions`，
///    避免后台无终端审批时所有写文件与命令调用被静默拒绝。
pub(crate) fn normalize_cli_args(tool_executable: &str, args: &[String]) -> Vec<String> {
    let mut out = args.to_vec();
    let exe_stem = Path::new(tool_executable)
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_claude = exe_stem == "claude";
    let has_print = out.iter().any(|a| a == "-p" || a == "--print");
    let has_stream_json = out.iter().enumerate().any(|(i, a)| {
        a == "--output-format=stream-json"
            || (a == "--output-format" && out.get(i + 1).map(String::as_str) == Some("stream-json"))
    });
    let has_verbose = out.iter().any(|a| a == "--verbose");
    if has_print && has_stream_json && !has_verbose {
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
    out
}

pub(crate) fn build_cli_command(tool: &ToolDef, args: &[String]) -> TokioCommand {
    let effective_args = normalize_cli_args(&tool.executable, args);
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
        cmd
    }
}

pub(crate) fn kill_pid(pid: u32) -> Result<(), String> {
    if pid == 0 {
        return Err("未获取到子进程 PID".to_string());
    }
    #[cfg(target_os = "windows")]
    {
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

    /// Claude Code 使用 -p + stream-json 时必须自动补齐 --verbose 与非交互免审批开关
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

        let already = super::normalize_cli_args("claude", &fixed);
        assert_eq!(already, fixed, "已有参数时不应重复添加");

        // 若用户显式配置了 --allowedTools，则不强行追加 --dangerously-skip-permissions
        let scoped: Vec<String> = [
            "-p",
            "hello",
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
}
