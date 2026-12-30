//! 轻量纯文本 PDF 提取：基于纯 Rust 的 `pdf-extract` 读取文本层，
//! 适用于微信 / 飞书接收的常规排版 PDF（含中文 Type0 / ToUnicode CMap）。
//! 扫描件图片型 PDF 或加密 PDF 无可读文本层，会明确返回跳过原因，绝不静默丢内容或导致主进程 panic。

use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use super::docx::collapse_blank_lines;

const PDF_EXTRACT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_STUCK_PDF_THREADS: usize = 4;
const PDF_STATE_RUNNING: u8 = 0;
const PDF_STATE_FINISHED: u8 = 1;
const PDF_STATE_TIMED_OUT: u8 = 2;
static STUCK_PDF_THREADS: AtomicUsize = AtomicUsize::new(0);

/// 从 PDF 原始字节中提取纯文本并整理为适合 Markdown 的段落格式
pub(super) fn pdf_to_markdown(bytes: &[u8]) -> Result<String, String> {
    pdf_to_markdown_with_timeout(bytes, PDF_EXTRACT_TIMEOUT)
}

pub(super) fn pdf_to_markdown_with_timeout(
    bytes: &[u8],
    timeout: Duration,
) -> Result<String, String> {
    if bytes.len() < 5 || !bytes.starts_with(b"%PDF-") {
        return Err("不是有效的 PDF 文件（缺少 %PDF- 文件头）".to_string());
    }
    if STUCK_PDF_THREADS.load(Ordering::SeqCst) >= MAX_STUCK_PDF_THREADS {
        return Err("当前已有多个复杂 PDF 解析超时未退出，为避免卡顿已暂时跳过该 PDF".to_string());
    }

    let owned_bytes = bytes.to_vec();
    let (tx, rx) = mpsc::channel();
    let state = Arc::new(AtomicU8::new(PDF_STATE_RUNNING));
    let state_worker = state.clone();

    std::thread::spawn(move || {
        // pdf-extract 在遇到极端畸形 PDF 时可能内部 panic，用 catch_unwind 兜底隔离
        let res = panic::catch_unwind(AssertUnwindSafe(|| {
            pdf_extract::extract_text_from_mem_by_pages(&owned_bytes)
        }))
        .map_err(|_| "PDF 结构异常，解析器未能处理该文件".to_string())
        .and_then(|inner| inner.map_err(|e| format!("解析 PDF 失败（可能已加密或格式受损）: {e}")));
        if state_worker
            .compare_exchange(
                PDF_STATE_RUNNING,
                PDF_STATE_FINISHED,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
        {
            let _ = tx.send(res);
        } else {
            STUCK_PDF_THREADS.fetch_sub(1, Ordering::SeqCst);
        }
    });

    let extracted = match rx.recv_timeout(timeout) {
        Ok(res) => res?,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            STUCK_PDF_THREADS.fetch_add(1, Ordering::SeqCst);
            if state
                .compare_exchange(
                    PDF_STATE_RUNNING,
                    PDF_STATE_TIMED_OUT,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                )
                .is_err()
            {
                // Worker already transitioned to FINISHED and will not decrement
                STUCK_PDF_THREADS.fetch_sub(1, Ordering::SeqCst);
            }
            return Err(format!(
                "解析 PDF 超时（超过 {} 秒，可能为复杂矢量图或扫描件），已自动跳过",
                timeout.as_secs().max(1)
            ));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err("PDF 解析线程意外中断".to_string());
        }
    };

    let normalized = pages(&extracted);
    if normalized.is_empty() {
        return Err("未从 PDF 中提取到可读文本（可能是扫描件图片型 PDF 或已加密）".to_string());
    }
    Ok(normalized)
}

fn pages(input: &[String]) -> String {
    if input.iter().all(|s| clean_pdf_text(s).is_empty()) {
        return String::new();
    }
    input
        .iter()
        .enumerate()
        .map(|(i, raw)| {
            let text = clean_pdf_text(raw);
            format!(
                "### 第 {} 页\n\n{}",
                i + 1,
                if text.is_empty() {
                    "> 未完整读取：本页需要本地 OCR"
                } else {
                    &text
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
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
    fn mixed_pdf_exposes_unread_page_six() {
        let mut input = vec!["原始证据".to_string(); 7];
        input[5].clear();
        let text = pages(&input);
        assert!(text.contains("第 6 页\n\n> 未完整读取"));
        assert!(text.contains("第 7 页\n\n原始证据"));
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
