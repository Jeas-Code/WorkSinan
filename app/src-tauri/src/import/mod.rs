//! 批量导入本地文档：把 md / txt / csv / Word(.docx) / Excel(.xlsx) / PDF(.pdf) 转成 Markdown
//! 落到知识库或会议目录，再复用 `workspace::sync_documents` 建立索引。
//!
//! 旧版二进制格式（.doc / .xls）不是 zip 容器，无法在不引入重型解析器的情况下
//! 可靠提取文本，这里明确跳过并给出可执行的建议，避免悄悄丢内容。

mod csv;
mod docx;
mod pdf;
mod xlsx;
mod zip;

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::Serialize;

use crate::db::{self, Document};
use crate::workspace;

pub use docx::docx_xml_to_text;

use self::csv::csv_to_markdown;
use self::docx::{collapse_blank_lines, docx_to_markdown};
use self::pdf::pdf_to_markdown;
use self::xlsx::xlsx_to_markdown;

/// 单个文档类文件最大处理体积（20 MB）
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// 媒体 / 压缩包类文件最大处理体积（200 MB）
const MAX_MEDIA_FILE_BYTES: u64 = 200 * 1024 * 1024;
/// 单次导入最多处理的文件数
const MAX_FILES: usize = 300;
/// 目录递归最大层数
const MAX_DEPTH: usize = 8;
/// 单个文档转换后的最大字符数，超出部分截断并标注
const MAX_CHARS: usize = 400_000;
/// 压缩包内最多展开抽取正文的文件条目数
const MAX_ZIP_EXTRACT_FILES: usize = 20;
/// 压缩包内正文抽取总字符上限
const MAX_ZIP_EXTRACT_CHARS: usize = 120_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedFile {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    /// 实际扫描到的受支持文件数
    pub scanned: usize,
    pub imported: Vec<Document>,
    pub skipped: Vec<SkippedFile>,
    /// 目标目录（knowledge / meetings 的绝对路径），便于界面提示
    pub target_dir: String,
}

fn folder_for(doc_type: &str) -> Result<(&'static str, &'static str), String> {
    match doc_type {
        "knowledge" => Ok(("data/knowledge", "knowledge")),
        "meeting" => Ok(("data/meetings", "meetings")),
        _ => Err("文档类型必须是 knowledge 或 meeting".to_string()),
    }
}

fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "ico"
    )
}

fn is_video_ext(ext: &str) -> bool {
    matches!(ext, "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v")
}

fn is_audio_ext(ext: &str) -> bool {
    matches!(ext, "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg")
}

fn is_structured_text_ext(ext: &str) -> bool {
    matches!(
        ext,
        "json" | "jsonl" | "yaml" | "yml" | "toml" | "xml" | "html" | "htm" | "log" | "sql" | "tsv"
    )
}

fn supported_ext(ext: &str) -> bool {
    matches!(
        ext,
        "md" | "markdown"
            | "txt"
            | "csv"
            | "docx"
            | "xlsx"
            | "pptx"
            | "pdf"
            | "zip"
            | "doc"
            | "xls"
            | "ppt"
    ) || is_image_ext(ext)
        || is_video_ext(ext)
        || is_audio_ext(ext)
        || is_structured_text_ext(ext)
}

pub(crate) fn skip_dir_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        ".git"
            | ".svn"
            | "node_modules"
            | "target"
            | "__pycache__"
            | ".idea"
            | ".vscode"
            | "trash"
            | "dist"
    ) || name.starts_with('.')
}

