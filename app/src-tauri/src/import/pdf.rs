//! 轻量纯文本 PDF 提取：基于纯 Rust 的 `pdf-extract` 读取文本层，
//! 适用于微信 / 飞书接收的常规排版 PDF（含中文 Type0 / ToUnicode CMap）。
//! 扫描件图片型 PDF 或加密 PDF 无可读文本层，会明确返回跳过原因，绝不静默丢内容或导致主进程 panic。

use std::panic::{self, AssertUnwindSafe};

use super::docx::collapse_blank_lines;

/// 从 PDF 原始字节中提取纯文本并整理为适合 Markdown 的段落格式
pub(super) fn pdf_to_markdown(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 5 || !bytes.starts_with(b"%PDF-") {
        return Err("不是有效的 PDF 文件（缺少 %PDF- 文件头）".to_string());
    }

    // pdf-extract 在遇到极端畸形 PDF 时可能内部 panic，用 catch_unwind 兜底隔离
    let extracted = panic::catch_unwind(AssertUnwindSafe(|| {
        pdf_extract::extract_text_from_mem(bytes)
    }))
    .map_err(|_| "PDF 结构异常，解析器未能处理该文件".to_string())?
    .map_err(|e| format!("解析 PDF 失败（可能已加密或格式受损）: {e}"))?;

    let normalized = clean_pdf_text(&extracted);
    if normalized.is_empty() {
        return Err("未从 PDF 中提取到可读文本（可能是扫描件图片型 PDF 或已加密）".to_string());
    }
    Ok(normalized)
}

fn clean_pdf_text(raw: &str) -> String {
    let unified = raw
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\u{000c}', "\n\n")
        .replace('\u{0000}', "");
    let trimmed_lines: Vec<&str> = unified.lines().map(str::trim_end).collect();
    collapse_blank_lines(&trimmed_lines.join("\n"))
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一份最小合法的单页 PDF（含纯文本流），用于零外部依赖的单元测试
    fn build_minimal_pdf(text: &str) -> Vec<u8> {
        let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n".to_string(),
            format!(
                "4 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
                stream.len()
            ),
            "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
        ];

        let mut buf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in &objects {
            offsets.push(buf.len());
            buf.extend_from_slice(obj.as_bytes());
        }
        let xref_pos = buf.len();
        buf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            buf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        buf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        buf
    }

    #[test]
    fn rejects_invalid_pdf_header() {
        let err = pdf_to_markdown(b"not a pdf").unwrap_err();
        assert!(err.contains("%PDF-"));
    }

    #[test]
    fn extracts_plain_text_from_minimal_pdf() {
        let bytes = build_minimal_pdf("Hello WorkSinan PDF");
        let text = pdf_to_markdown(&bytes).expect("最小合法 PDF 应能提取正文");
        assert!(text.contains("Hello WorkSinan PDF"));
    }
}
