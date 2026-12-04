//! 批量导入本地文档：把 md / txt / csv / Word(.docx) / Excel(.xlsx) 转成 Markdown
//! 落到知识库或会议目录，再复用 `workspace::sync_documents` 建立索引。
//!
//! 旧版二进制格式（.doc / .xls）不是 zip 容器，无法在不引入重型解析器的情况下
//! 可靠提取文本，这里明确跳过并给出可执行的建议，避免悄悄丢内容。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::DeflateDecoder;
use rusqlite::Connection;
use serde::Serialize;

use crate::db::{self, Document};
use crate::workspace;

/// 单个文件最大处理体积
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// 单次导入最多处理的文件数
const MAX_FILES: usize = 300;
/// 目录递归最大层数
const MAX_DEPTH: usize = 8;
/// 单个文档转换后的最大字符数，超出部分截断并标注
const MAX_CHARS: usize = 400_000;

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

fn supported_ext(ext: &str) -> bool {
    matches!(
        ext,
        "md" | "markdown" | "txt" | "csv" | "docx" | "xlsx" | "doc" | "xls"
    )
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

// ------------------------------------------------------------------ CSV

fn parse_csv_line(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if in_quotes && chars.peek() == Some(&'"') {
                    current.push('"');
                    chars.next();
                } else {
                    in_quotes = !in_quotes;
                }
            }
            ',' | '\t' if !in_quotes => {
                cells.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(ch),
        }
    }
    cells.push(current.trim().to_string());
    cells
}

fn csv_to_markdown(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(500)
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let rows: Vec<Vec<String>> = lines.iter().map(|line| parse_csv_line(line)).collect();
    let cols = rows.iter().map(|row| row.len()).max().unwrap_or(0).min(24);
    if cols == 0 {
        return String::new();
    }
    let mut out = String::new();
    let render = |row: &Vec<String>| {
        let mut cells: Vec<String> = Vec::with_capacity(cols);
        for index in 0..cols {
            let value = row.get(index).cloned().unwrap_or_default();
            cells.push(value.replace('|', "\\|").replace('\n', " "));
        }
        format!("| {} |", cells.join(" | "))
    };
    out.push_str(&render(&rows[0]));
    out.push('\n');
    out.push('|');
    for _ in 0..cols {
        out.push_str(" --- |");
    }
    out.push('\n');
    for row in rows.iter().skip(1) {
        out.push_str(&render(row));
        out.push('\n');
    }
    out
}

// ------------------------------------------------------------------ ZIP 容器