fn collect_from_dir(
    dir: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    skipped: &mut Vec<SkippedFile>,
) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        skipped.push(SkippedFile {
            path: dir.to_string_lossy().to_string(),
            reason: "目录不可读".to_string(),
        });
        return;
    };
    let mut items: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    items.sort();
    for path in items {
        if out.len() >= MAX_FILES {
            skipped.push(SkippedFile {
                path: dir.to_string_lossy().to_string(),
                reason: format!("单次最多导入 {MAX_FILES} 个文件，其余已跳过"),
            });
            return;
        }
        if path.is_dir() {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if skip_dir_name(&name) {
                continue;
            }
            collect_from_dir(&path, depth + 1, out, skipped);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// 把用户选中的文件 / 目录展开成待处理文件清单
fn collect_files(paths: &[String]) -> (Vec<PathBuf>, Vec<SkippedFile>) {
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    for raw in paths {
        let text = raw.trim();
        if text.is_empty() {
            continue;
        }
        let path = PathBuf::from(text);
        if path.is_dir() {
            collect_from_dir(&path, 0, &mut files, &mut skipped);
        } else if path.is_file() {
            files.push(path);
        } else {
            skipped.push(SkippedFile {
                path: text.to_string(),
                reason: "路径不存在".to_string(),
            });
        }
    }
    (files, skipped)
}

fn truncate_body(body: &str) -> String {
    if body.chars().count() <= MAX_CHARS {
        return body.to_string();
    }
    let mut out: String = body.chars().take(MAX_CHARS).collect();
    out.push_str("\n\n> 内容过大，导入时已截断，完整内容请查看原始文件。\n");
    out
}

struct Converted {
    title: String,
    tags: Vec<String>,
    summary: String,
    body: String,
    asset_rel_path: Option<String>,
}

fn format_byte_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// 将原始媒体 / 压缩包 / 演示文稿复制到工作区 `data/assets/<doc_type>/` 下，返回相对 `data/` 的路径
pub(crate) fn copy_asset_to_workspace(
    root: &Path,
    doc_type: &str,
    source_path: &Path,
) -> Result<String, String> {
    let sub = if doc_type == "meeting" {
        "meetings"
    } else {
        "knowledge"
    };
    let target_dir = root.join("data").join("assets").join(sub);
    fs::create_dir_all(&target_dir).map_err(|e| format!("创建资源目录失败: {e}"))?;
    let raw_name = source_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "asset".to_string());
    let clean = crate::attachments::sanitize_file_name(&raw_name);
    let dest = unique_asset_file(&target_dir, &clean);
    fs::copy(source_path, &dest).map_err(|e| format!("复制资源文件失败: {e}"))?;
    let file_name = dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or(clean);
    Ok(format!("assets/{sub}/{file_name}"))
}

fn unique_asset_file(dir: &Path, name: &str) -> PathBuf {
    if !dir.join(name).exists() {
        return dir.join(name);
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "asset".to_string());
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    for idx in 2..10_000 {
        let candidate = if ext.is_empty() {
            format!("{stem}-{idx}")
        } else {
            format!("{stem}-{idx}.{ext}")
        };
        if !dir.join(&candidate).exists() {
            return dir.join(candidate);
        }
    }
    dir.join(name)
}

/// 提取 PowerPoint (.pptx) 每页幻灯片正文（复用 zip 与 XML 文本解析）
pub(crate) fn pptx_to_markdown(bytes: &[u8]) -> Result<String, String> {
    let entries = zip::read_zip_entries(bytes)?;
    let mut slides: Vec<(usize, &zip::ZipEntry)> = Vec::new();
    for entry in &entries {
        if let Some(rest) = entry.name.strip_prefix("ppt/slides/slide") {
            if let Some(num_str) = rest.strip_suffix(".xml") {
                if let Ok(num) = num_str.parse::<usize>() {
                    slides.push((num, entry));
                }
            }
        }
    }
    slides.sort_by_key(|(num, _)| *num);
    if slides.is_empty() {
        return Err("PPTX 中未找到幻灯片内容".to_string());
    }
    let mut sections = Vec::new();
    for (num, entry) in slides {
        if let Ok(data) = zip::read_zip_entry(bytes, entry) {
            let xml = String::from_utf8_lossy(&data);
            let text = docx_xml_to_text(&xml);
            let cleaned = collapse_blank_lines(&text);
            if !cleaned.trim().is_empty() {
                sections.push(format!("## 第 {num} 页\n\n{}", cleaned.trim()));
            }
        }
    }
    if sections.is_empty() {
        Ok("（PPTX 幻灯片未包含可提取的纯文本，可能主要为图片内容）".to_string())
    } else {
        Ok(sections.join("\n\n"))
    }
}

/// 解析 ZIP 压缩包：生成文件清单并自动抽取其中可读文档正文，支持全文检索
pub(crate) fn zip_to_markdown(
    bytes: &[u8],
    asset_rel_path: Option<&str>,
) -> Result<String, String> {
    let entries = zip::read_zip_entries(bytes)?;
    let file_entries: Vec<&zip::ZipEntry> = entries
        .iter()
        .filter(|e| {
            !e.name.ends_with('/')
                && !e.name.starts_with("__MACOSX/")
                && !e.name.contains("/.DS_Store")
        })
        .collect();

    let mut out = String::new();
    if let Some(rel) = asset_rel_path {
        out.push_str(&format!("[打开原压缩包](worksinan-asset://{rel})\n\n"));
    }
    out.push_str(&format!(
        "共包含 **{}** 个文件条目：\n\n| 文件路径 | 压缩体积 |\n| --- | --- |\n",
        file_entries.len()
    ));
    for entry in file_entries.iter().take(100) {
        let safe_name = entry.name.replace('|', "\\|");
        out.push_str(&format!(
            "| `{safe_name}` | {} |\n",
            format_byte_size(entry.compressed_size as u64)
        ));
    }
    if file_entries.len() > 100 {
        out.push_str(&format!(
            "\n> 清单共 {} 项，仅展示前 100 项。\n",
            file_entries.len()
        ));
    }

    let mut extracted_files = 0usize;
    let mut extracted_chars = 0usize;
    let mut contents = Vec::new();
    for entry in file_entries {
        if extracted_files >= MAX_ZIP_EXTRACT_FILES || extracted_chars >= MAX_ZIP_EXTRACT_CHARS {
            break;
        }
        if entry.compressed_size > 10 * 1024 * 1024 {
            continue;
        }
        let ext = Path::new(&entry.name)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let extracted = match ext.as_str() {
            "md" | "markdown" | "txt" | "log" | "json" | "jsonl" | "yaml" | "yml" | "toml"
            | "xml" | "sql" | "tsv" => zip::read_zip_entry(bytes, entry)
                .ok()
                .map(|b| collapse_blank_lines(&String::from_utf8_lossy(&b))),
            "csv" => zip::read_zip_entry(bytes, entry)
                .ok()
                .map(|b| csv_to_markdown(&String::from_utf8_lossy(&b))),
            "docx" => zip::read_zip_entry(bytes, entry)
                .ok()
                .and_then(|b| docx_to_markdown(&b).ok()),
            "xlsx" => zip::read_zip_entry(bytes, entry)
                .ok()
                .and_then(|b| xlsx_to_markdown(&b).ok()),
            "pptx" => zip::read_zip_entry(bytes, entry)
                .ok()
                .and_then(|b| pptx_to_markdown(&b).ok()),
            "pdf" => zip::read_zip_entry(bytes, entry)
                .ok()
                .and_then(|b| pdf_to_markdown(&b).ok()),
            _ => None,
        };
        if let Some(text) = extracted {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let remain = MAX_ZIP_EXTRACT_CHARS.saturating_sub(extracted_chars);
            let take = remain.min(10_000);
            let clipped: String = trimmed.chars().take(take).collect();
            extracted_chars += clipped.chars().count();
            extracted_files += 1;
            contents.push(format!("### {}\n\n{clipped}", entry.name));
        }
    }

    if !contents.is_empty() {
        out.push_str("\n## 压缩包内可读文档摘录\n\n");
        out.push_str(&contents.join("\n\n"));
    }
    Ok(out)
}

fn convert_file(root: &Path, doc_type: &str, path: &Path) -> Result<Converted, String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let fallback = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "导入的文档".to_string());
    let meta = fs::metadata(path).map_err(|e| format!("读取文件信息失败: {e}"))?;
    let size_limit = if is_image_ext(&ext)
        || is_video_ext(&ext)
        || is_audio_ext(&ext)
        || ext == "zip"
        || ext == "pptx"
    {
        MAX_MEDIA_FILE_BYTES
    } else {
        MAX_FILE_BYTES
    };
    if meta.len() > size_limit {
        return Err(format!(
            "文件超过 {} MB，暂不支持导入",
            size_limit / 1024 / 1024
        ));
    }
    if is_image_ext(&ext) {
        let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
        let size_text = format_byte_size(meta.len());
        let body = format!(
            "![{fallback}](worksinan-asset://{asset_rel})\n\n- 文件类型：图片（`.{ext}`）\n- 文件大小：{size_text}\n- 工作区资源路径：`data/{asset_rel}`\n"
        );
        return Ok(Converted {
            title: fallback.clone(),
            tags: vec!["图片".to_string()],
            summary: format!("图片资源（.{ext} · {size_text}）"),
            body,
            asset_rel_path: Some(asset_rel),
        });
    }
    if is_video_ext(&ext) {
        let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
        let size_text = format_byte_size(meta.len());
        let body = format!(
            "[点击播放视频：{fallback}](worksinan-asset://{asset_rel})\n\n- 文件类型：视频（`.{ext}`）\n- 文件大小：{size_text}\n- 工作区资源路径：`data/{asset_rel}`\n"
        );
        return Ok(Converted {
            title: fallback.clone(),
            tags: vec!["视频".to_string()],
            summary: format!("视频资源（.{ext} · {size_text}）"),
            body,
            asset_rel_path: Some(asset_rel),
        });
    }
    if is_audio_ext(&ext) {
        let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
        let size_text = format_byte_size(meta.len());
        let body = format!(
            "[点击播放音频：{fallback}](worksinan-asset://{asset_rel})\n\n- 文件类型：音频（`.{ext}`）\n- 文件大小：{size_text}\n- 工作区资源路径：`data/{asset_rel}`\n"
        );
        return Ok(Converted {
            title: fallback.clone(),
            tags: vec!["音频".to_string()],
            summary: format!("音频资源（.{ext} · {size_text}）"),
            body,
            asset_rel_path: Some(asset_rel),
        });
    }
    if is_structured_text_ext(&ext) {
        let raw = read_text(path)?;
        let body = if ext == "tsv" {
            csv_to_markdown(&raw.replace('\t', ","))
        } else {
            format!("```{ext}\n{}\n```", raw.trim())
        };
        return Ok(Converted {
            title: fallback.clone(),
            tags: vec![ext.to_uppercase()],
            summary: format!(
                "{} 文件（{}）",
                ext.to_uppercase(),
                format_byte_size(meta.len())
            ),
            body: truncate_body(&body),
            asset_rel_path: None,
        });
    }
    match ext.as_str() {
        "md" | "markdown" => {
            let raw = read_text(path)?;
            let parsed = workspace::parse_markdown(&raw, &fallback);
            let tags = parsed
                .tags
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>();
            Ok(Converted {
                title: parsed.title,
                tags,
                summary: parsed.summary,
                body: truncate_body(&parsed.body),
                asset_rel_path: None,
            })
        }
        "txt" => {
            let raw = read_text(path)?;
            let body = collapse_blank_lines(&raw);
            Ok(Converted {
                title: fallback.clone(),
                tags: Vec::new(),
                summary: summary_of(&body),
                body: truncate_body(&body),
                asset_rel_path: None,
            })
        }
        "csv" => {
            let raw = read_text(path)?;
            let table = csv_to_markdown(&raw);
            Ok(Converted {
                title: fallback.clone(),
                tags: Vec::new(),
                summary: summary_of(&table),
                body: truncate_body(&table),
                asset_rel_path: None,
            })
        }
        "docx" => {
            let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
            let body = docx_to_markdown(&bytes)?;
            Ok(Converted {
                title: fallback.clone(),
                tags: Vec::new(),
                summary: summary_of(&body),
                body: truncate_body(&body),
                asset_rel_path: None,
            })
        }
        "xlsx" => {
            let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
            let body = xlsx_to_markdown(&bytes)?;
            Ok(Converted {
                title: fallback.clone(),
                tags: Vec::new(),
                summary: summary_of(&body),
                body: truncate_body(&body),
                asset_rel_path: None,
            })
        }
        "pptx" => {
            let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
            let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
            let slides_md = pptx_to_markdown(&bytes)?;
            let body = format!("[打开原 PPTX 文件](worksinan-asset://{asset_rel})\n\n{slides_md}");
            Ok(Converted {
                title: fallback.clone(),
                tags: vec!["PPT".to_string()],
                summary: summary_of(&slides_md),
                body: truncate_body(&body),
                asset_rel_path: Some(asset_rel),
            })
        }
        "pdf" => {
            let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
            let body = pdf_to_markdown(&bytes)?;
            Ok(Converted {
                title: fallback.clone(),
                tags: Vec::new(),
                summary: summary_of(&body),
                body: truncate_body(&body),
                asset_rel_path: None,
            })
        }
        "zip" => {
            let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
            let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
            let body = zip_to_markdown(&bytes, Some(&asset_rel))?;
            Ok(Converted {
                title: fallback.clone(),
                tags: vec!["压缩包".to_string()],
                summary: format!("ZIP 压缩包（{}）", format_byte_size(meta.len())),
                body: truncate_body(&body),
                asset_rel_path: Some(asset_rel),
            })
        }
        "doc" | "xls" | "ppt" => Err(
            "旧版 .doc/.xls/.ppt 暂不支持，请先在 Office 里另存为 .docx/.xlsx/.pptx".to_string(),
        ),
        other => Err(format!("不支持的文件类型: .{other}")),
    }
}

