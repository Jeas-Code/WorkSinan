use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use rusqlite::Connection;
use serde::Serialize;

use crate::db::{self, Document};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct ParsedMarkdown {
    pub title: String,
    pub tags: String,
    pub summary: String,
    pub body: String,
}

fn clean_heading(text: &str) -> String {
    text.trim().trim_start_matches('#').trim().to_string()
}

fn truncate_chars(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

pub fn parse_markdown(raw: &str, fallback_title: &str) -> ParsedMarkdown {
    let normalized = raw.replace("\r\n", "\n");
    let mut title = String::new();
    let mut tags = String::new();
    let mut summary = String::new();
    let mut body = normalized.clone();

    if let Some(rest) = normalized.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            let frontmatter = &rest[..end];
            let after = &rest[end + 4..];
            body = after.trim_start_matches('\n').to_string();
            if let Ok(serde_yaml::Value::Mapping(map)) =
                serde_yaml::from_str::<serde_yaml::Value>(frontmatter)
            {
                if let Some(v) = map.get(serde_yaml::Value::String("title".into())) {
                    if let Some(s) = v.as_str() {
                        title = s.trim().to_string();
                    }
                }
                if let Some(v) = map.get(serde_yaml::Value::String("tags".into())) {
                    match v {
                        serde_yaml::Value::Sequence(seq) => {
                            let items: Vec<String> = seq
                                .iter()
                                .filter_map(|item| item.as_str())
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            tags = items.join(",");
                        }
                        serde_yaml::Value::String(s) => tags = s.trim().to_string(),
                        _ => {}
                    }
                }
                if let Some(v) = map.get(serde_yaml::Value::String("summary".into())) {
                    if let Some(s) = v.as_str() {
                        summary = s.trim().to_string();
                    }
                }
            }
        }
    }

    if title.is_empty() {
        for line in body.lines() {
            if line.trim_start().starts_with("# ") {
                title = clean_heading(line);
                break;
            }
        }
    }
    if title.is_empty() {
        title = fallback_title.to_string();
    }
    if summary.is_empty() {
        for line in body.lines() {
            let t = line.trim();
            if !t.is_empty() && !t.starts_with('#') && !t.starts_with("<!--") {
                summary = truncate_chars(t.trim_start_matches(['-', '*', '>']).trim(), 120);
                break;
            }
        }
    }

    ParsedMarkdown {
        title,
        tags,
        summary,
        body,
    }
}

fn collect_markdown_files(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_markdown_files(&path, base, out);
        } else if path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("md"))
            .unwrap_or(false)
        {
            if let Ok(rel) = path.strip_prefix(base) {
                let rel = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((rel, path));
            }
        }
    }
}

fn file_updated_at(path: &Path) -> String {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| {
            let dt: DateTime<Local> = t.into();
            dt.format("%Y-%m-%d %H:%M:%S").to_string()
        })
        .unwrap_or_else(|_| db::now_string())
}

fn upsert_document_raw(
    conn: &Connection,
    doc_type: &str,
    rel_path: &str,
    path: &Path,
    raw: &str,
) -> Result<(), String> {
    let fallback = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "未命名".to_string());
    let parsed = parse_markdown(raw, &fallback);
    let updated_at = file_updated_at(path);
    db::upsert_document(
        conn,
        doc_type,
        rel_path,
        &parsed.title,
        &parsed.tags,
        &parsed.summary,
        &parsed.body,
        &updated_at,
    )?;
    crate::knowledge::describe_source(conn, rel_path, raw)
}

fn upsert_document_file(
    conn: &Connection,
    doc_type: &str,
    rel_path: &str,
    path: &Path,
) -> Result<(), String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("读取文档失败: {e}"))?;
    upsert_document_raw(conn, doc_type, rel_path, path, &raw)
}

fn with_savepoint<T, F>(conn: &Connection, name: &str, work: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    conn.execute_batch(&format!("SAVEPOINT {name};"))
        .map_err(|e| format!("开启索引事务失败: {e}"))?;
    match work() {
        Ok(value) => {
            conn.execute_batch(&format!("RELEASE SAVEPOINT {name};"))
                .map_err(|e| format!("提交索引事务失败: {e}"))?;
            Ok(value)
        }
        Err(err) => {
            let _ = conn.execute_batch(&format!(
                "ROLLBACK TO SAVEPOINT {name}; RELEASE SAVEPOINT {name};"
            ));
            Err(err)
        }
    }
}

