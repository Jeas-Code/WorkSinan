//! 批量导入本地文档：把 md / txt / csv / Word(.docx) / Excel(.xlsx) / PDF(.pdf) 转成 Markdown
//! 落到知识库或会议目录，再复用 `workspace::sync_documents` 建立索引。
//!
//! 旧版二进制格式（.doc / .xls）不是 zip 容器，无法在不引入重型解析器的情况下
//! 可靠提取文本，这里明确跳过并给出可执行的建议，避免悄悄丢内容。

mod csv;
mod dedup;
mod docx;
pub(crate) mod ocr;
mod pdf;
mod xlsx;
pub(crate) mod zip;

pub use dedup::{
    deduplicate_documents, scan_duplicate_documents, DeduplicateResult, DuplicateDocItem,
    DuplicateGroup, DuplicateScanResult,
};

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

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
/// ZIP 压缩包自动解压允许的最大原包体积（500 MB）
const MAX_ZIP_ARCHIVE_BYTES: u64 = 500 * 1024 * 1024;
/// 单个 ZIP 压缩包累计解压总字节上限（1 GB，防压缩炸弹）
const MAX_ZIP_TOTAL_UNCOMPRESSED_BYTES: u64 = 1024 * 1024 * 1024;
/// 嵌套 ZIP 压缩包最大自动递归解压层数
const MAX_ZIP_DEPTH: usize = 3;
/// ZIP 压缩包在内存展开正文的最大体积（50 MB，供回退单文档模式使用）
const MAX_ZIP_INSPECT_BYTES: u64 = 50 * 1024 * 1024;
/// 单次导入最多处理的文件数
const MAX_FILES: usize = 500;
/// 目录遍历最大扫描条目数（避免超大代码/环境树无限扫描）
const MAX_SCAN_ENTRIES: usize = 20_000;
/// 最多记录的不支持文件明细条数（超出部分合并计数）
const MAX_RECORDED_UNSUPPORTED: usize = 200;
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
    /// 实际扫描到的受支持文件数（含自动解压展开后的文件）
    pub scanned: usize,
    pub imported: Vec<Document>,
    pub skipped: Vec<SkippedFile>,
    /// 本次导入中因内容重复自动跳过的数量
    pub deduplicated: usize,
    /// 本次导入中自动解压展开的压缩包数量
    pub extracted_archives: usize,
    /// 目标目录（knowledge / meetings 的绝对路径），便于界面提示
    pub target_dir: String,
    /// 是否由用户中途取消
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    pub job_id: String,
    /// scanning | extracting | importing | indexing | done | cancelled
    pub stage: String,
    pub scanned_entries: usize,
    pub total: usize,
    pub processed: usize,
    pub imported: usize,
    pub skipped: usize,
    pub current_file: String,
    pub cancelled: bool,
}

#[derive(Debug, Clone)]
pub struct ImportBatchOutput {
    pub scanned: usize,
    pub written: Vec<String>,
    pub skipped: Vec<SkippedFile>,
    pub deduplicated: usize,
    pub extracted_archives: usize,
    pub target_dir: String,
    pub cancelled: bool,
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
            | "venv"
            | "virtualenv"
            | "site-packages"
            | "__macosx"
            | "build"
            | "out"
            | "vendor"
            | "bower_components"
            | "coverage"
            | "cmake-build-debug"
            | "cmake-build-release"
    ) || name.starts_with('.')
}

pub(crate) fn is_env_or_cache_dir(dir: &Path) -> bool {
    dir.join("pyvenv.cfg").is_file() || dir.join("CACHEDIR.TAG").is_file()
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

struct ScanState<'a, F> {
    out: Vec<PathBuf>,
    skipped: Vec<SkippedFile>,
    scanned_entries: usize,
    extra_unsupported: usize,
    hit_file_limit: bool,
    hit_entry_limit: bool,
    cancelled: bool,
    last_emit: Option<Instant>,
    cancel: Option<&'a AtomicBool>,
    on_scan_progress: F,
}