fn read_text(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
    // Windows 上的 txt/csv 可能是 GBK，先按 UTF-8 解，失败再退回有损解码
    match String::from_utf8(bytes) {
        Ok(text) => Ok(text),
        Err(err) => Ok(String::from_utf8_lossy(err.as_bytes()).to_string()),
    }
}

/// 附件正文内联读取的体积上限（10 MB），避免超大文件拖慢派发
const MAX_INLINE_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;

/// 从任务或群聊附件中提取可读文本供上下文内联：
/// - 文本类（md/txt/csv/json/yaml/代码等）直接读取（csv 转为 Markdown 表格）；
/// - Office / PDF / 压缩包（.docx / .xlsx / .pptx / .pdf / .zip）复用导入解析器提取正文；
/// - 图片与音视频文件返回 None，由上下文与 Prompt 保留绝对路径（视觉模型或 CLI 会按多模态方式读取）。
pub(crate) fn extract_attachment_text(path: &Path, kind: &str) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_INLINE_ATTACHMENT_BYTES {
        return None;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "docx" => {
            let bytes = fs::read(path).ok()?;
            docx_to_markdown(&bytes).ok()
        }
        "xlsx" => {
            let bytes = fs::read(path).ok()?;
            xlsx_to_markdown(&bytes).ok()
        }
        "pptx" => {
            let bytes = fs::read(path).ok()?;
            pptx_to_markdown(&bytes).ok()
        }
        "pdf" => {
            let bytes = fs::read(path).ok()?;
            pdf_to_markdown(&bytes).ok()
        }
        "zip" => {
            let bytes = fs::read(path).ok()?;
            zip_to_markdown(&bytes, None).ok()
        }
        "csv" => read_text(path).ok().map(|raw| csv_to_markdown(&raw)),
        _ if kind == "text" => read_text(path).ok(),
        _ => None,
    }
}