/// 扫描知识库与会议目录，将新增或修改的 Markdown 增量同步进 SQLite，返回本次新增的文档
pub fn sync_documents(conn: &Connection, root: &Path) -> Result<Vec<Document>, String> {
    sync_documents_inner(conn, root, false)
}

/// 强制全量重扫知识库与会议目录（用于用户手动点击「同步」时重建索引）
pub fn sync_documents_force(conn: &Connection, root: &Path) -> Result<Vec<Document>, String> {
    sync_documents_inner(conn, root, true)
}

fn sync_documents_inner(
    conn: &Connection,
    root: &Path,
    force: bool,
) -> Result<Vec<Document>, String> {
    with_savepoint(conn, "ws_sync_docs", || {
        let existing_mtimes = db::all_document_mtimes(conn)?;
        let mut seen: HashSet<String> = HashSet::new();
        let mut added: Vec<Document> = Vec::new();

        let directories = [
            ("knowledge", "data/knowledge"),
            ("meeting", "data/meetings"),
        ];
        for (doc_type, folder) in directories {
            let base = root.join(folder);
            let _ = fs::create_dir_all(&base);
            let mut files = Vec::new();
            collect_markdown_files(&base, &base, &mut files);
            for (relative, path) in files {
                let rel_path = format!(
                    "{}/{}",
                    if doc_type == "knowledge" {
                        "knowledge"
                    } else {
                        "meetings"
                    },
                    relative
                );
                if !seen.insert(rel_path.clone()) {
                    continue;
                }
                let existed = existing_mtimes.get(&rel_path);
                if !force {
                    if let Some(prev_updated_at) = existed {
                        if !prev_updated_at.is_empty() && file_updated_at(&path) == *prev_updated_at
                        {
                            continue;
                        }
                    }
                }
                let Ok(raw) = fs::read_to_string(&path) else {
                    continue;
                };
                upsert_document_raw(conn, doc_type, &rel_path, &path, &raw)?;
                if existed.is_none() {
                    if let Some(doc) = db::get_document_by_rel(conn, &rel_path)? {
                        added.push(doc);
                    }
                }
            }
        }

        for old in existing_mtimes.keys() {
            if !seen.contains(old) {
                db::delete_document_by_rel(conn, old)?;
            }
        }
        Ok(added)
    })
}

/// 仅对指定相对路径（`knowledge/...` 或 `meetings/...`）做增量建索引，避免批量导入时全量重扫与逐篇提交
pub fn sync_specific_documents(
    conn: &Connection,
    root: &Path,
    rel_paths: &[String],
) -> Result<Vec<Document>, String> {
    if rel_paths.is_empty() {
        return Ok(Vec::new());
    }
    with_savepoint(conn, "ws_sync_specific_docs", || {
        let mut seen = HashSet::new();
        let mut docs = Vec::new();
        for raw_rel in rel_paths {
            let rel = raw_rel.trim().replace('\\', "/");
            if rel.is_empty() || !seen.insert(rel.clone()) {
                continue;
            }
            let doc_type = if rel.starts_with("meetings/") {
                "meeting"
            } else if rel.starts_with("knowledge/") {
                "knowledge"
            } else {
                continue;
            };
            let path = resolve_doc_path(root, &rel)?;
            upsert_document_file(conn, doc_type, &rel, &path)?;
            if let Some(doc) = db::get_document_by_rel(conn, &rel)? {
                docs.push(doc);
            }
        }
        Ok(docs)
    })
}

pub fn resolve_doc_path(root: &Path, rel_path: &str) -> Result<PathBuf, String> {
    let rel = rel_path.trim().replace('\\', "/");
    if rel.is_empty() {
        return Err("文档路径为空".to_string());
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err("非法文档路径".to_string());
    }
    if parts.len() < 2 {
        return Err("文档路径必须位于知识库或会议目录下".to_string());
    }
    let folder = match parts[0] {
        "knowledge" => "data/knowledge",
        "meetings" => "data/meetings",
        _ => return Err("只允许访问知识库或会议目录".to_string()),
    };
    if !rel.to_ascii_lowercase().ends_with(".md") {
        return Err("只允许读取 Markdown 文档".to_string());
    }

    let base = root.join(folder);
    let mut full = base.clone();
    for part in parts.iter().skip(1) {
        full.push(*part);
    }
    if !full.exists() {
        return Err(format!("文档不存在: {rel}"));
    }
    let canon_base = base
        .canonicalize()
        .map_err(|e| format!("知识库目录不可用: {e}"))?;
    let canon = full
        .canonicalize()
        .map_err(|e| format!("文档不可用: {e}"))?;
    if !canon.starts_with(&canon_base) {
        return Err("检测到越权路径访问，已拒绝".to_string());
    }
    Ok(canon)
}

