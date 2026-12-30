pub mod conditional;
use super::resolve_task_output;
use crate::{db, runner, AppState};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use tauri::State;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryFiles {
    id: String,
    items: Vec<runner::ArtifactInfo>,
    truncated: bool,
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    id: String,
    paths: Vec<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSummary {
    copied: usize,
    skipped: usize,
    issues: Vec<String>,
}

struct Batch {
    workspace: PathBuf,
    tasks: Vec<(String, Result<db::Task, String>)>,
    private_names: HashSet<String>,
}

fn snapshot(state: &AppState, ids: Vec<String>) -> Result<Batch, String> {
    prepare(state, ids, false)
}
fn prepare(state: &AppState, ids: Vec<String>, conditional: bool) -> Result<Batch, String> {
    if ids.is_empty() || ids.len() > 80 {
        return Err("一次请选择 1–80 个任务".into());
    }
    let config = state.config.read().map_err(|_| "配置不可用")?;
    let workspace = config.workspace_root.clone();
    let mut private_names: HashSet<_> = config
        .tools
        .tools
        .values()
        .map(|t| runner::context_file_name(t).to_ascii_lowercase())
        .collect();
    for name in [
        "agents.md",
        "claude.md",
        "gemini.md",
        "chat_context.md",
        "run.log",
    ] {
        private_names.insert(name.to_owned());
    }
    drop(config);
    let conn = state.db.lock().map_err(|_| "数据库不可用")?;
    let mut tasks = Vec::new();
    let mut unique = HashSet::new();
    for id in ids {
        if !unique.insert(id.clone()) {
            return Err("请勿重复选择任务".into());
        }
        let task = db::get_task(&conn, &id)?
            .filter(|t| {
                t.blocked.is_none()
                    && if conditional {
                        t.status == "done"
                            || (t.status == "waiting_review" && t.clarification_question.is_none())
                    } else {
                        t.status == "done" && !crate::knowledge::conditional(&conn, &id)
                    }
            })
            .map(resolve_task_output)
            .ok_or_else(|| "任务不存在或尚未完成".to_string());
        tasks.push((id, task));
    }
    Ok(Batch {
        workspace,
        tasks,
        private_names,
    })
}

fn normal(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(_)))
        && parts.next().is_none()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.ends_with(['.', ' '])
}

fn check_entry(path: &Path, dir: bool) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("禁止链接和重解析点"));
        }
    }
    if info.is_symlink() || (dir && !info.is_dir()) || (!dir && !info.is_file()) {
        return Err(io::Error::other("不可用的文件类型或链接"));
    }
    Ok(())
}

fn list(batch: &Batch, task: &db::Task) -> Result<runner::ArtifactListing, String> {
    if !normal(&task.id) {
        return Err("无效的任务标识".into());
    }
    let expected = runner::output_dir_for(&batch.workspace, &task.id);
    let actual = runner::artifact_dir(&batch.workspace, task);
    check_entry(&batch.workspace.join("outputs"), true).map_err(|e| e.to_string())?;
    check_entry(&expected, true).map_err(|e| format!("交付目录不可用: {e}"))?;
    check_entry(&actual, true).map_err(|e| e.to_string())?;
    if actual.canonicalize().map_err(|e| e.to_string())?
        != expected.canonicalize().map_err(|e| e.to_string())?
    {
        return Err("产物不在当前任务的工作区目录中".into());
    }
    let mut files = runner::list_artifacts(&batch.workspace, task)?;
    files.items.retain(|f| {
        !batch.private_names.contains(&f.name.to_ascii_lowercase())
            && f.rel_path.split('/').all(normal)
    });
    Ok(files)
}

