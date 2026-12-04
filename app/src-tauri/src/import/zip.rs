use std::io::Read;

use flate2::read::DeflateDecoder;

pub(super) struct ZipEntry {
    pub(super) name: String,
    pub(super) method: u16,
    pub(super) compressed_size: usize,
    pub(super) local_offset: usize,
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

pub(super) fn read_zip_entries(bytes: &[u8]) -> Result<Vec<ZipEntry>, String> {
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

pub(super) fn read_zip_entry(bytes: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, String> {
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
pub(super) fn unescape_xml(text: &str) -> String {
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

#[cfg(test)]
pub(super) fn stored_zip(files: &[(&str, &str)]) -> Vec<u8> {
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
