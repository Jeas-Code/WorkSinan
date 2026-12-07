//! 任务附件：把待办里拖入 / 粘贴的图片与文件落到工作区，并在派发时交给 AI。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::db::Attachment;

/// 单个附件上限。附件会以 base64 经 IPC 从前端传进来，再大就明显拖慢界面了。
pub const MAX_ATTACHMENT_BYTES: u64 = 50 * 1024 * 1024;
/// 图片预览上限：超过这个体积只在产物目录里看
pub const MAX_IMAGE_PREVIEW_BYTES: u64 = 12 * 1024 * 1024;
/// 文本附件预览上限
pub const MAX_TEXT_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;

/// 前端提交的附件：要么给本地路径（文件选择器选中的），要么给 base64 内容（粘贴 / 拖拽）
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentInput {
    pub name: Option<String>,
    pub path: Option<String>,
    pub data_base64: Option<String>,
}

pub fn attachment_root(root: &Path) -> PathBuf {
    root.join("data").join("attachments")
}

pub fn dir_for(root: &Path, task_id: &str) -> PathBuf {
    attachment_root(root).join(sanitize_task_id(task_id))
}

/// 任务 ID 会被直接拼进目录名，只保留安全字符
fn sanitize_task_id(task_id: &str) -> String {
    let cleaned: String = task_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if cleaned.is_empty() {
        "task".to_string()
    } else {
        cleaned
    }
}

/// 文件名只保留最后一段，去掉路径分隔符与控制字符，长度限制 80（保留扩展名）
pub fn sanitize_file_name(raw: &str) -> String {
    let base = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim()
        .trim_start_matches('.');
    let mut out = String::new();
    for ch in base.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => continue,
            _ => out.push(ch),
        }
    }
    let out = out.trim();
    if out.is_empty() {
        return "attachment".to_string();
    }
    let chars: Vec<char> = out.chars().collect();
    if chars.len() <= 80 {
        return out.to_string();
    }
    // 超长时保留扩展名，避免附件变成无法识别的文件
    let ext = Path::new(out)
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_default();
    let keep = 80 - ext.chars().count().min(10) - 1;
    let stem: String = chars.into_iter().take(keep).collect();
    if ext.is_empty() {
        stem
    } else {
        format!("{stem}.{ext}")
    }
}

pub fn kind_of(name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "avif" => "image",
        "md" | "markdown" | "txt" | "log" | "csv" | "tsv" | "json" | "jsonl" | "yaml" | "yml"
        | "toml" | "xml" | "html" | "htm" | "css" | "js" | "ts" | "tsx" | "jsx" | "rs" | "py"
        | "sh" | "ps1" | "sql" => "text",
        _ => "binary",
    }
}

fn unique_name(dir: &Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "attachment".to_string());
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    for index in 2..10_000 {
        let candidate = if ext.is_empty() {
            format!("{stem}-{index}")
        } else {
            format!("{stem}-{index}.{ext}")
        };
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    name.to_string()
}

/// 简版 base64 解码：只处理标准字母表，容忍 data URL 前缀与换行
pub fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let raw = match text.find(',') {
        Some(pos) if text[..pos].contains("base64") => &text[pos + 1..],
        _ => text,
    };
    let mut buf: Vec<u8> = Vec::with_capacity(raw.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for ch in raw.bytes() {
        let value = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return Err("附件内容不是合法的 base64".to_string()),
        } as u32;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            buf.push((acc >> bits) as u8);
        }
    }
    Ok(buf)
}

fn write_one(
    root: &Path,
    task_id: &str,
    existing: &mut Vec<Attachment>,
    input: AttachmentInput,
) -> Result<(), String> {
    let dir = dir_for(root, task_id);
    fs::create_dir_all(&dir).map_err(|e| format!("创建附件目录失败: {e}"))?;

    let (raw_name, bytes) = if let Some(path) = input.path.as_deref().map(str::trim) {
        if path.is_empty() {
            return Err("附件路径为空".to_string());
        }
        let src = PathBuf::from(path);
        let meta = fs::metadata(&src).map_err(|_| format!("附件不存在：{path}"))?;
        if !meta.is_file() {
            return Err(format!("只支持上传文件，不能是文件夹：{path}"));
        }
        if meta.len() > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "附件超过 {} MB 上限：{path}",
                MAX_ATTACHMENT_BYTES / 1024 / 1024
            ));
        }
        let name = input
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| {
                src.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "attachment".to_string())
            });
        let bytes = fs::read(&src).map_err(|e| format!("读取附件失败: {e}"))?;
        (name, bytes)
    } else if let Some(data) = input.data_base64.as_deref() {
        let bytes = base64_decode(data)?;
        if bytes.is_empty() {
            return Err("粘贴的内容为空，无法作为附件保存".to_string());
        }
        if bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "附件超过 {} MB 上限",
                MAX_ATTACHMENT_BYTES / 1024 / 1024
            ));
        }
        let name = input
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "粘贴的图片.png".to_string());
        (name, bytes)
    } else {
        return Err("附件缺少内容".to_string());
    };

    let save_name = unique_name(&dir, &sanitize_file_name(&raw_name));
    let target = dir.join(&save_name);
    fs::write(&target, &bytes).map_err(|e| format!("保存附件失败: {e}"))?;

    let rel_path = format!(
        "data/attachments/{}/{}",
        sanitize_task_id(task_id),
        save_name
    );
    let attachment = Attachment {
        id: uuid::Uuid::new_v4().to_string(),
        name: save_name,
        rel_path,
        size: bytes.len() as u64,
        kind: kind_of(&raw_name).to_string(),
    };
    existing.push(attachment);
    Ok(())
}

