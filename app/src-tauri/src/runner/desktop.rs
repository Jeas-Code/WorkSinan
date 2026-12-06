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
#[cfg(target_os = "macos")]
use super::process::find_macos_app;
use super::process::resolve_executable;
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

fn build_desktop_command(tool: &ToolDef, args: &[String]) -> std::process::Command {
    // macOS 的桌面应用通常只能通过 .app 包启动：按名字直接 spawn 会因找不到
    // 可执行文件而报 os error 2，所以先匹配 .app，再用 open -a 唤起。
    // 其余平台仍按可执行文件/命令名启动，并把名字解析成真实路径。
    #[cfg(target_os = "macos")]
    if let Some(app) = find_macos_app(&tool.executable) {
        let mut cmd = std::process::Command::new("/usr/bin/open");
        cmd.arg("-a").arg(&app);
        if !args.is_empty() {
            cmd.arg("--args").args(args);
        }
        return cmd;
    }
    let mut cmd = std::process::Command::new(resolve_executable(&tool.executable));
    cmd.args(args);
    cmd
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
                work_dir: task.work_dir.clone(),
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
    // 桌面客户端里 Prompt 落在输入框后，附件还需要用户自己找文件；这里把 Prompt
    // 与附件路径合并成一次剪贴板写入。分开写会让后写的附件路径覆盖 Prompt，
    // macOS 上曾因此只剩一行图片路径，AI 客户端完全拿不到任务上下文。
    let attachment_paths: Vec<PathBuf> = task
        .attachments
        .iter()
        .map(|item| crate::attachments::absolute_path(workspace_root, item))
        .filter(|path| path.exists())
        .collect();
    let clipboard_text = clipboard_payload(&vars.prompt, &attachment_paths);
    let mut attachment_note = String::new();
    match sink.clipboard_task(&clipboard_text, &attachment_paths) {
        Ok(()) => {
            if !attachment_paths.is_empty() {
                attachment_note = format!(
                    "，Prompt 与 {} 个附件路径已复制到剪贴板（可直接 Ctrl+V 粘进对话框）",
                    attachment_paths.len()
                );
            }
        }
        Err(_) => {
            sink.clipboard(&clipboard_text);
            attachment_note = "，核心 Prompt 与附件路径已复制到剪贴板".to_string();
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
                        RunningProc {
                            pid: 0,
                            tool_key: run.tool_key.clone(),
                            aborted: false,
                            kind,
                            work_dir,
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