pub(super) fn summary_of(body: &str) -> String {
    for line in body.lines() {
        let raw = line.trim();
        // 表格行（| a | b |）与分隔行（| --- |）不参与摘要，否则表格类文档的摘要会变成表头
        if raw.starts_with('|') || raw.matches('|').count() >= 2 {
            continue;
        }
        let text = raw.trim_start_matches(['#', '-', '*', '>']).trim();
        if text.is_empty() || text.starts_with("---") {
            continue;
        }
        return text.chars().take(120).collect();
    }
    String::new()
}

fn frontmatter(
    title: &str,
    tags: &[String],
    summary: &str,
    source: &str,
    asset_path: Option<&str>,
) -> String {
    let mut map = serde_yaml::Mapping::new();
    map.insert(
        serde_yaml::Value::String("title".into()),
        serde_yaml::Value::String(title.to_string()),
    );
    if !tags.is_empty() {
        let seq = tags
            .iter()
            .map(|tag| serde_yaml::Value::String(tag.clone()))
            .collect::<Vec<_>>();
        map.insert(
            serde_yaml::Value::String("tags".into()),
            serde_yaml::Value::Sequence(seq),
        );
    }
    map.insert(
        serde_yaml::Value::String("summary".into()),
        serde_yaml::Value::String(summary.to_string()),
    );
    map.insert(
        serde_yaml::Value::String("source".into()),
        serde_yaml::Value::String(source.to_string()),
    );
    if let Some(asset) = asset_path {
        map.insert(
            serde_yaml::Value::String("assetPath".into()),
            serde_yaml::Value::String(asset.to_string()),
        );
    }
    map.insert(
        serde_yaml::Value::String("importedAt".into()),
        serde_yaml::Value::String(db::now_string()),
    );
    serde_yaml::to_string(&map).unwrap_or_default()
}

