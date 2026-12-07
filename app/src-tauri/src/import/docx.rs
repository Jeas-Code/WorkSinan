use super::zip::{read_zip_entries, read_zip_entry, unescape_xml};

/// 从 document.xml 里抽取正文：`w:p` 为段落，`w:tc`/`w:tr` 拼成表格行
pub fn docx_xml_to_text(xml: &str) -> String {
    let bytes = xml.as_bytes();
    let mut out = String::new();
    let mut run = String::new();
    let mut in_text = false;
    // 表格里 paragraph 只代表「单元格内的一段」，不能像正文那样断行
    let mut table_depth = 0i32;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            let Some(rel_end) = bytes[index + 1..].iter().position(|&b| b == b'>') else {
                break;
            };
            let end = index + 1 + rel_end;
            let tag = &xml[index + 1..end];
            let name = tag
                .trim_start_matches('/')
                .split([' ', '/', '>'])
                .next()
                .unwrap_or("");
            let closing = tag.starts_with('/');
            let self_closing = tag.ends_with('/');
            match name {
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
                        while run.ends_with([' ', '\t', '\r', '\n']) {
                            run.pop();
                        }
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
        let next_lt = bytes[index..]
            .iter()
            .position(|&b| b == b'<')
            .map(|rel| index + rel)
            .unwrap_or(bytes.len());
        if in_text {
            run.push_str(&xml[index..next_lt]);
        }
        index = next_lt;
    }
    if !run.trim().is_empty() {
        out.push_str(&run);
    }
    let text = unescape_xml(&out);
    collapse_blank_lines(&text)
}

pub(super) fn collapse_blank_lines(text: &str) -> String {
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

pub(super) fn docx_to_markdown(bytes: &[u8]) -> Result<String, String> {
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

#[cfg(test)]
mod tests {
    use super::{docx_to_markdown, docx_xml_to_text};
    use crate::import::zip::stored_zip;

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
}