struct ZipEntry {
    name: String,
    method: u16,
    compressed_size: usize,
    local_offset: usize,
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn find_eocd(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let start = bytes.len().saturating_sub(66_000);
    let mut index = bytes.len() - 22;
    loop {
        if read_u32(bytes, index) == Some(0x0605_4b50) {
            return Some(index);
        }
        if index == 0 || index <= start {
            return None;
        }
        index -= 1;
    }
}

fn read_zip_entries(bytes: &[u8]) -> Result<Vec<ZipEntry>, String> {
    let eocd = find_eocd(bytes).ok_or_else(|| "不是有效的 zip/docx/xlsx 文件".to_string())?;
    let count = read_u16(bytes, eocd + 10).ok_or_else(|| "zip 目录损坏".to_string())? as usize;
    let mut offset = read_u32(bytes, eocd + 16).ok_or_else(|| "zip 目录损坏".to_string())? as usize;
    let mut entries = Vec::new();
    for _ in 0..count {
        if read_u32(bytes, offset) != Some(0x0201_4b50) {
            break;
        }
        let method = read_u16(bytes, offset + 10).unwrap_or(0);
        let compressed = read_u32(bytes, offset + 20).unwrap_or(0) as usize;
        let name_len = read_u16(bytes, offset + 28).unwrap_or(0) as usize;
        let extra_len = read_u16(bytes, offset + 30).unwrap_or(0) as usize;
        let comment_len = read_u16(bytes, offset + 32).unwrap_or(0) as usize;
        let local_offset = read_u32(bytes, offset + 42).unwrap_or(0) as usize;
        let name_start = offset + 46;
        let name = bytes
            .get(name_start..name_start + name_len)
            .map(|slice| String::from_utf8_lossy(slice).to_string())
            .unwrap_or_default();
        entries.push(ZipEntry {
            name,
            method,
            compressed_size: compressed,
            local_offset,
        });
        offset = name_start + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

fn read_zip_entry(bytes: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, String> {
    let local = entry.local_offset;
    if read_u32(bytes, local) != Some(0x0403_4b50) {
        return Err(format!("zip 条目损坏: {}", entry.name));
    }
    let name_len = read_u16(bytes, local + 26).ok_or_else(|| "zip 条目损坏".to_string())? as usize;
    let extra_len = read_u16(bytes, local + 28).ok_or_else(|| "zip 条目损坏".to_string())? as usize;
    let start = local + 30 + name_len + extra_len;
    let end = start + entry.compressed_size;
    let data = bytes
        .get(start..end)
        .ok_or_else(|| format!("zip 条目越界: {}", entry.name))?;
    match entry.method {
        0 => Ok(data.to_vec()),
        8 => {
            let mut out = Vec::new();
            DeflateDecoder::new(data)
                .read_to_end(&mut out)
                .map_err(|e| format!("解压失败（{}）: {e}", entry.name))?;
            Ok(out)
        }
        other => Err(format!("不支持的压缩方式 {other}（{}）", entry.name)),
    }
}

/// 还原 XML 实体。Excel / Word 导出的中文常被写成 `&#21517;` 这类数字引用，
/// 只处理具名实体会把中文变成乱码，所以必须一并支持十进制与十六进制引用。
fn unescape_xml(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let end = tail
            .char_indices()
            .take(12)
            .find(|(_, ch)| *ch == ';')
            .map(|(index, _)| index);
        let Some(end) = end else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..end];
        let decoded = match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "amp" => Some('&'),
            "nbsp" => Some(' '),
            other => other
                .strip_prefix('#')
                .and_then(|value| {
                    if let Some(hex) = value.strip_prefix('x').or_else(|| value.strip_prefix('X')) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        value.parse::<u32>().ok()
                    }
                })
                .and_then(char::from_u32),
        };
        match decoded {
            Some(ch) => out.push(ch),
            // 认不出的实体原样保留，避免丢内容
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

// ------------------------------------------------------------------ Word

/// 从 document.xml 里抽取正文：`w:p` 为段落，`w:tc`/`w:tr` 拼成表格行
pub fn docx_xml_to_text(xml: &str) -> String {
    let chars: Vec<char> = xml.chars().collect();
    let mut out = String::new();
    let mut run = String::new();
    let mut in_text = false;
    // 表格里 paragraph 只代表「单元格内的一段」，不能像正文那样断行
    let mut table_depth = 0i32;
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '<' {
            let mut end = index;
            while end < chars.len() && chars[end] != '>' {
                end += 1;
            }
            if end >= chars.len() {
                break;
            }
            let tag: String = chars[index + 1..end].iter().collect();
            let name: String = tag
                .trim_start_matches('/')
                .split([' ', '/', '>'])
                .next()
                .unwrap_or("")
                .to_string();
            let closing = tag.starts_with('/');
            let self_closing = tag.ends_with('/');
            match name.as_str() {
                "w:tbl" => {
                    if closing {
                        table_depth = (table_depth - 1).max(0);
                    } else if !self_closing {
                        table_depth += 1;
                    }
                }
                "w:t" => {
                    if closing {
                        in_text = false;
                        run = run.trim_end().to_string();
                        out.push_str(&run);
                        run.clear();
                    } else if !self_closing {
                        in_text = true;
                    }
                }
                "w:tab" => {
                    if !in_text {
                        out.push(' ');
                    }
                }
                "w:br" | "w:cr" => out.push('\n'),
                "w:tc" if closing => {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    out.push_str(" | ");
                }
                "w:tr" if closing => {
                    // 行末去掉多余的单元格分隔符
                    while out.ends_with(" | ") || out.ends_with(' ') {
                        let cut = if out.ends_with(" | ") { 3 } else { 1 };
                        let len = out.len() - cut;
                        out.truncate(len);
                    }
                    out.push('\n');
                }
                "w:p" if closing => {
                    if !run.trim().is_empty() {
                        out.push_str(&run);
                        run.clear();
                    }
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    if table_depth > 0 {
                        // 表格单元格内部的段落用空格分隔，避免把表格拆散
                        if !out.ends_with(" | ") && !out.ends_with('\n') {
                            out.push(' ');
                        }
                    } else {
                        if !out.ends_with('\n') {
                            out.push('\n');
                        }
                        out.push('\n');
                    }
                }
                _ => {}
            }
            index = end + 1;
            continue;
        }
        if in_text {
            run.push(chars[index]);
        }
        index += 1;
    }
    if !run.trim().is_empty() {
        out.push_str(&run);
    }
    let text = unescape_xml(&out);
    collapse_blank_lines(&text)
}

fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::new();
    let mut blanks = 0usize;
    for line in text.replace("\r\n", "\n").lines() {
        if line.trim().is_empty() {
            blanks += 1;
            if blanks > 1 {
                continue;
            }
            out.push('\n');
        } else {
            blanks = 0;
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }
    out.trim().to_string()
}

fn docx_to_markdown(bytes: &[u8]) -> Result<String, String> {
    let entries = read_zip_entries(bytes)?;
    let doc = entries
        .iter()
        .find(|entry| entry.name == "word/document.xml")
        .ok_or_else(|| "找不到 word/document.xml，可能不是 Word 文档".to_string())?;
    let xml = read_zip_entry(bytes, doc)?;
    let text = docx_xml_to_text(&String::from_utf8_lossy(&xml));
    if text.trim().is_empty() {
        return Err("文档里没有可提取的文字（可能是纯图片文档）".to_string());
    }
    Ok(text)
}

// ------------------------------------------------------------------ Excel

fn collect_shared_strings(xml: &str) -> Vec<String> {
    let mut items = Vec::new();
    // <si> 之间可能有多段 <t>（富文本），按 <si> 分组拼接
    for si in xml.split("<si").skip(1) {
        let body = si.split("</si>").next().unwrap_or("");
        let mut text = String::new();
        for part in body.split("<t").skip(1) {
            let value = part
                .split_once('>')
                .map(|(_, rest)| rest)
                .unwrap_or("")
                .split("</t>")
                .next()
                .unwrap_or("");
            text.push_str(value);
        }
        items.push(unescape_xml(&text));
    }
    items
}

fn column_index(reference: &str) -> usize {
    let mut index = 0usize;
    for ch in reference.chars() {
        if ch.is_ascii_alphabetic() {
            index = index * 26 + (ch.to_ascii_uppercase() as usize - 'A' as usize + 1);
        } else {
            break;
        }
    }
    index.saturating_sub(1)
}

fn sheet_rows(xml: &str, shared: &[String]) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    for row_xml in xml.split("<row").skip(1) {
        // 先看行标签本身：<row .../> 是空行，不能把后面行当成自己的内容
        let Some(row_open_end) = row_xml.find('>') else {
            continue;
        };
        if row_xml[..row_open_end].ends_with('/') {
            continue;
        }
        let Some(row_end) = row_xml.find("</row>") else {
            continue;
        };
        let body = &row_xml[row_open_end + 1..row_end];
        let mut row: Vec<String> = Vec::new();
        for cell in body.split("<c ").skip(1) {
            let Some(open_end) = cell.find('>') else {
                continue;
            };
            let open = &cell[..open_end];
            // <c r="B1"/> 是空单元格，不能把下一个单元格的内容当成自己的
            let self_closing = open.ends_with('/');
            let inner = if self_closing {
                ""
            } else {
                &cell[open_end + 1..]
            };
            let reference = open
                .split("r=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("");
            let cell_type = open
                .split("t=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("");
            let value = if self_closing {
                String::new()
            } else if cell_type == "inlineStr" {
                let mut text = String::new();
                for part in inner.split("<t").skip(1) {
                    let chunk = part
                        .split_once('>')
                        .map(|(_, rest)| rest)
                        .unwrap_or("")
                        .split("</t>")
                        .next()
                        .unwrap_or("");
                    text.push_str(chunk);
                }
                unescape_xml(&text)
            } else {
                let raw = inner
                    .split("<v>")
                    .nth(1)
                    .and_then(|rest| rest.split("</v>").next())
                    .unwrap_or("");
                if cell_type == "s" {
                    raw.trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| shared.get(index).cloned())
                        .unwrap_or_default()
                } else {
                    unescape_xml(raw)
                }
            };
            let column = column_index(reference);
            if column >= 30 {
                continue;
            }
            while row.len() < column {
                row.push(String::new());
            }
            row.push(value);
        }
        if row.iter().any(|cell| !cell.trim().is_empty()) {
            rows.push(row);
            if rows.len() >= 400 {
                break;
            }
        }
    }
    rows
}

fn rows_to_markdown(rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let cols = rows.iter().map(|row| row.len()).max().unwrap_or(0).min(24);
    if cols == 0 {
        return String::new();
    }
    let render = |row: &Vec<String>| {
        let cells: Vec<String> = (0..cols)
            .map(|index| {
                row.get(index)
                    .cloned()
                    .unwrap_or_default()
                    .replace('|', "\\|")
                    .replace('\n', " ")
            })
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut out = String::new();
    out.push_str(&render(&rows[0]));
    out.push('\n');
    out.push('|');
    for _ in 0..cols {
        out.push_str(" --- |");
    }
    out.push('\n');
    for row in rows.iter().skip(1) {
        out.push_str(&render(row));
        out.push('\n');
    }
    out
}

fn xlsx_to_markdown(bytes: &[u8]) -> Result<String, String> {
    let entries = read_zip_entries(bytes)?;
    let shared = entries
        .iter()
        .find(|entry| entry.name == "xl/sharedStrings.xml")
        .map(|entry| read_zip_entry(bytes, entry))
        .transpose()?
        .map(|data| collect_shared_strings(&String::from_utf8_lossy(&data)))
        .unwrap_or_default();

    let mut sheets: Vec<&ZipEntry> = entries
        .iter()
        .filter(|entry| {
            entry.name.starts_with("xl/worksheets/sheet") && entry.name.ends_with(".xml")
        })
        .collect();
    if sheets.is_empty() {
        return Err("找不到工作表，可能不是 Excel 文档".to_string());
    }
    sheets.sort_by_key(|entry| {
        entry
            .name
            .trim_start_matches("xl/worksheets/sheet")
            .trim_end_matches(".xml")
            .parse::<usize>()
            .unwrap_or(0)
    });

    // 工作表名在 workbook.xml 里，顺序一般与 sheetN.xml 对应
    let names: Vec<String> = entries
        .iter()
        .find(|entry| entry.name == "xl/workbook.xml")
        .map(|entry| read_zip_entry(bytes, entry))
        .transpose()?
        .map(|data| {
            String::from_utf8_lossy(&data)
                .split("<sheet ")
                .skip(1)
                .filter_map(|part| {
                    part.split("name=\"")
                        .nth(1)
                        .and_then(|rest| rest.split('"').next())
                        .map(unescape_xml)
                })
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();

    let mut out = String::new();
    for (index, entry) in sheets.iter().enumerate() {
        let xml = read_zip_entry(bytes, entry)?;
        let rows = sheet_rows(&String::from_utf8_lossy(&xml), &shared);
        let table = rows_to_markdown(&rows);
        if table.trim().is_empty() {
            continue;
        }
        if sheets.len() > 1 {
            let name = names
                .get(index)
                .cloned()
                .unwrap_or_else(|| format!("工作表 {}", index + 1));
            out.push_str(&format!("## {name}\n\n"));
        }
        out.push_str(&table);
        out.push('\n');
    }
    if out.trim().is_empty() {
        return Err("工作表里没有可提取的内容".to_string());
    }
    Ok(out)
}

// ------------------------------------------------------------------ 统一入口

struct Converted {
    title: String,
    tags: Vec<String>,
    summary: String,
    body: String,
}

fn convert_file(path: &Path) -> Result<Converted, String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let fallback = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "导入的文档".to_string());
    let meta = fs::metadata(path).map_err(|e| format!("读取文件信息失败: {e}"))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "文件超过 {} MB，暂不支持导入",
            MAX_FILE_BYTES / 1024 / 1024
        ));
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
            })
        }
        "doc" | "xls" => {
            Err("旧版 .doc/.xls 暂不支持，请先在 Office 里另存为 .docx/.xlsx".to_string())
        }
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

