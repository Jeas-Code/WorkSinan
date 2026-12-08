//! 知识库与会议纪要文档去重引擎：
//! - 导入时基于原文件 SHA-256 哈希与规范化正文哈希自动拦截重复文件；
//! - 支持一键扫描存量文档重复组，安全将冗余副本移入 Trash 并同步清理索引。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::db;
use crate::workspace;

use super::{folder_for, SkippedFile};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateDocItem {
    pub rel_path: String,
    pub title: String,
    pub updated_at: String,
    pub size_bytes: u64,
    pub keep: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub key: String,
    pub reason: String,
    pub items: Vec<DuplicateDocItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateScanResult {
    pub total_scanned: usize,
    pub groups: Vec<DuplicateGroup>,
    pub removable_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeduplicateResult {
    pub removed_count: usize,
    pub removed_paths: Vec<String>,
    pub failed: Vec<SkippedFile>,
}

#[derive(Debug, Default)]
pub(crate) struct DocDedupMeta {
    pub title: Option<String>,
    pub source_hash: Option<String>,
    pub asset_path: Option<String>,
}

/// 计算字节切片的 SHA-256 小写十六进制摘要
pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 流式计算本地文件的 SHA-256（64 KB 缓冲区，大文件不会占用高内存）
pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("打开文件计算哈希失败: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取文件计算哈希失败: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

/// 解析 Markdown YAML Frontmatter 中与去重相关的元数据
pub(crate) fn parse_doc_dedup_meta(raw: &str) -> DocDedupMeta {
    let normalized = raw.replace("\r\n", "\n");
    let Some(rest) = normalized.strip_prefix("---\n") else {
        return DocDedupMeta::default();
    };
    let Some(end) = rest.find("\n---") else {
        return DocDedupMeta::default();
    };
    let yaml_str = &rest[..end];
    let Ok(val) = serde_yaml::from_str::<serde_yaml::Value>(yaml_str) else {
        return DocDedupMeta::default();
    };
    let get_str = |key: &str| {
        val.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    DocDedupMeta {
        title: get_str("title"),
        source_hash: get_str("sourceHash"),
        asset_path: get_str("assetPath"),
    }
}

/// 剥离 Frontmatter 与首个 H1 标题后，计算正文规范化 SHA-256。
/// - 空文档 / 仅含单个 `worksinan-asset://` 链接的资源占位文档返回 `None`（交由 `sourceHash` / `assetPath` 哈希去重，避免误判）。
pub(crate) fn normalize_body_for_hash(markdown_doc: &str) -> Option<String> {
    let normalized = markdown_doc.replace("\r\n", "\n");
    let without_fm = if let Some(rest) = normalized.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            let after = &rest[end + 4..];
            after.strip_prefix('\n').unwrap_or(after)
        } else {
            normalized.as_str()
        }
    } else {
        normalized.as_str()
    };

    let mut lines: Vec<&str> = without_fm.trim().lines().collect();
    if let Some(first) = lines.first() {
        if first.trim_start().starts_with("# ") {
            lines.remove(0);
        }
    }
    let body = lines.join("\n").trim().to_string();
    if body.is_empty() || body == "（空文档）" {
        return None;
    }

    // 若正文非空行去掉 worksinan-asset:// 链接与引用提示后几乎没有实质文本，则不走正文哈希，
    // 防止不同图片/视频因占位模板相似而被误判重复。
    let substantive: String = body
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.contains("worksinan-asset://")
                && !line.starts_with("- 文件大小：")
                && !line.starts_with("> 该 PDF 为扫描件")
                && !line.starts_with("> 压缩包超过")
        })
        .collect::<Vec<_>>()
        .join("\n");
    if substantive.trim().is_empty() {
        return None;
    }

    Some(sha256_bytes(body.as_bytes()))
}

fn collect_md_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    items.sort();
    for path in items {
        if path.is_dir() {
            collect_md_files(&path, out);
        } else if path.is_file()
            && path
                .extension()
                .map(|e| e.to_string_lossy().eq_ignore_ascii_case("md"))
                .unwrap_or(false)
        {
            out.push(path);
        }
    }
}

fn resolve_asset_abs(root: &Path, asset_path: &str) -> Option<PathBuf> {
    let normalized = asset_path.trim().replace('\\', "/");
    if normalized.is_empty() || normalized.contains("..") || !normalized.starts_with("assets/") {
        return None;
    }
    let abs = root.join("data").join(normalized);
    if abs.is_file() {
        Some(abs)
    } else {
        None
    }
}

