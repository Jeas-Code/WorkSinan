use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::Connection;

use crate::config::ToolDef;
use crate::db::{self, Task};

use super::context::{append_log, clipboard_payload, output_dir_for, substitute, TemplateVars};
use super::process::resolve_executable;
#[cfg(target_os = "macos")]
use super::process::{app_bundle_from_path, find_macos_app};
use super::{EventSink, RunKind, RunningProc};

pub(crate) struct DesktopLaunchCtx<'a> {
    pub(crate) task: &'a Task,
    pub(crate) tool: &'a ToolDef,
    pub(crate) tool_key: &'a str,
    pub(crate) vars: &'a TemplateVars,
    pub(crate) workspace_root: &'a Path,
    pub(crate) out_dir: &'a Path,
    pub(crate) log_path: &'a Path,
    pub(crate) db_handle: &'a Arc<Mutex<Connection>>,
    pub(crate) running: &'a Arc<Mutex<HashMap<String, RunningProc>>>,
    pub(crate) sink: &'a Arc<dyn EventSink>,
}

pub(crate) fn build_desktop_command(tool: &ToolDef, args: &[String]) -> std::process::Command {
    // macOS 的桌面应用通常通过 .app 包启动：兼容应用名、.app 路径以及 .app/Contents/MacOS/... 内部二进制路径。
    // 像 `codex app <work_dir>` 这类通过 CLI 子命令唤起桌面端的工具，必须直接走 CLI 可执行文件，
    // 不能当作 `.app` 包交给 `open -a`（否则会把 `app` 当参数误传）。
    // 当参数全为已存在的本地路径/目录时，直接作为 `open -a <app> <paths...>` 传入，
    // 这样即使应用已在运行也能把目标目录打开到窗口中（而 `--args` 在应用已运行时会被忽略）。
    #[cfg(target_os = "macos")]
    {
        let is_codex_app_cli = Path::new(tool.executable.trim())
            .file_stem()
            .map(|s| s.to_string_lossy().eq_ignore_ascii_case("codex"))
            .unwrap_or(false)
            && args.first().map(String::as_str) == Some("app");
        if !is_codex_app_cli {
            let bundle = find_macos_app(&tool.executable)
                .or_else(|| app_bundle_from_path(Path::new(tool.executable.trim())))
                .or_else(|| find_macos_app(&tool.name));
            if let Some(app) = bundle {
                let mut cmd = std::process::Command::new("/usr/bin/open");
                cmd.arg("-a").arg(&app);
                if !args.is_empty() {
                    let all_paths = args
                        .iter()
                        .all(|a| !a.starts_with('-') && Path::new(a).exists());
                    if all_paths {
                        cmd.args(args);
                    } else {
                        cmd.arg("--args").args(args);
                    }
                }
                return cmd;
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        let exe = resolve_executable(&tool.executable);
        let lower = exe.to_ascii_lowercase();
        if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            let mut cmd = std::process::Command::new("cmd");
            cmd.arg("/C").arg(&exe).args(args);
            return cmd;
        }
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(args);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut cmd = std::process::Command::new(resolve_executable(&tool.executable));
        cmd.args(args);
        cmd
    }
}

pub(crate) fn launch_desktop(ctx: DesktopLaunchCtx<'_>) -> Result<(), String> {
    let DesktopLaunchCtx {
        task,
        tool,
        tool_key,
        vars,
        workspace_root,
        out_dir,
        log_path,
        db_handle,
        running,
        sink,
    } = ctx;
    let args: Vec<String> = tool
        .args_template
        .iter()
        .map(|a| substitute(a, vars))
        .collect();
    let mut command = build_desktop_command(tool, &args);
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
        // 桌面工具无法采集用量，标记为“不适用”，不再计入“未取到用量”告警
        let _ = db::add_run_quota_log(
            &conn,
            desktop_run_id,
            tool_key,
            Some(&task.id),
            0,
            0,
            0.0,
            1,
            "not_applicable",
        );
    }

    // 桌面工具同样要占住 running 位：否则并发上限统计不到它，
    // 中止/删除守卫也会把正在被外部 AI 处理的任务当成空闲任务。
    // 登记为 pid=0 的“外部进程”，不参与 kill，仅用于占位与状态判断。
    let slot_token = Arc::new(());
    if let Ok(mut map) = running.lock() {
        map.insert(
            task.id.clone(),
            RunningProc::new(0, tool_key.to_string(), RunKind::Desktop)
                .with_work_dir(task.work_dir.clone())
                .with_token(slot_token.clone()),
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
    // 桌面客户端（Electron / Chromium / WebView2）在剪贴板同时包含 CF_HDROP（文件本体）与
    // CF_UNICODETEXT（纯文本）时，onPaste 会优先消费文件对象并 preventDefault()，导致标题、
    // 描述与完整 Prompt 全部丢失（图片、PDF、Word 等所有格式附件均会触发）。
    // 因此派发时剪贴板只写入完整纯文本（Prompt + 附件绝对路径清单），确保首次 Ctrl+V 完整带入；
    // 如目标客户端无法按路径读取图片/文件，可再点任务卡片「复制附件」单独粘贴文件本体。
    let attachment_paths: Vec<PathBuf> = task
        .attachments
        .iter()
        .map(|item| crate::attachments::absolute_path(workspace_root, item))
        .filter(|path| path.exists())
        .collect();
    let effective_prompt = if tool.mcp_enabled && tool.mcp_short_prompt {
        if let Some(run_id) = desktop_run_id {
            format!(
                "请使用 WorkSinan MCP 处理任务「{}」（task_id: `{}`，claimToken: `{run_id}`）。\n\
完整上下文与要求位于：`{}`\n\
请将最终交付产物与 RESULT.md 写入：`{}`，过程中调用 report_progress 回传进度，完成后调用 complete_task。",
                task.title, task.id, vars.context_file, vars.output_dir
            )
        } else {
            vars.prompt.clone()
        }
    } else {
        vars.prompt.clone()
    };
    let clipboard_text = clipboard_payload(&effective_prompt, &attachment_paths);
    sink.clipboard(&clipboard_text);
    let attachment_note = if attachment_paths.is_empty() {
        String::new()
    } else {
        format!(
            "（含 {} 个附件路径；如需直接粘贴图片/文件本体，请点任务卡片「复制附件」）",
            attachment_paths.len()
        )
    };
    let paste_hint = if tool.auto_paste {
        if tool.auto_submit {
            "，将自动激活窗口并粘贴发送"
        } else {
            "，将自动激活窗口并粘贴到输入框"
        }
    } else {
        "（可在应用内直接 Ctrl+V / Cmd+V）"
    };
    append_log(
        log_path,
        &format!(
            "[WorkSinan] 已唤起 {}，核心 Prompt 已复制到剪贴板{}{}，后台监听产物目录",
            tool.name, attachment_note, paste_hint
        ),
    );
    sink.log(
        &task.id,
        &format!(
            "[WorkSinan] 已唤起 {}，核心 Prompt 已复制到剪贴板{}{}，等待应用生成产物",
            tool.name, attachment_note, paste_hint
        ),
    );
    sink.status(&task.id, "running", DESKTOP_PROGRESS_QUEUED);
    sink.notify(
        "已唤起桌面 AI 工具",
        &format!(
            "{} 已启动{}，产物目录 {}",
            tool.name, paste_hint, vars.output_dir
        ),
    );

    if tool.auto_paste {
        let delay_ms = tool
            .auto_paste_delay_ms
            .unwrap_or(crate::config::DEFAULT_AUTO_PASTE_DELAY_MS)
            .clamp(300, 15_000);
        spawn_auto_paste(
            tool.clone(),
            pid,
            delay_ms,
            tool.auto_submit,
            task.id.clone(),
            log_path.to_path_buf(),
            sink.clone(),
        );
    }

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

/// 后台线程等待桌面应用就绪后自动激活窗口并模拟粘贴（可选补回车发送）
fn spawn_auto_paste(
    tool: ToolDef,
    pid: u32,
    delay_ms: u64,
    auto_submit: bool,
    task_id: String,
    log_path: PathBuf,
    sink: Arc<dyn EventSink>,
) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(delay_ms));
        match perform_auto_paste(&tool, pid, auto_submit) {
            Ok(()) => {
                let msg = if auto_submit {
                    format!("[WorkSinan] 已自动粘贴并发送至 {}", tool.name)
                } else {
                    format!(
                        "[WorkSinan] 已自动粘贴到 {}（请检查后按回车发送）",
                        tool.name
                    )
                };
                append_log(&log_path, &msg);
                sink.log(&task_id, &msg);
            }
            Err(err) => {
                let msg = format!(
                    "[WorkSinan] 自动粘贴未生效（Prompt 仍在剪贴板，可手动 Cmd/Ctrl+V）：{err}"
                );
                append_log(&log_path, &msg);
                sink.log(&task_id, &msg);
            }
        }
    });
}

