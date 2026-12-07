//! Windows / macOS 双机同步与工作区快照：
//! 1. Git 工作区同步：自动维护 `.gitignore`（排除 SQLite 锁文件、临时日志与运行产物），
//!    支持一键 `git add / commit / pull --rebase / push`，并在拉取后自动重扫 Markdown 索引；
//! 2. 一键 ZIP 快照导出与导入：基于 `flate2` 纯 Rust 打包 `data/`（知识库、会议、资源、附件、记忆）与 `config/`，
//!    无需外部压缩工具即可跨 Windows / macOS 迁移工作区。

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::write::DeflateEncoder;
use flate2::Compression;
use serde::Serialize;

use crate::import::zip::{read_zip_entries, read_zip_entry};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSyncStatus {
    pub git_available: bool,
    pub is_repo: bool,
    pub branch: String,
    pub remote_url: String,
    pub dirty_count: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSyncResult {
    pub branch: String,
    pub committed: bool,
    pub pulled: bool,
    pub pushed: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotExportResult {
    pub path: String,
    pub file_count: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotImportResult {
    pub restored_files: usize,
}

fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd.output().map_err(|e| format!("无法执行 git: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let detail = if stderr.is_empty() { stdout } else { stderr };
        Err(detail)
    }
}

fn ensure_workspace_gitignore(root: &Path) -> Result<(), String> {
    let path = root.join(".gitignore");
    let required = [
        "data/work_assistant.db",
        "data/work_assistant.db-wal",
        "data/work_assistant.db-shm",
        "data/work_assistant.db.bak-*",
        "logs/",
        "trash/",
        "outputs/",
    ];
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = existing.lines().map(ToString::to_string).collect();
    let mut changed = false;
    for rule in required {
        if !lines.iter().any(|l| l.trim() == rule) {
            lines.push(rule.to_string());
            changed = true;
        }
    }
    if changed || !path.exists() {
        let mut content = lines.join("\n");
        if !content.ends_with('\n') {
            content.push('\n');
        }
        fs::write(&path, content).map_err(|e| format!("写入 .gitignore 失败: {e}"))?;
    }
    Ok(())
}

pub fn get_git_sync_status(root: &Path) -> GitSyncStatus {
    let git_available = run_git(root, &["--version"]).is_ok();
    if !git_available {
        return GitSyncStatus {
            git_available: false,
            is_repo: false,
            branch: String::new(),
            remote_url: String::new(),
            dirty_count: 0,
            message: "未检测到 git 命令，请先安装 Git 或使用下方 ZIP 快照迁移".to_string(),
        };
    }

    let is_repo = root.join(".git").exists()
        && run_git(root, &["rev-parse", "--is-inside-work-tree"]).is_ok();
    if !is_repo {
        return GitSyncStatus {
            git_available: true,
            is_repo: false,
            branch: "main".to_string(),
            remote_url: String::new(),
            dirty_count: 0,
            message: "工作区尚未初始化 Git 仓库，填写远程仓库地址后点击「一键 Git 同步」即可初始化"
                .to_string(),
        };
    }

    let branch = run_git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .filter(|s| !s.is_empty() && s != "HEAD")
        .unwrap_or_else(|| "main".to_string());
    let remote_url = run_git(root, &["remote", "get-url", "origin"]).unwrap_or_default();
    let dirty_count = run_git(root, &["status", "--porcelain"])
        .map(|out| out.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);

    let message = if remote_url.is_empty() {
        format!("本地分支 {branch}（待绑定 origin 远程仓库）")
    } else if dirty_count > 0 {
        format!("分支 {branch} · {dirty_count} 项待同步变更")
    } else {
        format!("分支 {branch} · 本地工作区干净")
    };

    GitSyncStatus {
        git_available: true,
        is_repo: true,
        branch,
        remote_url,
        dirty_count,
        message,
    }
}

pub fn run_git_sync(
    root: &Path,
    remote_url: Option<&str>,
    commit_message: Option<&str>,
) -> Result<GitSyncResult, String> {
    if run_git(root, &["--version"]).is_err() {
        return Err("未检测到 git 命令，请先安装 Git".to_string());
    }
    ensure_workspace_gitignore(root)?;

    if !root.join(".git").exists() {
        let _ = run_git(root, &["init", "-b", "main"]).or_else(|_| run_git(root, &["init"]));
    }

    if let Some(url) = remote_url.map(str::trim).filter(|s| !s.is_empty()) {
        if run_git(root, &["remote", "get-url", "origin"]).is_ok() {
            run_git(root, &["remote", "set-url", "origin", url])?;
        } else {
            run_git(root, &["remote", "add", "origin", url])?;
        }
    }

    let branch = run_git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .filter(|s| !s.is_empty() && s != "HEAD")
        .unwrap_or_else(|| "main".to_string());

    run_git(root, &["add", "-A"])?;
    let dirty = run_git(root, &["status", "--porcelain"])?
        .lines()
        .any(|l| !l.trim().is_empty());

    let mut committed = false;
    if dirty {
        let msg = commit_message
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("WorkSinan sync {}", crate::db::now_string()));
        let has_user = run_git(root, &["config", "user.name"]).is_ok()
            && run_git(root, &["config", "user.email"]).is_ok();
        if has_user {
            run_git(root, &["commit", "-m", &msg])?;
        } else {
            run_git(
                root,
                &[
                    "-c",
                    "user.name=WorkSinan",
                    "-c",
                    "user.email=sync@worksinan.local",
                    "commit",
                    "-m",
                    &msg,
                ],
            )?;
        }
        committed = true;
    }

    let has_remote = run_git(root, &["remote", "get-url", "origin"]).is_ok();
    let mut pulled = false;
    let mut pushed = false;
    if has_remote {
        if run_git(root, &["ls-remote", "--heads", "origin", &branch])
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
        {
            run_git(
                root,
                &["pull", "--rebase", "--autostash", "origin", &branch],
            )
            .map_err(|e| format!("拉取远程变更失败（如有冲突请手动处理）: {e}"))?;
            pulled = true;
        }
        run_git(root, &["push", "-u", "origin", &branch])
            .map_err(|e| format!("推送至远程仓库失败: {e}"))?;
        pushed = true;
    }

    let message = if has_remote {
        format!(
            "已完成同步（分支 {branch}：{}{}{}）",
            if committed {
                "已提交本地变更"
            } else {
                "本地无新变更"
            },
            if pulled { " · 已拉取远程" } else { "" },
            if pushed { " · 已推送远程" } else { "" }
        )
    } else {
        format!("已完成本地 Git 提交（分支 {branch}），绑定远程仓库后即可跨机推送")
    };

    Ok(GitSyncResult {
        branch,
        committed,
        pulled,
        pushed,
        message,
    })
}

// ------------------------------------------------------------------ ZIP 快照导出/导入

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

fn collect_snapshot_files(root: &Path, rel_base: &str, out: &mut Vec<(String, PathBuf)>) {
    let dir = root.join(rel_base);
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    items.sort();
    for path in items {
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.starts_with('.') || name.starts_with("work_assistant.db") {
            continue;
        }
        let rel = format!("{rel_base}/{name}");
        if path.is_dir() {
            collect_snapshot_files(root, &rel, out);
        } else if path.is_file() {
            out.push((rel, path));
        }
    }
}

pub fn export_workspace_snapshot(
    root: &Path,
    dest_zip: &Path,
) -> Result<SnapshotExportResult, String> {
    let mut files = Vec::new();
    for folder in [
        "data/knowledge",
        "data/meetings",
        "data/assets",
        "data/attachments",
        "data/memories",
        "config",
    ] {
        collect_snapshot_files(root, folder, &mut files);
    }
    if files.is_empty() {
        return Err("当前工作区暂无可导出的文档或配置".to_string());
    }
    if let Some(parent) = dest_zip.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败: {e}"))?;
    }

    let file = File::create(dest_zip).map_err(|e| format!("创建快照文件失败: {e}"))?;
    let mut writer = BufWriter::new(file);
    let mut central: Vec<u8> = Vec::new();
    let mut offset: u32 = 0;
    let mut total_bytes: u64 = 0;
    let mut written_count: usize = 0;

    for (rel_name, abs_path) in files {
        let Ok(raw) = fs::read(&abs_path) else {
            continue;
        };
        if raw.len() > 100 * 1024 * 1024 {
            continue;
        }
        let crc = crc32_ieee(&raw);
        let uncomp_len = raw.len() as u32;
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(&raw)
            .map_err(|e| format!("压缩快照条目失败: {e}"))?;
        let compressed = encoder.finish().map_err(|e| format!("完成压缩失败: {e}"))?;
        let comp_len = compressed.len() as u32;
        let name_bytes = rel_name.as_bytes();
        let name_len = name_bytes.len() as u16;
        let utf8_flag: u16 = 0x0800;

        let local_offset = offset;
        let mut local_header = Vec::with_capacity(30 + name_bytes.len());
        local_header.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local_header.extend_from_slice(&20u16.to_le_bytes());
        local_header.extend_from_slice(&utf8_flag.to_le_bytes());
        local_header.extend_from_slice(&8u16.to_le_bytes());
        local_header.extend_from_slice(&0u16.to_le_bytes());
        local_header.extend_from_slice(&0u16.to_le_bytes());
        local_header.extend_from_slice(&crc.to_le_bytes());
        local_header.extend_from_slice(&comp_len.to_le_bytes());
        local_header.extend_from_slice(&uncomp_len.to_le_bytes());
        local_header.extend_from_slice(&name_len.to_le_bytes());
        local_header.extend_from_slice(&0u16.to_le_bytes());
        local_header.extend_from_slice(name_bytes);

        writer
            .write_all(&local_header)
            .and_then(|()| writer.write_all(&compressed))
            .map_err(|e| format!("写入快照失败: {e}"))?;
        offset = offset
            .saturating_add(local_header.len() as u32)
            .saturating_add(comp_len);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&utf8_flag.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&comp_len.to_le_bytes());
        central.extend_from_slice(&uncomp_len.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);

        total_bytes += raw.len() as u64;
        written_count += 1;
    }

    let cd_offset = offset;
    let cd_len = central.len() as u32;
    let count_u16 = written_count.min(u16::MAX as usize) as u16;
    writer
        .write_all(&central)
        .map_err(|e| format!("写入快照目录失败: {e}"))?;
    let mut eocd = Vec::with_capacity(22);
    eocd.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&count_u16.to_le_bytes());
    eocd.extend_from_slice(&count_u16.to_le_bytes());
    eocd.extend_from_slice(&cd_len.to_le_bytes());
    eocd.extend_from_slice(&cd_offset.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    writer
        .write_all(&eocd)
        .and_then(|()| writer.flush())
        .map_err(|e| format!("保存快照结尾失败: {e}"))?;

    Ok(SnapshotExportResult {
        path: dest_zip.to_string_lossy().to_string(),
        file_count: written_count,
        total_bytes,
    })
}