/// 导入阶段使用的内存去重索引：覆盖已有文档 + 本批次已写入文档
pub(crate) struct DedupIndex {
    source_hashes: HashMap<String, String>,
    body_hashes: HashMap<String, String>,
}

impl DedupIndex {
    pub(crate) fn from_workspace(root: &Path, doc_type: &str) -> Self {
        let mut index = Self {
            source_hashes: HashMap::new(),
            body_hashes: HashMap::new(),
        };
        let Ok((folder, _)) = folder_for(doc_type) else {
            return index;
        };
        let dir = root.join(folder);
        if !dir.is_dir() {
            return index;
        }
        let mut files = Vec::new();
        collect_md_files(&dir, &mut files);
        for file in files {
            let Ok(raw) = fs::read_to_string(&file) else {
                continue;
            };
            let meta = parse_doc_dedup_meta(&raw);
            let fallback_title = file
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "已有文档".to_string());
            let title = meta.title.unwrap_or(fallback_title);

            if let Some(hash) = meta.source_hash {
                index
                    .source_hashes
                    .entry(hash)
                    .or_insert_with(|| title.clone());
            } else if let Some(asset) = meta.asset_path {
                if let Some(abs) = resolve_asset_abs(root, &asset) {
                    if let Ok(hash) = sha256_file(&abs) {
                        index
                            .source_hashes
                            .entry(hash)
                            .or_insert_with(|| title.clone());
                    }
                }
            }

            if let Some(body_hash) = normalize_body_for_hash(&raw) {
                index.body_hashes.entry(body_hash).or_insert(title);
            }
        }
        index
    }

    pub(crate) fn find_by_source_hash(&self, hash: &str) -> Option<&str> {
        self.source_hashes.get(hash).map(String::as_str)
    }

    pub(crate) fn find_by_body_hash(&self, hash: &str) -> Option<&str> {
        self.body_hashes.get(hash).map(String::as_str)
    }

    pub(crate) fn register(
        &mut self,
        title: String,
        source_hash: Option<String>,
        body_hash: Option<String>,
    ) {
        if let Some(hash) = source_hash {
            self.source_hashes
                .entry(hash)
                .or_insert_with(|| title.clone());
        }
        if let Some(hash) = body_hash {
            self.body_hashes.entry(hash).or_insert(title);
        }
    }
}

fn has_numeric_copy_suffix(rel_path: &str) -> bool {
    let stem = Path::new(rel_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let Some((_, suffix)) = stem.rsplit_once('-') else {
        return false;
    };
    !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit())
}