impl<'a, F: FnMut(usize, usize, &str)> ScanState<'a, F> {
    fn maybe_emit(&mut self, current: &Path, force: bool) {
        if force
            || self
                .last_emit
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(80))
        {
            let label = current
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| current.to_string_lossy().to_string());
            (self.on_scan_progress)(self.scanned_entries, self.out.len(), &label);
            self.last_emit = Some(Instant::now());
        }
    }

    fn record_unsupported(&mut self, path: &Path, ext: &str) {
        if self.skipped.len() < MAX_RECORDED_UNSUPPORTED {
            self.skipped.push(SkippedFile {
                path: path.to_string_lossy().to_string(),
                reason: if ext.is_empty() {
                    "没有扩展名，无法判断类型".to_string()
                } else {
                    format!("不支持的文件类型: .{ext}")
                },
            });
        } else {
            self.extra_unsupported += 1;
        }
    }
}

fn collect_from_dir<F: FnMut(usize, usize, &str)>(
    dir: &Path,
    depth: usize,
    state: &mut ScanState<'_, F>,
) {
    if depth > MAX_DEPTH
        || state.out.len() >= MAX_FILES
        || state.scanned_entries >= MAX_SCAN_ENTRIES
        || is_cancelled(state.cancel)
    {
        if is_cancelled(state.cancel) {
            state.cancelled = true;
        }
        return;
    }
    if depth > 0 && is_env_or_cache_dir(dir) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        state.skipped.push(SkippedFile {
            path: dir.to_string_lossy().to_string(),
            reason: "目录不可读".to_string(),
        });
        return;
    };
    let mut items: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    items.sort();
    for path in items {
        if is_cancelled(state.cancel) {
            state.cancelled = true;
            return;
        }
        if state.out.len() >= MAX_FILES {
            if !state.hit_file_limit {
                state.hit_file_limit = true;
                state.skipped.push(SkippedFile {
                    path: dir.to_string_lossy().to_string(),
                    reason: format!("单次最多导入 {MAX_FILES} 个受支持文件，其余已跳过"),
                });
            }
            return;
        }
        if state.scanned_entries >= MAX_SCAN_ENTRIES {
            if !state.hit_entry_limit {
                state.hit_entry_limit = true;
                state.skipped.push(SkippedFile {
                    path: dir.to_string_lossy().to_string(),
                    reason: format!(
                        "目录文件过多，已扫描前 {MAX_SCAN_ENTRIES} 项，建议选择更具体的子目录"
                    ),
                });
            }
            return;
        }
        state.scanned_entries += 1;
        if state.scanned_entries.is_multiple_of(50) {
            state.maybe_emit(&path, false);
        }

        let Ok(ft) = fs::symlink_metadata(&path).map(|m| m.file_type()) else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if skip_dir_name(&name) || is_env_or_cache_dir(&path) {
                continue;
            }
            collect_from_dir(&path, depth + 1, state);
        } else if ft.is_file() {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if supported_ext(&ext) {
                state.out.push(path);
            } else {
                // 不支持的扩展名（如 .py / .pyc / .dll）直接记录为跳过但不占用受支持文件配额
                state.record_unsupported(&path, &ext);
            }
        }
    }
}

struct CollectedFiles {
    files: Vec<PathBuf>,
    skipped: Vec<SkippedFile>,
    scanned_entries: usize,
    cancelled: bool,
}

