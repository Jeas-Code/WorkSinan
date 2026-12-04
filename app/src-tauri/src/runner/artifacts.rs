use std::fs;
use std::path::{Path, PathBuf};

use crate::db::Task;

use super::context::output_dir_for;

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

pub(crate) fn is_hidden_artifact(name: &str) -> bool {
    matches!(name, "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" | "run.log")
}

pub fn artifact_dir(workspace_root: &Path, task: &Task) -> PathBuf {
    task.output_dir
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| output_dir_for(workspace_root, &task.id))
}

pub(crate) const ARTIFACT_MAX_DEPTH: usize = 3;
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
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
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