pub fn read_document(root: &Path, rel_path: &str) -> Result<String, String> {
    let path = resolve_doc_path(root, rel_path)?;
    fs::read_to_string(&path).map_err(|e| format!("读取文档失败: {e}"))
}

pub(crate) fn sanitize_file_stem(title: &str) -> String {
    let mut out = String::new();
    for ch in title.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => continue,
            ' ' | '\t' => out.push('-'),
            _ => out.push(ch),
        }
    }
    let trimmed = out.trim_matches(|c: char| c == '-' || c == '.').trim();
    let result: String = trimmed.chars().take(60).collect();
    if result.is_empty() {
        "untitled".to_string()
    } else {
        result
    }
}

fn yaml_frontmatter(title: &str, tags: &[String]) -> String {
    let mut map = serde_yaml::Mapping::new();
    map.insert(
        serde_yaml::Value::String("title".into()),
        serde_yaml::Value::String(title.to_string()),
    );
    if !tags.is_empty() {
        let seq = tags
            .iter()
            .map(|t| serde_yaml::Value::String(t.clone()))
            .collect::<Vec<_>>();
        map.insert(
            serde_yaml::Value::String("tags".into()),
            serde_yaml::Value::Sequence(seq),
        );
    }
    map.insert(
        serde_yaml::Value::String("summary".into()),
        serde_yaml::Value::String(String::new()),
    );
    serde_yaml::to_string(&map).unwrap_or_default()
}

pub fn create_document(
    root: &Path,
    doc_type: &str,
    title: &str,
    tags: &[String],
) -> Result<String, String> {
    let (folder, prefix) = match doc_type {
        "knowledge" => ("data/knowledge", "knowledge"),
        "meeting" => ("data/meetings", "meetings"),
        _ => return Err("文档类型必须是 knowledge 或 meeting".to_string()),
    };
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return Err("标题不能为空".to_string());
    }
    let dir = root.join(folder);
    fs::create_dir_all(&dir).map_err(|e| format!("创建文档目录失败: {e}"))?;

    let stem = sanitize_file_stem(clean_title);
    let mut name = format!("{stem}.md");
    let mut index = 2;
    while dir.join(&name).exists() {
        name = format!("{stem}-{index}.md");
        index += 1;
    }
    let content = format!(
        "---\n{}---\n\n# {}\n\n",
        yaml_frontmatter(clean_title, tags),
        clean_title
    );
    fs::write(dir.join(&name), content).map_err(|e| format!("写入文档失败: {e}"))?;
    Ok(format!("{prefix}/{name}"))
}

pub fn save_document(root: &Path, rel_path: &str, content: &str) -> Result<(), String> {
    let path = resolve_doc_path(root, rel_path)?;
    fs::write(&path, content).map_err(|e| format!("保存文档失败: {e}"))?;
    Ok(())
}

pub fn delete_document(root: &Path, rel_path: &str) -> Result<(), String> {
    let path = resolve_doc_path(root, rel_path)?;
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document.md".to_string());
    move_to_trash(root, &path, &name)?;
    Ok(())
}

/// 重命名文档：修改 Markdown 文件名，并在正文 frontmatter 中同步 `title`。
/// 标题没变化时只改文件名；新文件名冲突时自动追加序号，绝不覆盖已有文档。
pub fn rename_document(root: &Path, rel_path: &str, new_title: &str) -> Result<String, String> {
    let clean_title = new_title.trim();
    if clean_title.is_empty() {
        return Err("标题不能为空".to_string());
    }
    let path = resolve_doc_path(root, rel_path)?;
    let prefix = rel_path.split('/').next().unwrap_or("knowledge");
    let folder = if prefix == "meetings" {
        "data/meetings"
    } else {
        "data/knowledge"
    };
    let dir = root.join(folder);

    let stem = sanitize_file_stem(clean_title);
    let target = dir.join(format!("{stem}.md"));
    // 同名文件就是自己时不算冲突
    let same_file = target.canonicalize().map(|t| t == path).unwrap_or(false);

    let mut final_path = target.clone();
    if !same_file {
        if final_path.exists() {
            let mut index = 2;
            loop {
                let candidate = dir.join(format!("{stem}-{index}.md"));
                if !candidate.exists() {
                    final_path = candidate;
                    break;
                }
                index += 1;
            }
        }
        // 先建目标再删源，失败时源文件保持完好
        fs::copy(&path, &final_path).map_err(|e| format!("重命名文档失败: {e}"))?;
        fs::remove_file(&path).map_err(|e| format!("删除旧文档失败: {e}"))?;
    }

    // 同步 frontmatter 中的 title，正文预览与列表都依赖它
    if same_file || final_path.exists() {
        if let Ok(raw) = fs::read_to_string(&final_path) {
            if let Some(updated) = replace_frontmatter_title(&raw, clean_title) {
                if updated != raw {
                    fs::write(&final_path, updated)
                        .map_err(|e| format!("更新文档标题失败: {e}"))?;
                }
            }
        }
    }

    let file_name = final_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .ok_or_else(|| "重命名后文件名无效".to_string())?;
    Ok(format!("{prefix}/{file_name}"))
}