#[cfg(target_os = "macos")]
pub(crate) fn perform_auto_paste(
    tool: &ToolDef,
    _pid: u32,
    auto_submit: bool,
) -> Result<(), String> {
    let app_name = find_macos_app(&tool.executable)
        .or_else(|| app_bundle_from_path(Path::new(tool.executable.trim())))
        .or_else(|| find_macos_app(&tool.name))
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_else(|| tool.name.clone());
    let escaped_app = app_name.replace('\\', "\\\\").replace('"', "\\\"");
    let submit_line = if auto_submit {
        "delay 0.2\nkey code 36"
    } else {
        ""
    };
    let script = format!(
        "tell application \"{escaped_app}\" to activate\n\
         delay 0.3\n\
         tell application \"System Events\"\n\
           keystroke \"v\" using command down\n\
           {submit_line}\n\
         end tell"
    );
    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .map_err(|e| format!("执行 osascript 失败: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.contains("1002") || stderr.contains("assistive") || stderr.contains("辅助功能")
        {
            Err("未授予 macOS 辅助功能权限，请在「系统设置 → 隐私与安全性 → 辅助功能」中允许 WorkSinan".to_string())
        } else if stderr.is_empty() {
            Err(format!("osascript 返回状态 {}", output.status))
        } else {
            Err(stderr)
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn perform_auto_paste(
    _tool: &ToolDef,
    pid: u32,
    auto_submit: bool,
) -> Result<(), String> {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeybdInput {
        w_vk: u16,
        w_scan: u16,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }
    #[repr(C)]
    union InputUnion {
        ki: KeybdInput,
        _pad: [u8; 32],
    }
    #[repr(C)]
    struct Input {
        r#type: u32,
        u: InputUnion,
    }

    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const VK_CONTROL: u16 = 0x11;
    const VK_V: u16 = 0x56;
    const VK_RETURN: u16 = 0x0D;

    extern "system" {
        fn SendInput(c_inputs: u32, p_inputs: *const Input, cb_size: i32) -> u32;
        fn EnumWindows(
            lp_enum_func: unsafe extern "system" fn(isize, isize) -> i32,
            l_param: isize,
        ) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
    }

    struct FindCtx {
        target_pid: u32,
        found_hwnd: isize,
    }
    unsafe extern "system" fn enum_proc(hwnd: isize, lparam: isize) -> i32 {
        let ctx = &mut *(lparam as *mut FindCtx);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid == ctx.target_pid {
            ctx.found_hwnd = hwnd;
            return 0;
        }
        1
    }

    let make_key = |vk: u16, up: bool| Input {
        r#type: INPUT_KEYBOARD,
        u: InputUnion {
            ki: KeybdInput {
                w_vk: vk,
                w_scan: 0,
                dw_flags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dw_extra_info: 0,
            },
        },
    };

    unsafe {
        if pid > 0 {
            let mut ctx = FindCtx {
                target_pid: pid,
                found_hwnd: 0,
            };
            EnumWindows(enum_proc, (&mut ctx as *mut FindCtx) as isize);
            if ctx.found_hwnd != 0 {
                SetForegroundWindow(ctx.found_hwnd);
                std::thread::sleep(Duration::from_millis(180));
            }
        }
        let paste_inputs = [
            make_key(VK_CONTROL, false),
            make_key(VK_V, false),
            make_key(VK_V, true),
            make_key(VK_CONTROL, true),
        ];
        let sent = SendInput(
            paste_inputs.len() as u32,
            paste_inputs.as_ptr(),
            std::mem::size_of::<Input>() as i32,
        );
        if sent == 0 {
            return Err("Windows SendInput 注入按键失败（可能受 UIPI 权限限制）".to_string());
        }
        if auto_submit {
            std::thread::sleep(Duration::from_millis(220));
            let enter_inputs = [make_key(VK_RETURN, false), make_key(VK_RETURN, true)];
            let _ = SendInput(
                enter_inputs.len() as u32,
                enter_inputs.as_ptr(),
                std::mem::size_of::<Input>() as i32,
            );
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn perform_auto_paste(
    _tool: &ToolDef,
    _pid: u32,
    _auto_submit: bool,
) -> Result<(), String> {
    Err("当前操作系统暂不支持自动模拟粘贴".to_string())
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
pub(crate) fn is_new_artifact(path: &Path, started_at: std::time::SystemTime) -> bool {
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
        let work_dir = db_handle
            .lock()
            .ok()
            .and_then(|conn| db::get_task(&conn, &run.task_id).ok().flatten())
            .and_then(|task| task.work_dir);
        let inserted = match running.lock() {
            Ok(mut map) => {
                if map.contains_key(&run.task_id) {
                    false
                } else {
                    map.insert(
                        run.task_id.clone(),
                        RunningProc::new(0, run.tool_key.clone(), kind)
                            .with_work_dir(work_dir)
                            .with_token(token.clone()),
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
pub(crate) fn release_desktop_slot(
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

#[cfg(test)]
mod tests {
    use super::is_new_artifact;
    use std::fs;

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

        assert!(!is_new_artifact(root, watch_begin), "监听目录本身不是产物");
        assert!(
            !is_new_artifact(&root.join("sub"), watch_begin),
            "子目录不是产物"
        );
        assert!(
            !is_new_artifact(&root.join("old.md"), watch_begin),
            "启动前的历史文件不是产物"
        );
        assert!(
            !is_new_artifact(&root.join("AGENTS.md"), watch_begin),
            "上下文文件不是产物"
        );
        assert!(
            !is_new_artifact(&root.join("run.log"), watch_begin),
            "运行日志不是产物"
        );
        assert!(
            !is_new_artifact(&root.join(".DS_Store"), watch_begin),
            "隐藏文件不是产物"
        );
        assert!(
            is_new_artifact(&root.join("new.md"), watch_begin),
            "监听开始后写入的文件应算产物"
        );
    }
}