pub fn import_workspace_snapshot(
    root: &Path,
    src_zip: &Path,
) -> Result<SnapshotImportResult, String> {
    let bytes = fs::read(src_zip).map_err(|e| format!("读取快照文件失败: {e}"))?;
    let entries = read_zip_entries(&bytes)?;
    let mut restored_files = 0usize;

    for entry in entries {
        let normalized = entry.name.replace('\\', "/");
        if normalized.ends_with('/')
            || normalized.is_empty()
            || normalized.starts_with('/')
            || normalized.contains("..")
            || normalized.contains(':')
        {
            continue;
        }
        let allowed = normalized.starts_with("data/") || normalized.starts_with("config/");
        if !allowed || normalized.contains("work_assistant.db") {
            continue;
        }
        let Ok(content) = read_zip_entry(&bytes, &entry) else {
            continue;
        };
        let target = root.join(&normalized);
        if let Some(parent) = target.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&target, content).map_err(|e| format!("恢复快照文件 {normalized} 失败: {e}"))?;
        restored_files += 1;
    }

    Ok(SnapshotImportResult { restored_files })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_export_and_import_roundtrips_docs_and_configs() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let zip_dir = tempfile::tempdir().unwrap();
        let zip_path = zip_dir.path().join("snapshot.zip");

        let know = src_dir.path().join("data").join("knowledge");
        let cfg = src_dir.path().join("config");
        fs::create_dir_all(&know).unwrap();
        fs::create_dir_all(&cfg).unwrap();
        fs::write(know.join("测试文档.md"), "# 标题\n\n跨机同步内容").unwrap();
        fs::write(cfg.join("custom.txt"), "cfg=1").unwrap();

        let exp = export_workspace_snapshot(src_dir.path(), &zip_path).unwrap();
        assert_eq!(exp.file_count, 2);
        assert!(zip_path.is_file());

        let imp = import_workspace_snapshot(dst_dir.path(), &zip_path).unwrap();
        assert_eq!(imp.restored_files, 2);
        assert_eq!(
            fs::read_to_string(dst_dir.path().join("data/knowledge/测试文档.md")).unwrap(),
            "# 标题\n\n跨机同步内容"
        );
        assert_eq!(
            fs::read_to_string(dst_dir.path().join("config/custom.txt")).unwrap(),
            "cfg=1"
        );
    }
}
