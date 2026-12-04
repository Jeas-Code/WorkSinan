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
            if let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(frontmatter) {
                if let serde_yaml::Value::Mapping(map) = value {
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
                summary = truncate_chars(
                    t.trim_start_matches(|c: char| c == '-' || c == '*' || c == '>')
                        .trim(),
                    120,
                );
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

/// 扫描知识库与会议目录，将 Markdown 同步进 SQLite，返回本次新增的文档
pub fn sync_documents(conn: &Connection, root: &Path) -> Result<Vec<Document>, String> {
    let existing: HashSet<String> = db::all_document_rel_paths(conn)?.into_iter().collect();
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
            let rel_path = format!("{}/{}", if doc_type == "knowledge" { "knowledge" } else { "meetings" }, relative);
            if !seen.insert(rel_path.clone()) {
                continue;
            }
            let raw = match fs::read_to_string(&path) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let fallback = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "未命名".to_string());
            let parsed = parse_markdown(&raw, &fallback);
            let updated_at = fs::metadata(&path)
                .and_then(|m| m.modified())
                .map(|t| {
                    let dt: DateTime<Local> = t.into();
                    dt.format("%Y-%m-%d %H:%M:%S").to_string()
                })
                .unwrap_or_else(|_| db::now_string());
            db::upsert_document(
                conn,
                doc_type,
                &rel_path,
                &parsed.title,
                &parsed.tags,
                &parsed.summary,
                &updated_at,
            )?;
            if !existing.contains(&rel_path) {
                if let Some(doc) = db::get_document_by_rel(conn, &rel_path)? {
                    added.push(doc);
                }
            }
        }
    }

    for old in existing {
        if !seen.contains(&old) {
            db::delete_document_by_rel(conn, &old)?;
        }
    }
    Ok(added)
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
    let canon = full.canonicalize().map_err(|e| format!("文档不可用: {e}"))?;
    if !canon.starts_with(&canon_base) {
        return Err("检测到越权路径访问，已拒绝".to_string());
    }
    Ok(canon)
}

pub fn read_document(root: &Path, rel_path: &str) -> Result<String, String> {
    let path = resolve_doc_path(root, rel_path)?;
    fs::read_to_string(&path).map_err(|e| format!("读取文档失败: {e}"))
}

fn sanitize_file_stem(title: &str) -> String {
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
    fs::remove_file(&path).map_err(|e| format!("删除文档失败: {e}"))?;
    Ok(())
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