/// 把用户选中的文件 / 目录展开成待处理文件清单（只保留受支持格式计入配额）
fn collect_files_with_progress<F: FnMut(usize, usize, &str)>(
    paths: &[String],
    cancel: Option<&AtomicBool>,
    on_scan_progress: F,
) -> CollectedFiles {
    let mut state = ScanState {
        out: Vec::new(),
        skipped: Vec::new(),
        scanned_entries: 0,
        extra_unsupported: 0,
        hit_file_limit: false,
        hit_entry_limit: false,
        cancelled: false,
        last_emit: None,
        cancel,
        on_scan_progress,
    };

    for raw in paths {
        if is_cancelled(cancel) {
            state.cancelled = true;
            break;
        }
        let text = raw.trim();
        if text.is_empty() {
            continue;
        }
        let path = PathBuf::from(text);
        if path.is_dir() {
            state.maybe_emit(&path, true);
            collect_from_dir(&path, 0, &mut state);
        } else if path.is_file() {
            state.scanned_entries += 1;
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if supported_ext(&ext) {
                state.out.push(path);
            } else {
                state.record_unsupported(&path, &ext);
            }
        } else {
            state.skipped.push(SkippedFile {
                path: text.to_string(),
                reason: "路径不存在".to_string(),
            });
        }
    }

    if state.extra_unsupported > 0 {
        state.skipped.push(SkippedFile {
            path: paths.first().cloned().unwrap_or_default(),
            reason: format!(
                "其余 {} 个不支持扩展名的文件已省略",
                state.extra_unsupported
            ),
        });
    }

    CollectedFiles {
        files: state.out,
        skipped: state.skipped,
        scanned_entries: state.scanned_entries,
        cancelled: state.cancelled,
    }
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
        out.push_str(&format!("[打开原压缩包](<worksinan-asset://{rel}>)\n\n"));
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

/// 计算不会与正文内已有反引号冲突的安全围栏（至少 3 个反引号）
fn safe_code_fence(text: &str) -> String {
    let mut max_run = 0usize;
    let mut current = 0usize;
    for byte in text.bytes() {
        if byte == b'`' {
            current += 1;
            if current > max_run {
                max_run = current;
            }
        } else {
            current = 0;
        }
    }
    "`".repeat(max_run.max(2) + 1)
}

/// 从 HTML 中提取纯文本摘要（跳过 script/style 块与标签），便于侧边栏展示和检索
fn html_plain_summary(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut stripped = String::with_capacity(html.len().min(4096));
    let bytes = html.as_bytes();
    let lower_bytes = lower.as_bytes();
    let mut i = 0usize;
    let mut in_tag = false;
    while i < bytes.len() && stripped.chars().count() < 240 {
        if !in_tag && lower_bytes[i..].starts_with(b"<script") {
            if let Some(pos) = lower[i..].find("</script>") {
                i += pos + 9;
                continue;
            }
            break;
        }
        if !in_tag && lower_bytes[i..].starts_with(b"<style") {
            if let Some(pos) = lower[i..].find("</style>") {
                i += pos + 8;
                continue;
            }
            break;
        }
        let ch = html[i..].chars().next().unwrap_or(' ');
        i += ch.len_utf8();
        if ch == '<' {
            in_tag = true;
            stripped.push(' ');
            continue;
        }
        if ch == '>' {
            in_tag = false;
            continue;
        }
        if !in_tag {
            stripped.push(ch);
        }
    }
    let normalized = stripped
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    normalized
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect()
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
        let ocr_text = ocr::ocr_image_local(path);
        let mut body = format!(
            "![{fallback}](<worksinan-asset://{asset_rel}>)\n\n- 文件类型：图片（`.{ext}`）\n- 文件大小：{size_text}\n- 工作区资源路径：`data/{asset_rel}`\n"
        );
        let mut tags = vec!["图片".to_string()];
        let summary = if let Some(ref text) = ocr_text {
            body.push_str(&format!("\n## 图片文字识别（OCR）\n\n{text}\n"));
            tags.push("OCR".to_string());
            let s = summary_of(text);
            if s.is_empty() {
                format!("图片资源（.{ext} · {size_text}）")
            } else {
                s
            }
        } else {
            format!("图片资源（.{ext} · {size_text}）")
        };
        return Ok(Converted {
            title: fallback.clone(),
            tags,
            summary,
            body: truncate_body(&body),
            asset_rel_path: Some(asset_rel),
        });
    }
    if is_video_ext(&ext) {
        let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
        let size_text = format_byte_size(meta.len());
        let body = format!(
            "[点击播放视频：{fallback}](<worksinan-asset://{asset_rel}>)\n\n- 文件类型：视频（`.{ext}`）\n- 文件大小：{size_text}\n- 工作区资源路径：`data/{asset_rel}`\n"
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
            "[点击播放音频：{fallback}](<worksinan-asset://{asset_rel}>)\n\n- 文件类型：音频（`.{ext}`）\n- 文件大小：{size_text}\n- 工作区资源路径：`data/{asset_rel}`\n"
        );
        return Ok(Converted {
            title: fallback.clone(),
            tags: vec!["音频".to_string()],
            summary: format!("音频资源（.{ext} · {size_text}）"),
            body,
            asset_rel_path: Some(asset_rel),
        });
    }
    if ext == "html" || ext == "htm" {
        let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
        let raw = read_text(path)?;
        let trimmed = raw.trim();
        let fence = safe_code_fence(trimmed);
        let body = format!(
            "[在系统浏览器中打开原 HTML](<worksinan-asset://{asset_rel}>)\n\n{fence}html\n{trimmed}\n{fence}\n"
        );
        let plain_summary = html_plain_summary(trimmed);
        let summary = if plain_summary.is_empty() {
            format!("HTML 网页文档（{}）", format_byte_size(meta.len()))
        } else {
            plain_summary
        };
        return Ok(Converted {
            title: fallback.clone(),
            tags: vec!["HTML".to_string()],
            summary,
            body: truncate_body(&body),
            asset_rel_path: Some(asset_rel),
        });
    }
    if is_structured_text_ext(&ext) {
        let raw = read_text(path)?;
        let trimmed = raw.trim();
        let body = if ext == "tsv" {
            csv_to_markdown(&raw.replace('\t', ","))
        } else {
            let fence = safe_code_fence(trimmed);
            format!("{fence}{ext}\n{trimmed}\n{fence}")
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
            let body =
                format!("[打开原 PPTX 文件](<worksinan-asset://{asset_rel}>)\n\n{slides_md}");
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
            match pdf_to_markdown(&bytes) {
                Ok(body) if body.contains("未完整读取") => {
                    let asset = copy_asset_to_workspace(root, doc_type, path)?;
                    let body = format!("[打开原 PDF 文件](<worksinan-asset://{asset}>)\n\n{body}");
                    Ok(Converted {
                        title: fallback.clone(),
                        tags: vec!["待补读".into()],
                        summary: summary_of(&body),
                        body: truncate_body(&body),
                        asset_rel_path: Some(asset),
                    })
                }
                Ok(body) => Ok(Converted {
                    title: fallback.clone(),
                    tags: Vec::new(),
                    summary: summary_of(&body),
                    body: truncate_body(&body),
                    asset_rel_path: None,
                }),
                Err(err) if err.contains("未从 PDF 中提取到可读文本") => {
                    let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
                    if let Some(ocr_text) = ocr::ocr_pdf_local(path) {
                        let body = format!(
                            "[打开原 PDF 文件](<worksinan-asset://{asset_rel}>)\n\n> 未完整读取：扫描件自动识别范围为前 32 页，请核对原件页数与识别结果。\n\n## 扫描件 OCR 识别正文\n\n{ocr_text}\n"
                        );
                        Ok(Converted {
                            title: fallback.clone(),
                            tags: vec!["PDF".to_string(), "扫描件".to_string(), "OCR".to_string()],
                            summary: summary_of(&ocr_text),
                            body: truncate_body(&body),
                            asset_rel_path: Some(asset_rel),
                        })
                    } else {
                        let body = format!(
                            "[打开原 PDF 文件](<worksinan-asset://{asset_rel}>)\n\n> 该 PDF 为扫描件或图片型 PDF（未提取到纯文本层），已归档原文件。若本机已安装 `pdftoppm` 与 `tesseract` 可自动离线 OCR 进全文检索。\n"
                        );
                        Ok(Converted {
                            title: fallback.clone(),
                            tags: vec!["PDF".to_string(), "扫描件".to_string()],
                            summary: format!(
                                "扫描件 PDF（{} · 原文件已归档）",
                                format_byte_size(meta.len())
                            ),
                            body,
                            asset_rel_path: Some(asset_rel),
                        })
                    }
                }
                Err(err) => Err(err),
            }
        }
        "zip" => {
            let asset_rel = copy_asset_to_workspace(root, doc_type, path)?;
            let body = if meta.len() > MAX_ZIP_INSPECT_BYTES {
                format!(
                    "[打开原压缩包](<worksinan-asset://{asset_rel}>)\n\n- 文件大小：{}\n\n> 压缩包超过 {} MB，已跳过内部正文展开，原文件已归档，可通过上方链接直接打开。\n",
                    format_byte_size(meta.len()),
                    MAX_ZIP_INSPECT_BYTES / 1024 / 1024
                )
            } else {
                let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
                zip_to_markdown(&bytes, Some(&asset_rel))?
            };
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
    source_hash: Option<&str>,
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
    if let Some(hash) = source_hash {
        map.insert(
            serde_yaml::Value::String("sourceHash".into()),
            serde_yaml::Value::String(hash.to_string()),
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

enum SingleImportOutcome {
    Imported(SingleImportOutput),
    Duplicate(String),
}

/// 临时解压目录 RAII 守卫：无论正常结束、报错还是中途取消都会自动清理临时文件
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct PendingImportFile {
    path: PathBuf,
    display_source: String,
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
    match import_single_file_inner(
        root,
        doc_type,
        subdir,
        source_path,
        None,
        extra_tags,
        overwrite_rel_path,
        None,
    )? {
        SingleImportOutcome::Imported(out) => Ok(out),
        SingleImportOutcome::Duplicate(reason) => Err(reason),
    }
}

#[allow(clippy::too_many_arguments)]
fn import_single_file_inner(
    root: &Path,
    doc_type: &str,
    subdir: Option<&str>,
    source_path: &Path,
    source_display_override: Option<&str>,
    extra_tags: &[String],
    overwrite_rel_path: Option<&str>,
    dedup: Option<&mut dedup::DedupIndex>,
) -> Result<SingleImportOutcome, String> {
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

    let source_hash = dedup::sha256_file(source_path).ok();
    if let (Some(index), Some(hash)) = (dedup.as_deref(), source_hash.as_deref()) {
        if let Some(existing_title) = index.find_by_source_hash(hash) {
            return Ok(SingleImportOutcome::Duplicate(format!(
                "重复文件（与已有文档「{existing_title}」原文件完全相同）"
            )));
        }
    }

    let converted = convert_file(root, doc_type, source_path)?;
    let mut doc_tags = extra_tags.to_vec();
    for tag in &converted.tags {
        if !doc_tags.iter().any(|item| item == tag) {
            doc_tags.push(tag.clone());
        }
    }
    let body = converted.body.trim();
    let source_label = source_display_override
        .map(ToString::to_string)
        .unwrap_or_else(|| source_path.to_string_lossy().to_string());
    let content = format!(
        "---\n{}---\n\n# {}\n\n{}\n",
        frontmatter(
            &converted.title,
            &doc_tags,
            &converted.summary,
            &source_label,
            converted.asset_rel_path.as_deref(),
            source_hash.as_deref(),
        ),
        converted.title,
        if body.is_empty() {
            "（空文档）"
        } else {
            body
        }
    );

    let body_hash = dedup::normalize_body_for_hash(&content);
    if let (Some(index), Some(hash)) = (dedup.as_deref(), body_hash.as_deref()) {
        if let Some(existing_title) = index.find_by_body_hash(hash) {
            // 若刚刚为这份重复文档复制了资源文件，立即回滚清理避免产生孤立资源
            if let Some(asset_rel) = converted.asset_rel_path.as_deref() {
                let _ = fs::remove_file(root.join("data").join(asset_rel));
            }
            return Ok(SingleImportOutcome::Duplicate(format!(
                "重复内容（与已有文档「{existing_title}」正文完全一致）"
            )));
        }
    }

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
    if let Some(index) = dedup {
        index.register(converted.title, source_hash, body_hash);
    }
    Ok(SingleImportOutcome::Imported(SingleImportOutput {
        rel_path,
    }))
}

/// 递归展开单个 ZIP 压缩包到临时目录，输出其中的受支持文件列表
#[allow(clippy::too_many_arguments)]
fn expand_zip_archive<F>(
    zip_path: &Path,
    zip_display_source: &str,
    temp_root: &Path,
    depth: usize,
    pending: &mut Vec<PendingImportFile>,
    skipped: &mut Vec<SkippedFile>,
    extracted_archives: &mut usize,
    cancel: Option<&AtomicBool>,
    job_id: &str,
    scanned_entries: usize,
    on_progress: &mut F,
) where
    F: FnMut(ImportProgress),
{
    if is_cancelled(cancel) {
        return;
    }
    if depth > MAX_ZIP_DEPTH {
        skipped.push(SkippedFile {
            path: zip_display_source.to_string(),
            reason: format!("嵌套压缩包层级超过 {MAX_ZIP_DEPTH} 层，已跳过"),
        });
        return;
    }
    let meta = match fs::metadata(zip_path) {
        Ok(m) => m,
        Err(e) => {
            skipped.push(SkippedFile {
                path: zip_display_source.to_string(),
                reason: format!("读取压缩包属性失败: {e}"),
            });
            return;
        }
    };
    if meta.len() > MAX_ZIP_ARCHIVE_BYTES {
        skipped.push(SkippedFile {
            path: zip_display_source.to_string(),
            reason: format!(
                "压缩包超过 {} MB 自动解压上限，请先在本地解压后再导入",
                MAX_ZIP_ARCHIVE_BYTES / 1024 / 1024
            ),
        });
        return;
    }

    let zip_label = zip_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| zip_display_source.to_string());
    on_progress(ImportProgress {
        job_id: job_id.to_string(),
        stage: "extracting".to_string(),
        scanned_entries,
        total: pending.len(),
        processed: 0,
        imported: 0,
        skipped: skipped.len(),
        current_file: zip_label.clone(),
        cancelled: false,
    });

    let bytes = match fs::read(zip_path) {
        Ok(b) => b,
        Err(e) => {
            skipped.push(SkippedFile {
                path: zip_display_source.to_string(),
                reason: format!("读取压缩包失败: {e}"),
            });
            return;
        }
    };

    let remaining_quota = MAX_FILES.saturating_sub(pending.len());
    if remaining_quota == 0 {
        skipped.push(SkippedFile {
            path: zip_display_source.to_string(),
            reason: format!("单次最多导入 {MAX_FILES} 个受支持文件，其余已跳过"),
        });
        return;
    }

    let dest_dir = temp_root.join(format!("zip-{}", uuid::Uuid::new_v4()));
    let limits = zip::ZipExtractLimits {
        max_entry_bytes: MAX_FILE_BYTES as usize,
        max_media_entry_bytes: MAX_MEDIA_FILE_BYTES as usize,
        max_total_bytes: MAX_ZIP_TOTAL_UNCOMPRESSED_BYTES,
        max_files: remaining_quota,
    };
    let extracted =
        match zip::extract_zip_to_dir(&bytes, &dest_dir, zip_display_source, limits, |ext| {
            is_image_ext(ext)
                || is_video_ext(ext)
                || is_audio_ext(ext)
                || ext == "zip"
                || ext == "pptx"
                || ext == "pdf"
        }) {
            Ok(out) => out,
            Err(reason) => {
                skipped.push(SkippedFile {
                    path: zip_display_source.to_string(),
                    reason: format!("自动解压失败: {reason}"),
                });
                return;
            }
        };

    for (entry_path, reason) in extracted.skipped {
        skipped.push(SkippedFile {
            path: entry_path,
            reason,
        });
    }

    let before_count = pending.len();
    for item in extracted.extracted {
        if is_cancelled(cancel) {
            return;
        }
        if pending.len() >= MAX_FILES {
            skipped.push(SkippedFile {
                path: item.display_source,
                reason: format!("单次最多导入 {MAX_FILES} 个受支持文件，其余已跳过"),
            });
            break;
        }
        let ext = item
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "zip" {
            expand_zip_archive(
                &item.path,
                &item.display_source,
                temp_root,
                depth + 1,
                pending,
                skipped,
                extracted_archives,
                cancel,
                job_id,
                scanned_entries,
                on_progress,
            );
        } else if supported_ext(&ext) {
            pending.push(PendingImportFile {
                path: item.path,
                display_source: item.display_source,
            });
        } else {
            skipped.push(SkippedFile {
                path: item.display_source,
                reason: if ext.is_empty() {
                    "没有扩展名，无法判断类型".to_string()
                } else {
                    format!("不支持的文件类型: .{ext}")
                },
            });
        }
    }

    if pending.len() > before_count {
        *extracted_archives += 1;
    } else if !is_cancelled(cancel) {
        skipped.push(SkippedFile {
            path: zip_display_source.to_string(),
            reason: "压缩包内没有可导入的受支持文件".to_string(),
        });
    }
}

/// 阶段 1（无数据库锁）：扫描、自动解压 ZIP 并去重转换写盘到目标目录，实时回调进度并响应取消信号
pub fn run_import_files<F>(
    root: &Path,
    doc_type: &str,
    paths: &[String],
    tags: &[String],
    job_id: &str,
    cancel: Option<&AtomicBool>,
    mut on_progress: F,
) -> Result<ImportBatchOutput, String>
where
    F: FnMut(ImportProgress),
{
    let (folder, _) = folder_for(doc_type)?;
    let target = root.join(folder);
    fs::create_dir_all(&target).map_err(|e| format!("创建目标目录失败: {e}"))?;

    let collected = collect_files_with_progress(paths, cancel, |entries, matched, name| {
        on_progress(ImportProgress {
            job_id: job_id.to_string(),
            stage: "scanning".to_string(),
            scanned_entries: entries,
            total: matched,
            processed: 0,
            imported: 0,
            skipped: 0,
            current_file: name.to_string(),
            cancelled: false,
        });
    });

    if collected.files.is_empty() && collected.skipped.is_empty() && !collected.cancelled {
        return Err("没有可导入的文件".to_string());
    }

    let mut skipped = collected.skipped;
    let mut cancelled = collected.cancelled;
    let mut extracted_archives = 0usize;
    let mut temp_guard: Option<TempDirGuard> = None;
    let mut pending_files: Vec<PendingImportFile> = Vec::new();

    // 自动展开扫描到的 .zip 压缩包（支持嵌套压缩包），将包内每个受支持文件独立入库
    for path in &collected.files {
        if is_cancelled(cancel) {
            cancelled = true;
            break;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "zip" {
            let temp_root = temp_guard
                .get_or_insert_with(|| {
                    TempDirGuard(
                        std::env::temp_dir()
                            .join(format!("worksinan-import-{}", uuid::Uuid::new_v4())),
                    )
                })
                .0
                .clone();
            let display = path.to_string_lossy().to_string();
            expand_zip_archive(
                path,
                &display,
                &temp_root,
                0,
                &mut pending_files,
                &mut skipped,
                &mut extracted_archives,
                cancel,
                job_id,
                collected.scanned_entries,
                &mut on_progress,
            );
        } else {
            if pending_files.len() >= MAX_FILES {
                skipped.push(SkippedFile {
                    path: path.to_string_lossy().to_string(),
                    reason: format!("单次最多导入 {MAX_FILES} 个受支持文件，其余已跳过"),
                });
                continue;
            }
            pending_files.push(PendingImportFile {
                path: path.clone(),
                display_source: path.to_string_lossy().to_string(),
            });
        }
    }

    let mut dedup_index = dedup::DedupIndex::from_workspace(root, doc_type);
    let total = pending_files.len();
    let mut written: Vec<String> = Vec::new();
    let mut deduplicated = 0usize;
    let mut processed = 0usize;
    let mut last_emit: Option<Instant> = None;

    for item in &pending_files {
        if is_cancelled(cancel) {
            cancelled = true;
            break;
        }
        let file_label = item
            .path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| item.display_source.clone());
        // 大文件/PDF 转换前先推送当前正在处理的文件名，避免界面显示停在上一篇
        if last_emit.is_none_or(|t| t.elapsed() >= Duration::from_millis(80)) || processed == 0 {
            on_progress(ImportProgress {
                job_id: job_id.to_string(),
                stage: "importing".to_string(),
                scanned_entries: collected.scanned_entries,
                total,
                processed,
                imported: written.len(),
                skipped: skipped.len(),
                current_file: file_label.clone(),
                cancelled: false,
            });
            last_emit = Some(Instant::now());
        }
        match import_single_file_inner(
            root,
            doc_type,
            None,
            &item.path,
            Some(&item.display_source),
            tags,
            None,
            Some(&mut dedup_index),
        ) {
            Ok(SingleImportOutcome::Imported(output)) => written.push(output.rel_path),
            Ok(SingleImportOutcome::Duplicate(reason)) => {
                deduplicated += 1;
                skipped.push(SkippedFile {
                    path: item.display_source.clone(),
                    reason,
                });
            }
            Err(reason) => skipped.push(SkippedFile {
                path: item.display_source.clone(),
                reason,
            }),
        }
        processed += 1;
        if last_emit.is_none_or(|t| t.elapsed() >= Duration::from_millis(80))
            || processed.is_multiple_of(10)
            || processed == total
        {
            last_emit = Some(Instant::now());
            on_progress(ImportProgress {
                job_id: job_id.to_string(),
                stage: "importing".to_string(),
                scanned_entries: collected.scanned_entries,
                total,
                processed,
                imported: written.len(),
                skipped: skipped.len(),
                current_file: file_label,
                cancelled: false,
            });
        }
    }

    drop(temp_guard);

    Ok(ImportBatchOutput {
        scanned: total,
        written,
        skipped,
        deduplicated,
        extracted_archives,
        target_dir: target.to_string_lossy().to_string(),
        cancelled,
    })
}

/// 阶段 2（短锁事务）：只把本次新写入的文档增量建索引并查出记录
pub fn index_import_batch(
    conn: &Connection,
    root: &Path,
    batch: ImportBatchOutput,
) -> Result<ImportResult, String> {
    let imported = workspace::sync_specific_documents(conn, root, &batch.written)?;
    Ok(ImportResult {
        scanned: batch.scanned,
        imported,
        skipped: batch.skipped,
        deduplicated: batch.deduplicated,
        extracted_archives: batch.extracted_archives,
        target_dir: batch.target_dir,
        cancelled: batch.cancelled,
    })
}

/// 把文件列表批量导入知识库（knowledge）或会议（meeting）目录
pub fn import_documents(
    conn: &Connection,
    root: &Path,
    doc_type: &str,
    paths: &[String],
    tags: &[String],
) -> Result<ImportResult, String> {
    let batch = run_import_files(root, doc_type, paths, tags, "", None, |_| {})?;
    index_import_batch(conn, root, batch)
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