/// 只替换 frontmatter 里的 title 行，其余内容（含用户手写的其它字段）原样保留
fn replace_frontmatter_title(raw: &str, title: &str) -> Option<String> {
    let normalized = raw.replace("\r\n", "\n");
    if !normalized.starts_with("---\n") {
        return None;
    }
    let rest = &normalized[4..];
    let end = rest.find("\n---")?;
    let (fields, tail) = rest.split_at(end);
    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in fields.lines() {
        if line.trim_start().starts_with("title:") {
            let yaml_title = serde_yaml::Value::String(title.to_string());
            let rendered = serde_yaml::to_string(&yaml_title).unwrap_or_default();
            lines.push(format!("title: {}", rendered.trim()));
            replaced = true;
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced {
        let yaml_title = serde_yaml::Value::String(title.to_string());
        let rendered = serde_yaml::to_string(&yaml_title).unwrap_or_default();
        lines.insert(0, format!("title: {}", rendered.trim()));
    }
    Some(format!("---\n{}\n{}", lines.join("\n"), &tail[1..]))
}

/// 更新文档的标签（覆盖 frontmatter 的 tags 字段），正文保持不变
pub fn update_document_tags(root: &Path, rel_path: &str, tags: &[String]) -> Result<(), String> {
    let path = resolve_doc_path(root, rel_path)?;
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取文档失败: {e}"))?;
    let normalized = raw.replace("\r\n", "\n");
    if !normalized.starts_with("---\n") {
        return Err("文档缺少 YAML Frontmatter，无法写入标签".to_string());
    }
    let rest = &normalized[4..];
    let end = rest
        .find("\n---")
        .ok_or_else(|| "文档 YAML Frontmatter 未闭合".to_string())?;
    let (fields, tail) = rest.split_at(end);
    let mut lines: Vec<String> = Vec::new();
    // 标签块可能写成 `tags: [a, b]` 单行，也可能写成多行列表，逐行扫描整块跳过
    let mut skipping_block = false;
    for line in fields.lines() {
        let trimmed = line.trim_start();
        if skipping_block {
            if trimmed.starts_with("- ") || line.starts_with("  ") || line.starts_with('\t') {
                continue;
            }
            skipping_block = false;
        }
        if trimmed.starts_with("tags:") {
            skipping_block = true;
            continue;
        }
        lines.push(line.to_string());
    }
    if !tags.is_empty() {
        let seq = tags
            .iter()
            .map(|t| serde_yaml::Value::String(t.clone()))
            .collect::<Vec<_>>();
        let rendered = serde_yaml::to_string(&serde_yaml::Value::Sequence(seq)).unwrap_or_default();
        lines.push("tags:".to_string());
        for item in rendered.lines() {
            if !item.trim().is_empty() {
                lines.push(item.to_string());
            }
        }
    }
    let updated = format!("---\n{}\n{}", lines.join("\n"), &tail[1..]);
    fs::write(&path, updated).map_err(|e| format!("保存文档标签失败: {e}"))?;
    Ok(())
}

pub fn trash_root(root: &Path) -> PathBuf {
    root.join("trash")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashItem {
    pub name: String,
    pub size: u64,
    pub modified_at: String,
    pub is_dir: bool,
}

const TRASH_INDEX: &str = "index.jsonl";

/// 列出回收站条目（不含索引文件），按名称倒序，最新的排在前面
pub fn list_trash(root: &Path) -> Result<Vec<TrashItem>, String> {
    let dir = trash_root(root);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(&dir).map_err(|e| format!("读取回收站失败: {e}"))?;
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == TRASH_INDEX || name.starts_with('.') {
            continue;
        }
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = if is_dir {
            dir_size(&entry.path())
        } else {
            meta.as_ref().map(|m| m.len()).unwrap_or(0)
        };
        let modified_at = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .map(|t| {
                let dt: DateTime<Local> = t.into();
                dt.format("%Y-%m-%d %H:%M:%S").to_string()
            })
            .unwrap_or_default();
        items.push(TrashItem {
            name,
            size,
            modified_at,
            is_dir,
        });
    }
    items.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(items)
}

fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let p = entry.path();
            if p.is_dir() {
                dir_size(&p)
            } else {
                entry.metadata().map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

/// 根据 index.jsonl 记录把条目恢复到原始位置
pub fn restore_trash_item(root: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err("非法回收站条目".to_string());
    }
    let dir = trash_root(root);
    let source = dir.join(name);
    if !source.exists() {
        return Err(format!("回收站条目不存在: {name}"));
    }
    let raw = fs::read_to_string(dir.join(TRASH_INDEX)).unwrap_or_default();
    let mut original: Option<PathBuf> = None;
    for line in raw.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let to = value.get("to").and_then(|v| v.as_str()).unwrap_or_default();
        if Path::new(to) == source {
            if let Some(from) = value.get("from").and_then(|v| v.as_str()) {
                original = Some(PathBuf::from(from));
            }
        }
    }
    let Some(dest) = original else {
        return Err("找不到该条目的原始位置记录，无法自动恢复".to_string());
    };
    if dest.exists() {
        return Err(format!("原位置已存在同名文件，未覆盖: {}", dest.display()));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建原目录失败: {e}"))?;
    }
    fs::rename(&source, &dest).map_err(|e| format!("恢复条目失败: {e}"))?;
    Ok(dest)
}

/// 清空回收站，返回删除的条目数量
pub fn empty_trash(root: &Path) -> Result<usize, String> {
    let dir = trash_root(root);
    if !dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    let entries = fs::read_dir(&dir).map_err(|e| format!("读取回收站失败: {e}"))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == TRASH_INDEX {
            continue;
        }
        let path = entry.path();
        let result = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if result.is_ok() {
            removed += 1;
        }
    }
    let _ = fs::write(dir.join(TRASH_INDEX), "");
    Ok(removed)
}

