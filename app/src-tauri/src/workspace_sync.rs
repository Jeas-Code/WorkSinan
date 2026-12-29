//! Windows / macOS 双机同步与文档配置快照：
//! 1. Git 工作区同步：自动维护 `.gitignore`（排除数据库、日志、产物及所有敏感密钥文件），
//!    自动生成脱敏配置模板 `config/tools.template.yaml`，同步前创建本地恢复点，
//!    发生冲突时阻止覆盖并支持一键中止与回退；
//! 2. 一键 ZIP「文档与脱敏配置快照」：纯 Rust 打包 `data/`（知识库、会议、资源、附件、记忆）
//!    与脱敏后的 `config/`，明确不包含任务数据库（`work_assistant.db`）与任何凭据文件。

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::write::DeflateEncoder;
use flate2::Compression;
use serde::Serialize;

use crate::import::zip::{read_zip_entries, read_zip_entry_limited, ZipEntry};

const MAX_SNAPSHOT_ENTRY: usize = 512 * 1024 * 1024;

const RECOVERY_REF: &str = "refs/worksinan/pre-sync";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSyncStatus {
    pub git_available: bool,
    pub is_repo: bool,
    pub branch: String,
    pub remote_url: String,
    pub dirty_count: usize,
    pub changed_files: Vec<String>,
    pub has_conflict: bool,
    pub conflict_files: Vec<String>,
    pub recovery_ref: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSyncResult {
    pub branch: String,
    pub committed: bool,
    pub pulled: bool,
    pub pushed: bool,
    pub recovery_ref: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotExportResult {
    pub path: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub scope: String,
    pub includes_database: bool,
    pub sanitized_files: Vec<String>,
    pub excluded_secrets: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotImportResult {
    pub restored_files: usize,
    pub skipped_sensitive: Vec<String>,
}

fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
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

/// 判断某个相对路径是否属于禁止同步/导出的敏感凭据文件
pub(crate) fn is_sensitive_config_rel(rel: &str) -> bool {
    let lower = rel.replace('\\', "/").to_ascii_lowercase();
    if lower == "config/cloud_llm.json" {
        return true;
    }
    if lower.starts_with("config/")
        && (lower.contains(".secret")
            || lower.ends_with(".key")
            || lower.ends_with(".pem")
            || lower.ends_with(".env"))
    {
        return true;
    }
    false
}

/// 将 `tools.yaml` 中的敏感凭据字段脱敏，返回脱敏后的 YAML 文本
pub(crate) fn sanitize_tools_yaml_text(raw: &str) -> String {
    let Ok(mut value) = serde_yaml::from_str::<serde_yaml::Value>(raw) else {
        return String::new();
    };
    if let serde_yaml::Value::Mapping(root_map) = &mut value {
        if let Some(serde_yaml::Value::Mapping(mcp)) =
            root_map.get_mut(serde_yaml::Value::String("mcp_server".into()))
        {
            mcp.remove(serde_yaml::Value::String("webhook_token".into()));
        }
        if let Some(serde_yaml::Value::Mapping(im)) =
            root_map.get_mut(serde_yaml::Value::String("im_push".into()))
        {
            for key in [
                "webhookUrl",
                "webhook_url",
                "secret",
                "publicCallbackUrl",
                "public_callback_url",
                "feishuVerificationToken",
                "feishu_verification_token",
                "feishuEncryptKey",
                "feishu_encrypt_key",
            ] {
                im.remove(serde_yaml::Value::String(key.into()));
            }
            im.insert(
                serde_yaml::Value::String("enabled".into()),
                serde_yaml::Value::Bool(false),
            );
        }
    }
    serde_yaml::to_string(&value).unwrap_or_default()
}

/// 生成一份不含密钥的 `config/tools.template.yaml`，供跨机 Git 同步安全使用
fn write_sanitized_tools_template(root: &Path) {
    let src = root.join("config").join("tools.yaml");
    if let Ok(raw) = fs::read_to_string(&src) {
        let sanitized = sanitize_tools_yaml_text(&raw);
        let dest = root.join("config").join("tools.template.yaml");
        let _ = fs::write(dest, sanitized);
    }
}

fn ensure_workspace_gitignore(root: &Path) -> Result<(), String> {
    let path = root.join(".gitignore");
    let required = [
        "data/work_assistant.db",
        "data/work_assistant.db-wal",
        "data/work_assistant.db-shm",
        "data/work_assistant.db.bak-*",
        "data/quick_chat/",
        "config/cloud_llm.json",
        "config/tools.yaml",
        "config/*.secret*",
        "config/*.key",
        "config/*.pem",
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

fn detect_git_conflicts(root: &Path) -> (bool, Vec<String>) {
    let git_dir = root.join(".git");
    let in_progress = git_dir.join("rebase-merge").exists()
        || git_dir.join("rebase-apply").exists()
        || git_dir.join("MERGE_HEAD").exists();
    let conflict_files: Vec<String> = run_git(root, &["diff", "--name-only", "--diff-filter=U"])
        .map(|out| {
            out.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    (in_progress || !conflict_files.is_empty(), conflict_files)
}

fn current_recovery_ref(root: &Path) -> Option<String> {
    run_git(root, &["rev-parse", "--short", RECOVERY_REF])
        .ok()
        .filter(|s| !s.is_empty())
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
            changed_files: Vec::new(),
            has_conflict: false,
            conflict_files: Vec::new(),
            recovery_ref: None,
            message: "未检测到 git 命令，请先安装 Git 或使用下方文档与配置快照迁移".to_string(),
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
            changed_files: Vec::new(),
            has_conflict: false,
            conflict_files: Vec::new(),
            recovery_ref: None,
            message: "工作区尚未初始化 Git 仓库，填写远程仓库地址后点击「一键 Git 同步」即可初始化"
                .to_string(),
        };
    }

    let branch = run_git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .filter(|s| !s.is_empty() && s != "HEAD")
        .unwrap_or_else(|| "main".to_string());
    let remote_url = run_git(root, &["remote", "get-url", "origin"]).unwrap_or_default();
    let changed_files: Vec<String> = run_git(root, &["status", "--porcelain"])
        .map(|out| {
            out.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .take(30)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let dirty_count = changed_files.len();
    let (has_conflict, conflict_files) = detect_git_conflicts(root);
    let recovery_ref = current_recovery_ref(root);

    let message = if has_conflict {
        format!(
            "检测到未解决的 Git 同步冲突（{} 个文件），请先点击「中止并回退到同步前」或手动解决",
            conflict_files.len().max(1)
        )
    } else if remote_url.is_empty() {
        format!("本地分支 {branch}（待绑定 origin 远程仓库；敏感密钥文件已自动隔离）")
    } else if dirty_count > 0 {
        format!("分支 {branch} · {dirty_count} 项待同步变更（已自动排除密钥文件）")
    } else {
        format!("分支 {branch} · 本地工作区干净")
    };

    GitSyncStatus {
        git_available: true,
        is_repo: true,
        branch,
        remote_url,
        dirty_count,
        changed_files,
        has_conflict,
        conflict_files,
        recovery_ref,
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

    let (has_conflict, conflict_files) = detect_git_conflicts(root);
    if has_conflict {
        return Err(format!(
            "工作区存在未解决的冲突（{}），已禁止继续同步以防覆盖数据；请先执行「一键中止并回退」或手动解决冲突。",
            if conflict_files.is_empty() {
                "rebase/merge 进行中".to_string()
            } else {
                conflict_files.join(", ")
            }
        ));
    }

    ensure_workspace_gitignore(root)?;
    write_sanitized_tools_template(root);

    if !root.join(".git").exists() {
        let _ = run_git(root, &["init", "-b", "main"]).or_else(|_| run_git(root, &["init"]));
    }

    // 若历史仓库曾误跟踪敏感密钥文件，移出 Git 索引但保留本机文件
    let _ = run_git(
        root,
        &[
            "rm",
            "--cached",
            "--ignore-unmatch",
            "config/cloud_llm.json",
            "config/tools.yaml",
        ],
    );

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

    // 同步前记录本地恢复点（若已有 HEAD 提交）
    if let Ok(head_sha) = run_git(root, &["rev-parse", "HEAD"]) {
        if !head_sha.is_empty() {
            let _ = run_git(root, &["update-ref", RECOVERY_REF, &head_sha]);
        }
    }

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

    // 提交后刷新恢复点，保证 pull --rebase 失败时能完整回到提交后的安全状态
    if let Ok(head_sha) = run_git(root, &["rev-parse", "HEAD"]) {
        if !head_sha.is_empty() {
            let _ = run_git(root, &["update-ref", RECOVERY_REF, &head_sha]);
        }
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
            .map_err(|e| {
                format!("拉取远程变更产生冲突（已保留同步前恢复点，可在设置页一键回退）: {e}")
            })?;
            pulled = true;
        }
        run_git(root, &["push", "-u", "origin", &branch])
            .map_err(|e| format!("推送至远程仓库失败: {e}"))?;
        pushed = true;
    }

    let recovery_ref = current_recovery_ref(root);
    let message = if has_remote {
        format!(
            "已完成同步（分支 {branch}：{}{}{} · 密钥文件已自动排除）",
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
        recovery_ref,
        message,
    })
}

/// 中止冲突中的 rebase/merge 并回退到最近一次同步前保存的本地恢复点
pub fn abort_and_rollback_git_sync(root: &Path) -> Result<GitSyncStatus, String> {
    if !root.join(".git").exists() {
        return Err("当前工作区尚未初始化 Git 仓库".to_string());
    }
    let _ = run_git(root, &["rebase", "--abort"]);
    let _ = run_git(root, &["merge", "--abort"]);
    if let Ok(sha) = run_git(root, &["rev-parse", RECOVERY_REF]) {
        if !sha.is_empty() {
            run_git(root, &["reset", "--hard", &sha])
                .map_err(|e| format!("回退到同步前恢复点失败: {e}"))?;
        }
    }
    Ok(get_git_sync_status(root))
}

// ------------------------------------------------------------------ ZIP 文档与脱敏配置快照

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

fn collect_snapshot_files(
    root: &Path,
    rel_base: &str,
    out: &mut Vec<(String, PathBuf)>,
    excluded_secrets: &mut Vec<String>,
) -> Result<(), String> {
    let dir = root.join(rel_base);
    let metadata = match fs::symlink_metadata(&dir) {
        Ok(m) => m,
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && matches!(rel_base, "config" | "data") =>
        {
            return Ok(())
        }
        Err(e) => return Err(format!("无法检查快照目录 {rel_base}：{e}")),
    };
    if linked(&metadata) {
        return Err(format!("快照目录不能指向链接：{rel_base}"));
    }
    for item in fs::read_dir(&dir).map_err(|e| format!("无法读取快照目录 {rel_base}：{e}"))?
    {
        let entry = item.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "文件名编码不支持，无法可靠备份")?;
        if name.starts_with('.') {
            continue;
        }
        let rel = format!("{rel_base}/{name}");
        if rel == "data/quick_chat" || name.starts_with("work_assistant.db") {
            continue;
        }
        if is_sensitive_config_rel(&rel) {
            excluded_secrets.push(rel);
            continue;
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if linked(&meta) {
            return Err(format!("发现链接，请移出快照目录后重试：{rel}"));
        }
        if meta.is_dir() {
            collect_snapshot_files(root, &rel, out, excluded_secrets)?;
        } else if meta.is_file() {
            if meta.len() > MAX_SNAPSHOT_ENTRY as u64 {
                return Err(format!("快照单文件超过 512 MiB：{rel}"));
            }
            out.push((rel, path));
        }
    }
    Ok(())
}

pub(crate) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

fn write_zip_entry(
    writer: &mut BufWriter<File>,
    central: &mut Vec<u8>,
    offset: &mut u32,
    rel_name: &str,
    raw: &[u8],
) -> Result<(), String> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(raw)
        .map_err(|e| format!("压缩 {rel_name} 失败: {e}"))?;
    let compressed = encoder
        .finish()
        .map_err(|e| format!("完成压缩 {rel_name} 失败: {e}"))?;

    let crc = crc32_ieee(raw);
    let name_bytes = rel_name.as_bytes();
    let local_offset = *offset;
    let comp_len = compressed.len() as u32;
    let uncomp_len = raw.len() as u32;
    let name_len = u16::try_from(name_bytes.len()).map_err(|_| "快照路径过长")?;
    let utf8_flag: u16 = 0x0800;

    let mut local = Vec::with_capacity(30 + name_bytes.len());
    local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    local.extend_from_slice(&20u16.to_le_bytes());
    local.extend_from_slice(&utf8_flag.to_le_bytes());
    local.extend_from_slice(&8u16.to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes());
    local.extend_from_slice(&crc.to_le_bytes());
    local.extend_from_slice(&comp_len.to_le_bytes());
    local.extend_from_slice(&uncomp_len.to_le_bytes());
    local.extend_from_slice(&name_len.to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes());
    local.extend_from_slice(name_bytes);

    writer
        .write_all(&local)
        .and_then(|()| writer.write_all(&compressed))
        .map_err(|e| format!("写入快照条目失败: {e}"))?;
    *offset = offset
        .checked_add(local.len() as u32)
        .and_then(|n| n.checked_add(comp_len))
        .ok_or("快照超过 ZIP32 容量")?;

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
    Ok(())
}

pub fn export_workspace_snapshot(
    root: &Path,
    dest_zip: &Path,
) -> Result<SnapshotExportResult, String> {
    let mut files = Vec::new();
    let mut excluded_secrets = Vec::new();
    collect_snapshot_files(root, "data", &mut files, &mut excluded_secrets)?;
    collect_snapshot_files(root, "config", &mut files, &mut excluded_secrets)?;
    if files.len() >= usize::from(u16::MAX) {
        return Err("快照文件数量超出 ZIP32 上限".into());
    }
    if dest_zip.starts_with(root.join("data")) || dest_zip.starts_with(root.join("config")) {
        return Err("请将快照保存在 data 和 config 之外".into());
    }

    if let Some(parent) = dest_zip.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建导出目录失败: {e}"))?;
    }
    let file = File::create(dest_zip).map_err(|e| format!("创建快照文件失败: {e}"))?;
    let mut writer = BufWriter::new(file);

    let mut central = Vec::new();
    let mut offset: u32 = 0;
    let mut total_bytes: u64 = 0;
    let mut written_count = 0usize;
    let mut sanitized_files = Vec::new();

    for (rel_name, abs_path) in files {
        let raw_disk = fs::read(&abs_path).map_err(|e| format!("无法备份 {rel_name}：{e}"))?;
        if raw_disk.len() > MAX_SNAPSHOT_ENTRY {
            return Err("快照单文件超出限制".into());
        }
        let raw = if rel_name == "config/tools.yaml" {
            let text = String::from_utf8(raw_disk).map_err(|_| "tools.yaml 无法安全脱敏")?;
            sanitized_files.push(rel_name.clone());
            let sanitized = sanitize_tools_yaml_text(&text);
            if sanitized.is_empty() {
                return Err("工具配置解析失败，已停止导出".into());
            }
            sanitized.into_bytes()
        } else {
            raw_disk
        };
        write_zip_entry(&mut writer, &mut central, &mut offset, &rel_name, &raw)?;
        total_bytes += raw.len() as u64;
        written_count += 1;
    }

    // 写入快照元数据清单，明确标注不包含数据库且已做敏感脱敏
    let manifest = serde_json::json!({
        "format": "worksinan-docs-config-snapshot-v1",
        "scope": "docs_and_sanitized_config",
        "includesDatabase": false,
        "sanitizedFiles": sanitized_files,
        "excludedSecrets": excluded_secrets,
        "exportedAt": crate::db::now_string(),
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    write_zip_entry(
        &mut writer,
        &mut central,
        &mut offset,
        "manifest.json",
        &manifest_bytes,
    )?;
    if offset as u64 + central.len() as u64 + 22 > u32::MAX as u64 {
        return Err("快照超过 ZIP32 容量".into());
    }

    let cd_offset = offset;
    let cd_len = central.len() as u32;
    let total_entries = (written_count + 1).min(u16::MAX as usize) as u16;
    writer
        .write_all(&central)
        .map_err(|e| format!("写入快照目录失败: {e}"))?;
    let mut eocd = Vec::with_capacity(22);
    eocd.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&total_entries.to_le_bytes());
    eocd.extend_from_slice(&total_entries.to_le_bytes());
    eocd.extend_from_slice(&cd_len.to_le_bytes());
    eocd.extend_from_slice(&cd_offset.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    writer
        .write_all(&eocd)
        .and_then(|()| writer.flush())
        .map_err(|e| format!("保存快照结尾失败: {e}"))?;

    writer.get_ref().sync_all().map_err(|e| e.to_string())?;
    Ok(SnapshotExportResult {
        path: dest_zip.to_string_lossy().to_string(),
        file_count: written_count,
        total_bytes,
        scope: "文档与脱敏配置快照（不含任务数据库与密钥）".to_string(),
        includes_database: false,
        sanitized_files,
        excluded_secrets,
    })
}

fn checked_content(bytes: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, String> {
    if entry.uncompressed_size > MAX_SNAPSHOT_ENTRY {
        return Err("快照单文件超过 512 MiB".into());
    }
    let content = read_zip_entry_limited(bytes, entry, entry.uncompressed_size)?;
    if content.len() != entry.uncompressed_size || crc32_ieee(&content) != entry.crc32 {
        return Err(format!("快照内容不完整：{}", entry.name));
    }
    Ok(content)
}

pub(crate) fn verify_snapshot(path: &Path, expected: usize) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let entries = read_zip_entries(&bytes)?;
    if expected.checked_add(1) != Some(entries.len())
        || !entries.iter().any(|e| e.name == "manifest.json")
    {
        return Err("快照文件清单与预期不符".into());
    }
    for entry in &entries {
        checked_content(&bytes, entry)?;
    }
    Ok(())
}

pub fn import_workspace_snapshot(
    root: &Path,
    src_zip: &Path,
) -> Result<SnapshotImportResult, String> {
    let bytes = fs::read(src_zip).map_err(|e| format!("读取快照文件失败: {e}"))?;
    let entries = read_zip_entries(&bytes)?;
    let mut restored_files = 0usize;
    let mut skipped_sensitive = Vec::new();

    for entry in entries {
        let normalized = entry.name.replace('\\', "/");
        if normalized.ends_with('/')
            || normalized.is_empty()
            || normalized.starts_with('/')
            || normalized
                .split('/')
                .any(|part| matches!(part, ".." | "." | ""))
            || normalized.contains(':')
            || normalized == "manifest.json"
        {
            continue;
        }
        if is_sensitive_config_rel(&normalized) {
            skipped_sensitive.push(normalized);
            continue;
        }
        let allowed = normalized.starts_with("data/") || normalized.starts_with("config/");
        if !allowed || normalized.contains("work_assistant.db") {
            continue;
        }
        let content = checked_content(&bytes, &entry)?;
        let target = root.join(&normalized);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            if !parent
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(root.canonicalize().map_err(|e| e.to_string())?)
            {
                return Err("目标超出恢复目录".into());
            }
        }
        if fs::symlink_metadata(&target).is_ok_and(|m| linked(&m)) {
            return Err("不能恢复到链接文件".into());
        }
        fs::write(&target, content).map_err(|e| format!("恢复快照文件 {normalized} 失败: {e}"))?;
        restored_files += 1;
    }

    Ok(SnapshotImportResult {
        restored_files,
        skipped_sensitive,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_export_excludes_secrets_and_sanitizes_tools_yaml() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let zip_dir = tempfile::tempdir().unwrap();
        let zip_path = zip_dir.path().join("snapshot.zip");

        let know = src_dir.path().join("data").join("knowledge");
        let cfg = src_dir.path().join("config");
        fs::create_dir_all(&know).unwrap();
        fs::create_dir_all(&cfg).unwrap();
        fs::write(know.join("测试文档.md"), "# 标题\n\n跨机同步内容").unwrap();
        fs::write(
            cfg.join("cloud_llm.json"),
            r#"{"apiKey":"demo-placeholder-value"}"#,
        )
        .unwrap();
        fs::write(
            cfg.join("tools.yaml"),
            "mcp_server:\n  host: 127.0.0.1\n  port: 18765\n  webhook_token: demo_tok_123\nim_push:\n  enabled: true\n  provider: feishu\n  secret: demo_sec_456\n  webhookUrl: https://example.invalid/hook/abc\n",
        )
        .unwrap();

        let exp = export_workspace_snapshot(src_dir.path(), &zip_path).unwrap();
        assert_eq!(exp.file_count, 2);
        assert!(!exp.includes_database);
        assert!(exp
            .excluded_secrets
            .contains(&"config/cloud_llm.json".to_string()));
        assert!(exp
            .sanitized_files
            .contains(&"config/tools.yaml".to_string()));

        let imp = import_workspace_snapshot(dst_dir.path(), &zip_path).unwrap();
        assert_eq!(imp.restored_files, 2);
        assert!(!dst_dir.path().join("config/cloud_llm.json").exists());

        let restored_yaml = fs::read_to_string(dst_dir.path().join("config/tools.yaml")).unwrap();
        assert!(!restored_yaml.contains("demo_tok_123"));
        assert!(!restored_yaml.contains("demo_sec_456"));
        assert!(!restored_yaml.contains("example.invalid"));
    }

    #[test]
    fn large_attachment_is_not_silently_dropped_and_corruption_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("input");
        let rel = "data/attachments/sample.bin";
        fs::create_dir_all(root.join("data/attachments")).unwrap();
        let size = 16 * 1024 * 1024 + 100;
        fs::write(root.join(rel), vec![7u8; size]).unwrap();
        let zip = dir.path().join("copy.zip");
        let result = export_workspace_snapshot(&root, &zip).unwrap();
        verify_snapshot(&zip, result.file_count).unwrap();
        let out = dir.path().join("out");
        assert_eq!(
            import_workspace_snapshot(&out, &zip)
                .unwrap()
                .restored_files,
            1
        );
        assert_eq!(fs::metadata(out.join(rel)).unwrap().len(), size as u64);
        let mut bytes = fs::read(&zip).unwrap();
        let offset = bytes
            .windows(4)
            .position(|x| x == [0x50, 0x4b, 0x01, 0x02])
            .unwrap();
        bytes[offset + 16] ^= 1;
        fs::write(&zip, bytes).unwrap();
        assert!(verify_snapshot(&zip, 1).is_err());
    }

    #[test]
    fn workspace_gitignore_excludes_secret_files() {
        let dir = tempfile::tempdir().unwrap();
        ensure_workspace_gitignore(dir.path()).unwrap();
        let text = fs::read_to_string(dir.path().join(".gitignore")).unwrap();
        assert!(text.contains("config/cloud_llm.json"));
        assert!(text.contains("config/tools.yaml"));
        assert!(text.contains("config/*.secret*"));
    }
}