/// 追加附件并返回完整清单（先写文件，全部成功后再交给调用方落库）
pub fn add_attachments(
    root: &Path,
    task_id: &str,
    existing: &[Attachment],
    inputs: Vec<AttachmentInput>,
) -> Result<(Vec<Attachment>, usize), String> {
    let mut list = existing.to_vec();
    let mut saved = 0usize;
    for input in inputs {
        write_one(root, task_id, &mut list, input)?;
        saved += 1;
    }
    Ok((list, saved))
}

pub fn absolute_path(root: &Path, attachment: &Attachment) -> PathBuf {
    root.join(
        attachment
            .rel_path
            .replace('/', std::path::MAIN_SEPARATOR_STR),
    )
}

pub fn remove_attachment(root: &Path, attachment: &Attachment) {
    let path = absolute_path(root, attachment);
    // 附件只在自己的目录里，删除失败（被占用）不该阻断清单更新
    let _ = fs::remove_file(path);
}

fn image_mime(name: &str) -> &'static str {
    match Path::new(name)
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
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        _ => "image/png",
    }
}

pub fn base64_encode(bytes: &[u8]) -> String {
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

/// 读取附件用于预览：图片返回 data URL，文本返回原文，二进制给出明确提示
pub fn read_attachment(root: &Path, attachment: &Attachment) -> Result<String, String> {
    let path = absolute_path(root, attachment);
    let meta = fs::metadata(&path).map_err(|_| format!("附件不存在：{}", attachment.name))?;
    if !meta.is_file() {
        return Err("只支持预览文件附件".to_string());
    }
    if attachment.kind == "image" {
        if meta.len() > MAX_IMAGE_PREVIEW_BYTES {
            return Err("图片超过 12MB，请打开工作区附件目录查看".to_string());
        }
        let bytes = fs::read(&path).map_err(|e| format!("读取附件失败: {e}"))?;
        return Ok(format!(
            "data:{};base64,{}",
            image_mime(&attachment.name),
            base64_encode(&bytes)
        ));
    }
    if attachment.kind == "binary" {
        return Err("该附件类型不支持预览，可直接复制并粘贴到 AI 工具".to_string());
    }
    if meta.len() > MAX_TEXT_PREVIEW_BYTES {
        return Err("文本附件超过 2MB，请打开工作区附件目录查看".to_string());
    }
    let bytes = fs::read(&path).map_err(|e| format!("读取附件失败: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

/// 把附件真实文件写进系统剪贴板（供任务卡片/详情「复制附件」按钮单独粘贴文件本体）。
///
/// Windows 下同时写入 `CF_HDROP`（文件本体，AI 客户端会当成附件）与 `CF_UNICODETEXT`
/// （未传 `text` 时退化为路径清单，便于纯文本终端粘贴）。
/// 注意：桌面任务派发时禁止把 Prompt 文本通过本函数与 `CF_HDROP` 同时写入，否则 Electron /
/// Chromium / WebView2 客户端在 `Ctrl+V` 时会优先消费 `CF_HDROP` 并拦截默认文本粘贴，导致
/// Prompt 全部丢失。
#[cfg(target_os = "windows")]
pub fn copy_files_to_clipboard(paths: &[PathBuf], text: Option<&str>) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    if paths.is_empty() {
        return Err("没有可复制的附件".to_string());
    }

    let mut list: Vec<u16> = Vec::new();
    for path in paths {
        for unit in path.as_os_str().encode_wide() {
            list.push(unit);
        }
        list.push(0);
    }
    list.push(0);

    // DROPFILES: pFiles(u32) pt.x(i32) pt.y(i32) fNC(i32) fWide(i32) = 20 字节
    let header_size = 20usize;
    let total = header_size + list.len() * 2;
    let mut buffer: Vec<u8> = vec![0u8; total];
    buffer[0..4].copy_from_slice(&(header_size as u32).to_le_bytes());
    buffer[16..20].copy_from_slice(&1i32.to_le_bytes());
    for (index, unit) in list.iter().enumerate() {
        let offset = header_size + index * 2;
        buffer[offset..offset + 2].copy_from_slice(&unit.to_le_bytes());
    }

    let mut text: Vec<u16> = match text {
        Some(value) => value.encode_utf16().collect(),
        None => {
            let mut list = Vec::new();
            for path in paths {
                for unit in path.as_os_str().encode_wide() {
                    list.push(unit);
                }
                list.push('\r' as u16);
                list.push('\n' as u16);
            }
            list
        }
    };
    text.push(0);

    unsafe {
        let mut opened = false;
        for _ in 0..6 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        if !opened {
            return Err("剪贴板被其它程序占用，请稍后重试".to_string());
        }
        EmptyClipboard();

        let drop_handle = alloc_and_fill(&buffer);
        let text_handle = alloc_and_fill(
            &text
                .iter()
                .flat_map(|unit| unit.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        let mut failed = false;
        match drop_handle {
            Some(handle) => {
                if SetClipboardData(CF_HDROP, handle).is_null() {
                    failed = true;
                }
            }
            None => failed = true,
        }
        match text_handle {
            Some(handle) => {
                if SetClipboardData(CF_UNICODETEXT, handle).is_null() {
                    failed = true;
                }
            }
            None => failed = true,
        }
        CloseClipboard();
        if failed {
            return Err("写入剪贴板失败".to_string());
        }
    }
    Ok(())
}

/// 申请可移动全局内存并写入字节；调用方负责交回系统（SetClipboardData 成功后不能再 free）
#[cfg(target_os = "windows")]
unsafe fn alloc_and_fill(bytes: &[u8]) -> Option<*mut core::ffi::c_void> {
    let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if handle.is_null() {
        return None;
    }
    let locked = GlobalLock(handle);
    if locked.is_null() {
        GlobalFree(handle);
        return None;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), locked as *mut u8, bytes.len());
    GlobalUnlock(handle);
    Some(handle)
}

#[cfg(not(target_os = "windows"))]
pub fn copy_files_to_clipboard(_paths: &[PathBuf], _text: Option<&str>) -> Result<(), String> {
    Err("当前系统暂不支持复制文件到剪贴板".to_string())
}

#[cfg(target_os = "windows")]
const GMEM_MOVEABLE: u32 = 0x0002;
#[cfg(target_os = "windows")]
const CF_HDROP: u32 = 15;
#[cfg(target_os = "windows")]
const CF_UNICODETEXT: u32 = 13;

#[cfg(target_os = "windows")]
#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd: *mut core::ffi::c_void) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn CloseClipboard() -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut core::ffi::c_void;
    fn GlobalLock(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalUnlock(mem: *mut core::ffi::c_void) -> i32;
    fn GlobalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_binary() {
        let data = b"\x00\x01\xffhello";
        let encoded = base64_encode(data);
        assert_eq!(base64_decode(&encoded).unwrap(), data);
    }

    #[test]
    fn base64_accepts_data_url_prefix() {
        let decoded = base64_decode("data:image/png;base64,aGVsbG8=").unwrap();
        assert_eq!(decoded, b"hello");
    }

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(sanitize_file_name("C:\\tmp\\a:b*c.png"), "abc.png");
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("   "), "attachment");
    }

    #[test]
    fn attachments_are_saved_and_deduplicated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let first = add_attachments(
            root,
            "task-1",
            &[],
            vec![AttachmentInput {
                name: Some("图 1.png".to_string()),
                path: None,
                data_base64: Some(base64_encode(b"png")),
            }],
        )
        .unwrap();
        assert_eq!(first.1, 1);
        let second = add_attachments(
            root,
            "task-1",
            &first.0,
            vec![AttachmentInput {
                name: Some("图 1.png".to_string()),
                path: None,
                data_base64: Some(base64_encode(b"png2")),
            }],
        )
        .unwrap();
        assert_eq!(second.0.len(), 2);
        assert_eq!(second.0[1].name, "图 1-2.png", "重名附件要自动追加序号");
        assert!(absolute_path(root, &second.0[0]).exists());
    }

    #[test]
    fn image_attachment_reads_as_data_url() {
        let dir = tempfile::tempdir().unwrap();
        let (list, _) = add_attachments(
            dir.path(),
            "task-2",
            &[],
            vec![AttachmentInput {
                name: Some("shot.png".to_string()),
                path: None,
                data_base64: Some(base64_encode(b"abc")),
            }],
        )
        .unwrap();
        let text = read_attachment(dir.path(), &list[0]).unwrap();
        assert!(text.starts_with("data:image/png;base64,"));
    }
}