#[tauri::command]
pub async fn delivery_files(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> Result<Vec<DeliveryFiles>, String> {
    let batch = snapshot(&state, ids)?;
    tokio::task::spawn_blocking(move || {
        batch
            .tasks
            .iter()
            .map(|(id, task)| {
                let result = task
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|t| list(&batch, t));
                match result {
                    Ok(files) => DeliveryFiles {
                        id: id.clone(),
                        items: files.items,
                        truncated: files.truncated,
                        error: None,
                    },
                    Err(e) => DeliveryFiles {
                        id: id.clone(),
                        items: Vec::new(),
                        truncated: false,
                        error: Some(e),
                    },
                }
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

fn copy_new(source: &Path, dest: &Path, id: &str, rel: &str) -> io::Result<()> {
    if !normal(id) || !rel.split('/').all(normal) {
        return Err(io::Error::other("非法文件路径"));
    }
    let mut from = source.to_owned();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        from.push(part);
        check_entry(&from, parts.peek().is_some())?;
    }
    if !from.canonicalize()?.starts_with(source.canonicalize()?) {
        return Err(io::Error::other("源文件越界"));
    }
    let mut to = dest.to_owned();
    let mut parts = std::iter::once(id).chain(rel.split('/')).peekable();
    while let Some(part) = parts.next() {
        to.push(part);
        if parts.peek().is_none() {
            break;
        }
        match fs::create_dir(&to) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        check_entry(&to, true)?;
        if !to.canonicalize()?.starts_with(dest) {
            return Err(io::Error::other("目标目录越界"));
        }
    }
    let mut input = fs::File::open(&from)?;
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&to)?;
    if let Err(e) = io::copy(&mut input, &mut output).and_then(|_| output.flush()) {
        drop(output);
        let _ = fs::remove_file(to);
        return Err(e);
    }
    Ok(())
}

#[tauri::command]
pub async fn export_deliveries(
    state: State<'_, AppState>,
    destination: String,
    selection: Vec<Selection>,
) -> Result<ExportSummary, String> {
    if selection
        .iter()
        .any(|pick| pick.paths.len() > 500 || pick.paths.is_empty())
    {
        return Err("每项任务请选择 1–500 个文件".into());
    }
    let batch = snapshot(&state, selection.iter().map(|s| s.id.clone()).collect())?;
    tokio::task::spawn_blocking(move || {
        let target = Path::new(&destination);
        if !target.is_absolute() {
            return Err("请选择绝对路径".to_owned());
        }
        check_entry(target, true).map_err(|e| e.to_string())?;
        let dest = target.canonicalize().map_err(|e| e.to_string())?;
        if dest.starts_with(batch.workspace.canonicalize().map_err(|e| e.to_string())?) {
            return Err("请选择工作区外的导出目录".into());
        }
        let mut report = ExportSummary::default();
        for ((id, task), pick) in batch.tasks.iter().zip(selection) {
            let listing = task
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|t| list(&batch, t));
            let allowed: HashSet<_> = match listing {
                Ok(files) => files.items.into_iter().map(|f| f.rel_path).collect(),
                Err(e) => {
                    report.skipped += pick.paths.len();
                    report.issues.push(format!("{id} · {e}"));
                    continue;
                }
            };
            let source = runner::output_dir_for(&batch.workspace, id);
            for path in pick.paths {
                let result = if allowed.contains(&path) {
                    copy_new(&source, &dest, id, &path).map_err(|e| {
                        if e.kind() == ErrorKind::AlreadyExists {
                            "目标已存在".into()
                        } else {
                            e.to_string()
                        }
                    })
                } else {
                    Err("文件已移除或不在有效产物列表中".to_owned())
                };
                match result {
                    Ok(()) => report.copied += 1,
                    Err(e) => {
                        report.skipped += 1;
                        if report.issues.len() < 100 {
                            report.issues.push(format!("{id}/{path} · {e}"))
                        }
                    }
                }
            }
        }
        Ok(report)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copies_preserve_structure_and_never_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("target");
        fs::create_dir_all(source.join("stage")).unwrap();
        fs::create_dir(&target).unwrap();
        let dest = target.canonicalize().unwrap();
        fs::write(source.join("stage/report.md"), "old").unwrap();
        copy_new(&source, &dest, "task", "stage/report.md").unwrap();
        fs::write(source.join("stage/report.md"), "new").unwrap();
        assert!(copy_new(&source, &dest, "task", "stage/report.md").is_err());
        assert_eq!(
            fs::read_to_string(dest.join("task/stage/report.md")).unwrap(),
            "old"
        );
        for rel in [
            "../report.md",
            "/stage/report.md",
            "C:/file",
            "dir\\outside",
            "dir/.hidden",
            "dir//other",
        ] {
            assert!(copy_new(&source, &dest, "task", rel).is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(source.join("stage"), source.join("linked")).unwrap();
            assert!(copy_new(&source, &dest, "task", "linked/report.md").is_err());
            std::os::unix::fs::symlink(&source, dest.join("link")).unwrap();
            assert!(copy_new(&source, &dest, "link", "stage/report.md").is_err());
        }
    }
}