fn unique_target(dir: &Path, stem: &str) -> PathBuf {
    let mut name = format!("{stem}.md");
    let mut index = 2;
    while dir.join(&name).exists() {
        name = format!("{stem}-{index}.md");
        index += 1;
    }
    dir.join(name)
}

pub(crate) const MAX_IMPORT_FILE_BYTES: u64 = MAX_FILE_BYTES;

pub(crate) fn is_supported_ext(ext: &str) -> bool {
    supported_ext(ext)
}

#[derive(Debug, Clone)]
pub(crate) struct SingleImportOutput {
    pub rel_path: String,
}

/// 将单个受支持文件转换为带 Frontmatter 的 Markdown 并写入目标目录。
/// - `subdir` 为可选子目录（例如 `inbox/wechat`），会先净化防止越权路径；
/// - `overwrite_rel_path` 若提供（例如 `knowledge/inbox/foo.md`），则直接覆写该目标路径而非生成重名后缀。
pub(crate) fn import_single_file(
    root: &Path,
    doc_type: &str,
    subdir: Option<&str>,
    source_path: &Path,
    extra_tags: &[String],
    overwrite_rel_path: Option<&str>,
) -> Result<SingleImportOutput, String> {
    let (folder, prefix) = folder_for(doc_type)?;
    let ext = source_path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !supported_ext(&ext) {
        return Err(if ext.is_empty() {
            "没有扩展名，无法判断类型".to_string()
        } else {
            format!("不支持的文件类型: .{ext}")
        });
    }

    let converted = convert_file(root, doc_type, source_path)?;
    let mut doc_tags = extra_tags.to_vec();
    for tag in &converted.tags {
        if !doc_tags.iter().any(|item| item == tag) {
            doc_tags.push(tag.clone());
        }
    }
    let body = converted.body.trim();
    let content = format!(
        "---\n{}---\n\n# {}\n\n{}\n",
        frontmatter(
            &converted.title,
            &doc_tags,
            &converted.summary,
            &source_path.to_string_lossy(),
            converted.asset_rel_path.as_deref()
        ),
        converted.title,
        if body.is_empty() {
            "（空文档）"
        } else {
            body
        }
    );

    let (dest, rel_path) =
        if let Some(rel) = overwrite_rel_path.map(str::trim).filter(|s| !s.is_empty()) {
            let normalized = rel.replace('\\', "/");
            if normalized.contains("..")
                || (!normalized.starts_with("knowledge/") && !normalized.starts_with("meetings/"))
            {
                return Err(format!("非法的覆写相对路径: {rel}"));
            }
            let abs = root.join("data").join(&normalized);
            if let Some(parent) = abs.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败: {e}"))?;
            }
            (abs, normalized)
        } else {
            let clean_sub = subdir
                .map(|s| {
                    s.replace('\\', "/")
                        .split('/')
                        .map(str::trim)
                        .filter(|seg| !seg.is_empty() && *seg != "." && *seg != "..")
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .unwrap_or_default();
            let target_dir = if clean_sub.is_empty() {
                root.join(folder)
            } else {
                root.join(folder).join(&clean_sub)
            };
            fs::create_dir_all(&target_dir).map_err(|e| format!("创建目标目录失败: {e}"))?;
            let stem = workspace::sanitize_file_stem(&converted.title);
            let dest = unique_target(&target_dir, &stem);
            let name = dest
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let rel = if clean_sub.is_empty() {
                format!("{prefix}/{name}")
            } else {
                format!("{prefix}/{clean_sub}/{name}")
            };
            (dest, rel)
        };

    fs::write(&dest, &content).map_err(|e| format!("写入失败: {e}"))?;
    Ok(SingleImportOutput { rel_path })
}

/// 把文件列表批量导入知识库（knowledge）或会议（meeting）目录
pub fn import_documents(
    conn: &Connection,
    root: &Path,
    doc_type: &str,
    paths: &[String],
    tags: &[String],
) -> Result<ImportResult, String> {
    let (folder, _) = folder_for(doc_type)?;
    let (files, mut skipped) = collect_files(paths);
    if files.is_empty() && skipped.is_empty() {
        return Err("没有可导入的文件".to_string());
    }
    let target = root.join(folder);
    fs::create_dir_all(&target).map_err(|e| format!("创建目标目录失败: {e}"))?;

    let mut written: Vec<String> = Vec::new();
    let mut scanned = 0usize;
    for path in &files {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !supported_ext(&ext) {
            skipped.push(SkippedFile {
                path: path.to_string_lossy().to_string(),
                reason: if ext.is_empty() {
                    "没有扩展名，无法判断类型".to_string()
                } else {
                    format!("不支持的文件类型: .{ext}")
                },
            });
            continue;
        }
        scanned += 1;
        match import_single_file(root, doc_type, None, path, tags, None) {
            Ok(output) => written.push(output.rel_path),
            Err(reason) => skipped.push(SkippedFile {
                path: path.to_string_lossy().to_string(),
                reason,
            }),
        }
    }

    workspace::sync_documents(conn, root)?;

    let mut imported = Vec::new();
    for rel_path in &written {
        if let Some(doc) = db::get_document_by_rel(conn, rel_path)? {
            imported.push(doc);
        }
    }
    Ok(ImportResult {
        scanned,
        imported,
        skipped,
        target_dir: target.to_string_lossy().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::csv::csv_to_markdown;
    use super::summary_of;

    #[test]
    fn summary_skips_table_rows() {
        let text = csv_to_markdown("名称,数量\n苹果,3\n");
        assert_eq!(summary_of(&text), "");
        assert_eq!(summary_of("# 标题\n\n正文摘要。"), "标题");
        assert_eq!(summary_of("- 列表项\n正文"), "列表项");
    }
}
