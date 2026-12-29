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
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if dir_has_visible_file(&entry.path(), depth + 1) {
                return true;
            }
            continue;
        }
        if kind.is_file() && entry.metadata().is_ok_and(|m| m.len() > 0) {
            return true;
        }
    }
    false
}

/// 判断产物目录中是否至少存在一个非空的有效交付文件（排除内部上下文文件与 run.log）
pub(crate) fn has_deliverable_artifact(out_dir: &Path) -> bool {
    if !out_dir.is_dir() {
        return false;
    }
    dir_has_visible_file(out_dir, 0)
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
        // Inspect the entry itself. Following directory links could enumerate
        // filenames outside this task before the preview path check runs.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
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
        if !kind.is_file() || is_hidden_artifact(&name) {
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
    read_artifact_in_dir(&artifact_dir(workspace_root, task), rel_path)
}

pub(crate) fn read_artifact_in_dir(dir: &Path, rel_path: &str) -> Result<String, String> {
    let rel = rel_path.trim().replace('\\', "/");
    if rel.is_empty()
        || rel.starts_with('/')
        || rel
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("非法产物路径".to_string());
    }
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
            crate::attachments::base64_encode(&bytes)
        ));
    }
    if meta.len() > TEXT_PREVIEW_MAX_BYTES {
        return Err("文件超过 2MB，请打开产物目录查看".to_string());
    }
    let bytes = fs::read(&canon).map_err(|e| format!("读取产物失败: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

#[cfg(test)]
mod tests {
    use super::{list_artifacts, ARTIFACT_MAX_DEPTH};
    use crate::attachments::base64_encode;
    use crate::db::Task;
    use std::fs;
    use std::path::PathBuf;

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
            priority: 0,
            depends_on: Vec::new(),
            scheduled_at: None,
            weak_depends_on: Vec::new(),
            project_id: None,
            autonomy_mode: None,
            revision: 0,
            blocked: None,
            source_key: None,
            topic_id: None,
            verify_cmd: None,
            auto_approve: false,
            max_retries: 0,
            retry_count: 0,
            rework_count: 0,
            max_reworks: crate::db::DEFAULT_MAX_REWORKS,
            clarification_question: None,
            clarification_answer: None,
            employee_id: None,
            source_group_id: None,
            source_message_id: None,
            goal_id: None,
            milestone_id: None,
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

    #[cfg(unix)]
    #[test]
    fn artifact_listing_does_not_follow_links_out_of_the_task() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let out = root.path().join("out");
        let other = root.path().join("other");
        fs::create_dir_all(&out).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("notes.md"), "other").unwrap();
        symlink(&other, out.join("linked-directory")).unwrap();
        symlink(other.join("notes.md"), out.join("linked-file.md")).unwrap();
        let listing = list_artifacts(root.path(), &sample_task(out.clone())).unwrap();
        assert!(listing.items.is_empty());
        assert!(!listing.truncated);
        assert!(!super::has_deliverable_artifact(&out));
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

    #[test]
    fn has_deliverable_artifact_ignores_internal_and_empty_files() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("CLAUDE.md"), "ctx").unwrap();
        fs::write(out.join("run.log"), "log").unwrap();
        fs::write(out.join("RESULT.md"), "").unwrap();
        assert!(
            !super::has_deliverable_artifact(&out),
            "只有内部文件或 0 字节文件时不应判定为有有效产物"
        );

        fs::write(out.join("RESULT.md"), "# 完成摘要").unwrap();
        assert!(
            super::has_deliverable_artifact(&out),
            "存在非空 RESULT.md 时应判定为有有效产物"
        );
    }
}