fn format_mtime(path: &Path) -> String {
    let Ok(meta) = fs::metadata(path) else {
        return String::new();
    };
    let Ok(modified) = meta.modified() else {
        return String::new();
    };
    let dt: chrono::DateTime<chrono::Local> = modified.into();
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 扫描知识库或会议目录中的重复文档（只读预览，不修改磁盘）
pub fn scan_duplicate_documents(
    root: &Path,
    doc_type: &str,
) -> Result<DuplicateScanResult, String> {
    let (folder, _) = folder_for(doc_type)?;
    let dir = root.join(folder);
    if !dir.is_dir() {
        return Ok(DuplicateScanResult {
            total_scanned: 0,
            groups: Vec::new(),
            removable_count: 0,
        });
    }

    let data_root = root.join("data");
    let mut files = Vec::new();
    collect_md_files(&dir, &mut files);
    let total_scanned = files.len();

    // key -> (reason, items)
    let mut grouped: HashMap<String, (&'static str, Vec<DuplicateDocItem>)> = HashMap::new();

    for file in files {
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let Ok(rel) = file.strip_prefix(&data_root) else {
            continue;
        };
        let rel_path = rel.to_string_lossy().replace('\\', "/");
        let meta = parse_doc_dedup_meta(&raw);
        let fallback_title = file
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| rel_path.clone());
        let title = meta.title.unwrap_or(fallback_title);
        let size_bytes = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        let updated_at = format_mtime(&file);

        // 优先按原文件/附件 SHA-256 归组（同一命名空间，兼容新老文档），其次按规范化正文哈希归组
        let dedup_key: Option<(String, &'static str)> = if let Some(hash) = meta.source_hash {
            Some((format!("src:{hash}"), "原文件完全相同"))
        } else if let Some(asset) = meta.asset_path {
            resolve_asset_abs(root, &asset)
                .and_then(|abs| sha256_file(&abs).ok())
                .map(|hash| (format!("src:{hash}"), "附件文件完全相同"))
                .or_else(|| {
                    normalize_body_for_hash(&raw).map(|h| (format!("body:{h}"), "文档正文完全一致"))
                })
        } else {
            normalize_body_for_hash(&raw).map(|h| (format!("body:{h}"), "文档正文完全一致"))
        };

        let Some((key, reason)) = dedup_key else {
            continue;
        };

        let entry = grouped.entry(key).or_insert_with(|| (reason, Vec::new()));
        entry.1.push(DuplicateDocItem {
            rel_path,
            title,
            updated_at,
            size_bytes,
            keep: false,
        });
    }

    let mut groups: Vec<DuplicateGroup> = Vec::new();
    let mut removable_count = 0usize;

    for (key, (reason, mut items)) in grouped {
        if items.len() < 2 {
            continue;
        }
        // 保留优先级：不带 `-2/-3` 副本后缀 > 路径更短 > 路径字典序靠前
        items.sort_by(|a, b| {
            has_numeric_copy_suffix(&a.rel_path)
                .cmp(&has_numeric_copy_suffix(&b.rel_path))
                .then_with(|| a.rel_path.len().cmp(&b.rel_path.len()))
                .then_with(|| a.rel_path.cmp(&b.rel_path))
        });
        items[0].keep = true;
        removable_count += items.len() - 1;
        groups.push(DuplicateGroup {
            key,
            reason: reason.to_string(),
            items,
        });
    }

    groups.sort_by(|a, b| {
        b.items
            .len()
            .cmp(&a.items.len())
            .then_with(|| a.items[0].title.cmp(&b.items[0].title))
    });

    Ok(DuplicateScanResult {
        total_scanned,
        groups,
        removable_count,
    })
}

/// 批量清理用户确认移除的重复文档（安全移入 Trash 并同步清理数据库索引）
pub fn deduplicate_documents(
    conn: &Connection,
    root: &Path,
    doc_type: &str,
    rel_paths: &[String],
) -> Result<DeduplicateResult, String> {
    let (_, prefix) = folder_for(doc_type)?;
    let expected_prefix = format!("{prefix}/");
    let mut removed_paths = Vec::new();
    let mut failed = Vec::new();

    for raw in rel_paths {
        let normalized = raw.trim().replace('\\', "/");
        if normalized.is_empty()
            || normalized.contains("..")
            || !normalized.starts_with(&expected_prefix)
        {
            failed.push(SkippedFile {
                path: raw.clone(),
                reason: "路径不属于当前文档目录，已跳过".to_string(),
            });
            continue;
        }
        match workspace::delete_document(root, &normalized) {
            Ok(()) => {
                if let Err(err) = db::delete_document_by_rel(conn, &normalized) {
                    failed.push(SkippedFile {
                        path: normalized,
                        reason: format!("文件已移入回收站，但清理索引失败: {err}"),
                    });
                } else {
                    removed_paths.push(normalized);
                }
            }
            Err(err) => {
                failed.push(SkippedFile {
                    path: normalized,
                    reason: err,
                });
            }
        }
    }

    Ok(DeduplicateResult {
        removed_count: removed_paths.len(),
        removed_paths,
        failed,
    })
}

#[cfg(test)]
mod tests {
    use super::{normalize_body_for_hash, parse_doc_dedup_meta, sha256_bytes};

    #[test]
    fn parses_frontmatter_dedup_fields() {
        let doc = "---\ntitle: 测试文档\nsourceHash: abc123\nassetPath: assets/knowledge/a.png\n---\n\n# 测试文档\n\n正文。\n";
        let meta = parse_doc_dedup_meta(doc);
        assert_eq!(meta.title.as_deref(), Some("测试文档"));
        assert_eq!(meta.source_hash.as_deref(), Some("abc123"));
        assert_eq!(meta.asset_path.as_deref(), Some("assets/knowledge/a.png"));
    }

    #[test]
    fn normalizes_body_ignoring_frontmatter_and_h1() {
        let doc_a = "---\ntitle: 文档A\nsource: /tmp/a.md\n---\n\n# 文档A\n\n相同的核心内容。\n";
        let doc_b = "---\ntitle: 文档B\nsource: /tmp/b.md\n---\n\n# 文档B\n\n相同的核心内容。\r\n";
        assert_eq!(
            normalize_body_for_hash(doc_a),
            normalize_body_for_hash(doc_b)
        );
        assert!(normalize_body_for_hash("---\ntitle: 空\n---\n\n# 空\n\n（空文档）\n").is_none());
        assert!(normalize_body_for_hash(
            "---\ntitle: 图片\n---\n\n# 图片\n\n![a](<worksinan-asset://assets/knowledge/a.png>)\n"
        )
        .is_none());
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_bytes(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }
}