fn summary_of(body: &str) -> String {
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

fn frontmatter(title: &str, tags: &[String], summary: &str, source: &str) -> String {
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

/// 把文件列表批量导入知识库（knowledge）或会议（meeting）目录
pub fn import_documents(
    conn: &Connection,
    root: &Path,
    doc_type: &str,
    paths: &[String],
    tags: &[String],
) -> Result<ImportResult, String> {
    let (folder, prefix) = folder_for(doc_type)?;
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
        let converted = match convert_file(path) {
            Ok(value) => value,
            Err(reason) => {
                skipped.push(SkippedFile {
                    path: path.to_string_lossy().to_string(),
                    reason,
                });
                continue;
            }
        };
        let mut doc_tags = tags.to_vec();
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
                &path.to_string_lossy()
            ),
            converted.title,
            if body.is_empty() {
                "（空文档）"
            } else {
                body
            }
        );
        let stem = workspace::sanitize_file_stem(&converted.title);
        let dest = unique_target(&target, &stem);
        if let Err(e) = fs::write(&dest, content) {
            skipped.push(SkippedFile {
                path: path.to_string_lossy().to_string(),
                reason: format!("写入失败: {e}"),
            });
            continue;
        }
        let name = dest
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        written.push(format!("{prefix}/{name}"));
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
    use super::*;

    fn stored_zip(files: &[(&str, &str)]) -> Vec<u8> {
        // 构造一个仅用 stored（method=0）的 zip，用于验证容器解析
        let mut local: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, content) in files {
            let offset = local.len() as u32;
            let data = content.as_bytes();
            let crc = 0u32;
            local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            local.extend_from_slice(&20u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&crc.to_le_bytes());
            local.extend_from_slice(&(data.len() as u32).to_le_bytes());
            local.extend_from_slice(&(data.len() as u32).to_le_bytes());
            local.extend_from_slice(&(name.len() as u16).to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(name.as_bytes());
            local.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = local.len() as u32;
        let mut out = local;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn docx_xml_keeps_paragraphs_and_tables() {
        let xml = r#"<w:document><w:body>
            <w:p><w:r><w:t>第一段</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:r><w:t xml:space="preserve">第二段 &amp; 结尾</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let text = docx_xml_to_text(xml);
        assert!(text.contains("第一段"));
        assert!(text.contains("A | B"), "表格单元格应以 | 分隔: {text}");
        assert!(text.contains("第二段 & 结尾"), "实体应被还原: {text}");
    }

    #[test]
    fn docx_reader_handles_stored_zip() {
        let bytes = stored_zip(&[("word/document.xml", "<w:p><w:r><w:t>你好</w:t></w:r></w:p>")]);
        assert_eq!(docx_to_markdown(&bytes).unwrap(), "你好");
    }

    /// 真实 Word 导出的是 deflate 压缩，必须验证解压分支而不是只看 stored
    #[test]
    fn docx_reader_handles_deflated_zip() {
        use flate2::write::DeflateEncoder;
        use flate2::Compression;
        use std::io::Write;

        let xml = "<w:p><w:r><w:t>压缩过的正文</w:t></w:r></w:p>";
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(xml.as_bytes()).unwrap();
        let compressed = encoder.finish().unwrap();

        let name = "word/document.xml";
        let mut local: Vec<u8> = Vec::new();
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&8u16.to_le_bytes()); // deflate
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u32.to_le_bytes());
        local.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        local.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        local.extend_from_slice(&compressed);

        let mut central: Vec<u8> = Vec::new();
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        central.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes()); // local offset = 0
        central.extend_from_slice(name.as_bytes());

        let cd_offset = local.len() as u32;
        let mut zip = local;
        zip.extend_from_slice(&central);
        zip.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&(central.len() as u32).to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());

        assert_eq!(docx_to_markdown(&zip).unwrap(), "压缩过的正文");
    }

    #[test]
    fn xlsx_reader_builds_markdown_table() {
        let sheet = r#"<worksheet><sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
            <row r="2"><c r="A2"><v>1</v></c><c r="B2" t="s"><v>2</v></c></row>
        </sheetData></worksheet>"#;
        let shared = r#"<sst><si><t>名称</t></si><si><t>数量</t></si><si><t>苹果</t></si></sst>"#;
        let bytes = stored_zip(&[
            ("xl/sharedStrings.xml", shared),
            ("xl/worksheets/sheet1.xml", sheet),
        ]);
        let text = xlsx_to_markdown(&bytes).unwrap();
        assert!(text.contains("| 名称 | 数量 |"), "{text}");
        assert!(text.contains("| 1 | 苹果 |"), "{text}");
    }

    #[test]
    fn xlsx_skips_self_closing_cells_and_rows() {
        let xml = r#"<sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"/><c r="C1" t="s"><v>1</v></c></row>
            <row r="2"/>
            <row r="3"><c r="A3"><v>9</v></c></row>
        </sheetData>"#;
        let shared = r#"<sst><si><t>左</t></si><si><t>右</t></si></sst>"#;
        let bytes = stored_zip(&[
            ("xl/sharedStrings.xml", shared),
            ("xl/worksheets/sheet1.xml", xml),
        ]);
        let text = xlsx_to_markdown(&bytes).unwrap();
        assert!(
            text.contains("| 左 |  | 右 |"),
            "空单元格不能吃掉后面的内容: {text}"
        );
        assert!(text.contains("| 9 |"), "{text}");
        // 自闭合空行不应把下一行的内容算成自己的
        assert!(!text.contains("| 9 |  | 右 |"), "{text}");
    }

    #[test]
    fn csv_becomes_table_and_escapes_pipes() {
        let text = csv_to_markdown("a,b\n1,\"x|y\"\n");
        assert!(text.contains("| a | b |"));
        assert!(text.contains("x\\|y"));
        // 纯表格文档的摘要不应该是表头本身
        assert_eq!(summary_of(&text), "");
    }

    #[test]
    fn summary_skips_table_rows() {
        let text = csv_to_markdown("名称,数量\n苹果,3\n");
        assert_eq!(summary_of(&text), "");
        assert_eq!(summary_of("# 标题\n\n正文摘要。"), "标题");
        assert_eq!(summary_of("- 列表项\n正文"), "列表项");
    }
}
