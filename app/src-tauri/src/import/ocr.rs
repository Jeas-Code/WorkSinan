//! 图片与扫描件 PDF 的轻量 OCR 文本提取：
//! 1. 本地优先：若本机已安装 `tesseract`（及可选 `pdftoppm`），自动离线提取中英文文字进入 FTS5；
//! 2. 云端视觉兜底：在知识库/会议文档中点击「OCR 识字」时，可调用已配置的 `cloud_llm` 多模态视觉能力识别截图/扫描件。

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::json;

use crate::cloud_llm::{self, CloudLlmConfig};

fn run_hidden(mut cmd: Command) -> std::io::Result<std::process::Output> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.output()
}

/// 尝试调用本机 `tesseract` 对单张图片做离线 OCR（优先 `chi_sim+eng`，失败回退 `eng`）
pub(crate) fn ocr_image_local(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    for langs in ["chi_sim+eng", "eng"] {
        let mut cmd = Command::new("tesseract");
        cmd.arg(path).arg("stdout").args(["-l", langs]);
        if let Ok(out) = run_hidden(cmd) {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}

/// 尝试使用 `pdftoppm` + `tesseract` 对扫描件 PDF 分批离线 OCR
pub(crate) fn ocr_pdf_local(path: &Path) -> Option<String> {
    ocr_range(path, 1, 32)
}
pub(crate) fn ocr_range(path: &Path, first: usize, last: usize) -> Option<String> {
    if !path.is_file() || first == 0 || last < first || last - first >= 32 {
        return None;
    }
    let tmp_dir = std::env::temp_dir().join(format!("wsn-pdf-ocr-{}", uuid::Uuid::new_v4()));
    if fs::create_dir_all(&tmp_dir).is_err() {
        return None;
    }
    let prefix = tmp_dir.join("page");
    let mut ppm = Command::new("pdftoppm");
    ppm.args([
        "-png",
        "-r",
        "150",
        "-scale-to",
        "2200",
        "-f",
        &first.to_string(),
        "-l",
        &last.to_string(),
    ])
    .arg(path)
    .arg(&prefix);
    let ok = run_hidden(ppm).map(|o| o.status.success()).unwrap_or(false);
    if !ok {
        let _ = fs::remove_dir_all(&tmp_dir);
        return None;
    }

    let mut pages: Vec<_> = fs::read_dir(&tmp_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("png"))
        .collect();
    pages.sort();

    let mut sections = Vec::new();
    for page in &pages {
        let n = page
            .file_stem()?
            .to_str()?
            .rsplit('-')
            .next()?
            .parse::<usize>()
            .ok()?;
        if let Some(text) = ocr_image_local(page) {
            sections.push(format!("### 第 {} 页\n\n{}", n, text));
        } else {
            sections.push(format!("### 第 {n} 页\n\n> 未完整读取：本页文字识别失败"));
        }
    }
    let _ = fs::remove_dir_all(&tmp_dir);
    if sections.is_empty() {
        None
    } else {
        Some(sections.join("\n\n"))
    }
}

/// 使用已配置的云端视觉大模型识别图片文字与结构化内容
pub(crate) async fn ocr_image_with_cloud(
    cfg: &CloudLlmConfig,
    data_url: &str,
    title: &str,
) -> Result<String, String> {
    if !cfg.is_chat_ready() {
        return Err(
            "未检测到本地 Tesseract，且尚未配置云端大模型，请先前往「系统设置 → 云端大模型」完成配置"
                .to_string(),
        );
    }
    let prompt = format!(
        "请作为专业 OCR 助手，完整、准确地转录图片「{title}」中的全部文字、表格（用 Markdown 表格）与关键条目。\
只输出识别出的正文内容，不要添加多余寒暄；若图片无文字，请简要描述画面关键信息。"
    );
    let messages = vec![json!({
        "role": "user",
        "content": [
            { "type": "text", "text": prompt },
            { "type": "image_url", "image_url": { "url": data_url } }
        ]
    })];
    let step =
        cloud_llm::chat_step_with_tools_for_tier(cfg, cloud_llm::ModelTier::Vision, &messages, &[])
            .await?;
    let trimmed = step.content.trim().to_string();
    if trimmed.is_empty() {
        return Err("视觉模型未返回识别内容".to_string());
    }
    Ok(trimmed)
}