/// 把文件或目录移入工作区回收站，并追加索引，返回回收站中的路径
pub fn move_to_trash(root: &Path, source: &Path, label: &str) -> Result<PathBuf, String> {
    let dir = trash_root(root);
    fs::create_dir_all(&dir).map_err(|e| format!("创建回收站目录失败: {e}"))?;
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let base = if label.trim().is_empty() {
        source
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "item".to_string())
    } else {
        label.trim().to_string()
    };
    let mut dest = dir.join(format!("{stamp}-{base}"));
    let mut index = 2;
    while dest.exists() {
        dest = dir.join(format!("{stamp}-{base}-{index}"));
        index += 1;
    }
    fs::rename(source, &dest).map_err(|e| {
        format!(
            "移入回收站失败（{} -> {}）: {e}",
            source.display(),
            dest.display()
        )
    })?;

    let escape = |v: &str| v.replace('\\', "\\\\").replace('"', "\\\"");
    let line = format!(
        "{{\"at\":\"{}\",\"from\":\"{}\",\"to\":\"{}\"}}\n",
        db::now_string(),
        escape(&source.to_string_lossy()),
        escape(&dest.to_string_lossy())
    );
    use std::io::Write;
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("index.jsonl"))
    {
        let _ = file.write_all(line.as_bytes());
    }
    Ok(dest)
}

pub fn extract_todos(text: &str) -> Vec<TodoItem> {
    let normalized = text.replace("\r\n", "\n");
    let body = if let Some(rest) = normalized.strip_prefix("---\n") {
        match rest.find("\n---") {
            Some(end) => rest[end + 4..].to_string(),
            None => normalized.clone(),
        }
    } else {
        normalized.clone()
    };

    let mut items = Vec::new();
    for (idx, line) in body.lines().enumerate() {
        let trimmed = line.trim_start();
        let stripped = if let Some(rest) = trimmed.strip_prefix("- [ ]") {
            Some(rest)
        } else {
            trimmed.strip_prefix("* [ ]")
        };
        if let Some(rest) = stripped {
            let text = rest.trim().to_string();
            if !text.is_empty() {
                items.push(TodoItem {
                    text,
                    line: idx + 1,
                });
            }
        }
    }
    items
}
