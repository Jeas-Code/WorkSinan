use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::config::ToolDef;
use crate::db::{self, Task};

pub fn output_dir_for(workspace_root: &Path, task_id: &str) -> PathBuf {
    workspace_root.join("outputs").join(task_id)
}

pub(crate) fn append_log(path: &Path, line: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

pub(crate) fn context_file_name(tool: &ToolDef) -> String {
    let configured = tool
        .context_file
        .clone()
        .unwrap_or_else(|| "AGENTS.md".to_string());
    Path::new(&configured)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "AGENTS.md".to_string())
}

/// 工作目录清单最多递归的层数与条目数。
/// 上下文文件会整体交给 AI，不能把大型仓库全部展开，只列足够定位文件的浅层结构。
const WORK_DIR_MAX_DEPTH: usize = 3;
const WORK_DIR_MAX_ENTRIES: usize = 300;

/// 关联文档内联写入上下文文件的字符预算，防止多篇长文档撑爆 AI 上下文窗口。
pub(crate) const CONTEXT_DOCS_MAX_CHARS: usize = 36_000;
pub(crate) const SINGLE_DOC_MAX_CHARS: usize = 12_000;
const MIN_INLINE_DOC_CHARS: usize = 400;

/// 可读附件（文本 / CSV / Word / Excel）内联写入上下文文件的字符预算。
pub(crate) const ATTACHMENTS_MAX_CHARS: usize = 24_000;
pub(crate) const SINGLE_ATTACHMENT_MAX_CHARS: usize = 8_000;
const MIN_INLINE_ATTACHMENT_CHARS: usize = 400;

/// 任务上下文分级档位：按任务复杂度与是否为返工轮次动态控制 Token 预算。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextProfile {
    /// 轻量档：适用于打回返工、数据清洗、巡检、日报汇总等，只保留紧要摘要与大纲，按需走 MCP 读全文。
    Light,
    /// 标准档：常规开发与分析任务的默认均衡预算。
    Standard,
    /// 深度档：架构设计、深度业务规范、多文档验收与代码审计，启用完整预算。
    Deep,
}

#[derive(Debug, Clone, Copy)]
struct ContextBudget {
    work_dir_max_entries: usize,
    memory_max_chars: usize,
    docs_max_chars: usize,
    single_doc_max_chars: usize,
    attachments_max_chars: usize,
    single_attachment_max_chars: usize,
    auto_recall_cap: usize,
    similar_cases_limit: usize,
    include_user_profile: bool,
}

impl ContextProfile {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Light => "light（轻量省流）",
            Self::Standard => "standard（标准均衡）",
            Self::Deep => "deep（深度全量）",
        }
    }

    pub(crate) fn infer(task: &Task) -> Self {
        if task.rework_count > 0 {
            return Self::Light;
        }
        let combined = format!("{} {}", task.title, task.tags.join(" ")).to_lowercase();
        let deep_markers = [
            "架构", "深度", "规范", "spec", "重构", "deep", "验收", "评审", "审计", "方案",
        ];
        if task.context_doc_ids.len() >= 3 || deep_markers.iter().any(|k| combined.contains(k)) {
            return Self::Deep;
        }
        let light_markers = [
            "清洗", "巡检", "日报", "摘要", "整理", "light", "triage", "简报", "核对",
        ];
        if light_markers.iter().any(|k| combined.contains(k)) {
            return Self::Light;
        }
        Self::Standard
    }

    fn budget(self) -> ContextBudget {
        match self {
            Self::Light => ContextBudget {
                work_dir_max_entries: 80,
                memory_max_chars: 2_000,
                docs_max_chars: 6_000,
                single_doc_max_chars: 2_500,
                attachments_max_chars: 6_000,
                single_attachment_max_chars: 3_000,
                auto_recall_cap: 1,
                similar_cases_limit: 0,
                include_user_profile: false,
            },
            Self::Standard => ContextBudget {
                work_dir_max_entries: 200,
                memory_max_chars: 5_000,
                docs_max_chars: 24_000,
                single_doc_max_chars: 8_000,
                attachments_max_chars: 16_000,
                single_attachment_max_chars: 6_000,
                auto_recall_cap: 3,
                similar_cases_limit: 1,
                include_user_profile: true,
            },
            Self::Deep => ContextBudget {
                work_dir_max_entries: WORK_DIR_MAX_ENTRIES,
                memory_max_chars: 8_000,
                docs_max_chars: CONTEXT_DOCS_MAX_CHARS,
                single_doc_max_chars: SINGLE_DOC_MAX_CHARS,
                attachments_max_chars: ATTACHMENTS_MAX_CHARS,
                single_attachment_max_chars: SINGLE_ATTACHMENT_MAX_CHARS,
                auto_recall_cap: 3,
                similar_cases_limit: 2,
                include_user_profile: true,
            },
        }
    }
}

fn strip_frontmatter(raw: &str) -> &str {
    let trimmed = raw.trim_start();
    if let Some(rest) = trimmed.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            return rest[end + 4..].trim_start_matches(['\n', '\r']);
        }
    }
    trimmed
}

fn extract_markdown_outline(content: &str, max_headings: usize) -> Vec<String> {
    let mut headings = Vec::new();
    let mut in_fence = false;
    for line in strip_frontmatter(content).lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed.starts_with("# ") || trimmed.starts_with("## ") || trimmed.starts_with("### ") {
            headings.push(trimmed.to_string());
            if headings.len() >= max_headings {
                break;
            }
        }
    }
    headings
}

fn extract_summary_line(content: &str, max_chars: usize) -> String {
    for line in strip_frontmatter(content).lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') && !trimmed.starts_with("<!--") {
            let clean = trimmed.trim_start_matches(['-', '*', '>']).trim();
            let mut summary: String = clean.chars().take(max_chars).collect();
            if clean.chars().count() > max_chars {
                summary.push('…');
            }
            return summary;
        }
    }
    String::new()
}

fn absolute_doc_path(workspace_root: Option<&Path>, rel_path: &str) -> Option<PathBuf> {
    let root = workspace_root?;
    if rel_path.is_empty() {
        return None;
    }
    Some(root.join("data").join(rel_path))
}

fn collect_work_dir_entries(
    dir: &Path,
    base: &Path,
    depth: usize,
    max_entries: usize,
    entries: &mut Vec<String>,
    truncated: &mut bool,
) {
    if *truncated || depth >= WORK_DIR_MAX_DEPTH {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<PathBuf> = read.flatten().map(|entry| entry.path()).collect();
    items.sort();
    for path in items {
        if entries.len() >= max_entries {
            *truncated = true;
            return;
        }
        let is_dir = path.is_dir();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        // 跳过 .git / node_modules / target 等与任务无关且体量巨大的目录
        if is_dir && crate::import::skip_dir_name(&name) {
            continue;
        }
        let rel = path.strip_prefix(base).unwrap_or(&path);
        let mut text = rel
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if is_dir {
            text.push('/');
        }
        entries.push(text);
        if is_dir {
            collect_work_dir_entries(&path, base, depth + 1, max_entries, entries, truncated);
        }
    }
}

/// 生成工作目录的文件清单，让 AI 无需先执行 ls 也能知道目录里有什么。
fn work_dir_overview(work_dir: &Path, max_entries: usize) -> String {
    if !work_dir.is_dir() {
        return "（目录不存在或不可访问）\n".to_string();
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    collect_work_dir_entries(
        work_dir,
        work_dir,
        0,
        max_entries,
        &mut entries,
        &mut truncated,
    );
    let mut out = String::new();
    if entries.is_empty() {
        out.push_str("（目录为空）\n");
    } else {
        out.push_str(&format!(
            "以下清单最多列出 {WORK_DIR_MAX_DEPTH} 层、{max_entries} 项，仅用于快速了解目录结构；需要正文或更深层文件时，请按路径直接读取。\n\n"
        ));
        for entry in &entries {
            out.push_str(&format!("- {entry}\n"));
        }
        if truncated {
            out.push_str(&format!(
                "\n（条目超过 {max_entries} 项，已截断；请直接在目录中检索剩余文件）\n"
            ));
        }
    }
    out
}

#[cfg(test)]
pub(crate) fn build_context_content(
    task: &Task,
    docs: &[(String, String, String)],
    workspace_root: Option<&Path>,
) -> String {
    build_context_content_with_profile(task, docs, workspace_root, ContextProfile::Deep)
}

pub(crate) fn build_context_content_with_profile(
    task: &Task,
    docs: &[(String, String, String)],
    workspace_root: Option<&Path>,
    profile: ContextProfile,
) -> String {
    let budget = profile.budget();
    let mut out = String::new();
    out.push_str("# WorkSinan 任务上下文\n\n");
    out.push_str("## 任务信息\n\n");
    out.push_str(&format!("- 任务 ID: {}\n", task.id));
    out.push_str(&format!("- 任务标题: {}\n", task.title));
    out.push_str(&format!("- 上下文档位: {}\n", profile.label()));
    out.push_str(&format!("- 创建时间: {}\n", task.created_at));
    out.push_str(&format!(
        "- 自动执行: {}\n",
        if task.auto_run { "是" } else { "否" }
    ));
    if !task.tags.is_empty() {
        out.push_str(&format!("- 标签: {}\n", task.tags.join(" / ")));
    }
    if task.rework_count > 0 {
        out.push_str(&format!(
            "- 返工轮次: 第 {}/{} 次审查打回返工（已自动启用增量精简上下文）\n",
            task.rework_count, task.max_reworks
        ));
    }
    out.push_str("\n## 任务描述\n\n");
    if task.description.trim().is_empty() {
        out.push_str("（未填写详细描述）\n");
    } else {
        out.push_str(task.description.trim());
        out.push('\n');
    }
    // 审核打回后重新派发时，AI 必须知道上一轮为什么没通过，否则容易原样再交一遍
    if let Some(note) = task
        .review_note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
    {
        out.push_str("\n## 上次审核意见（打回原因）\n\n");
        out.push_str(note);
        out.push('\n');
    }
    if let Some(answer) = task
        .clarification_answer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push_str("\n## 用户对澄清问题的最新回复\n\n");
        out.push_str(answer);
        out.push('\n');
    }
    out.push_str("\n## 本地工作目录\n\n");
    match task.work_dir.as_deref() {
        Some(dir) => {
            out.push_str(&format!("- 路径: {dir}\n"));
            out.push_str("- 用途: 本次任务以该目录为 AI 工作目录，可检索资料并按任务要求修改其中的项目文件。\n");
            out.push_str("- 约束: 只改动与任务相关的内容，不要删除或重写无关文件。\n\n");
            out.push_str("### 目录内容概览\n\n");
            out.push_str(&work_dir_overview(
                Path::new(dir),
                budget.work_dir_max_entries,
            ));
            if let Some(root) = workspace_root {
                let memory = crate::memory::read_project_memory_with_budget(
                    root,
                    dir,
                    budget.memory_max_chars,
                );
                if !memory.is_empty() {
                    out.push_str("\n## 项目长期记忆（MEMORY.md）\n\n");
                    out.push_str(&memory);
                    out.push('\n');
                }
            }
        }
        None => out.push_str("（本次任务未指定本地工作目录）\n"),
    }
    if budget.include_user_profile {
        if let Some(root) = workspace_root {
            let profile_text = crate::memory::read_user_profile_for_context(root);
            if !profile_text.is_empty() {
                out.push_str("\n## 个人工作画像与偏好（全局）\n\n");
                out.push_str(&profile_text);
                out.push('\n');
            }
        }
    }
    out.push_str("\n## 关联知识库 / 会议文档\n\n");
    if docs.is_empty() {
        out.push_str(
            "（本次任务未关联文档；如需查阅历史资料，可通过 MCP `search_workspace_docs` 检索并用 `read_workspace_doc` 读取原文。）\n",
        );
    } else {
        let docs_max_chars = budget.docs_max_chars;
        let single_doc_max_chars = budget.single_doc_max_chars;
        let mut remaining_chars = docs_max_chars;
        for (rel_path, title, content) in docs {
            out.push_str(&format!("### {title}\n\n"));
            if !rel_path.is_empty() {
                out.push_str(&format!("> 来源: {rel_path}\n"));
                if let Some(abs) = absolute_doc_path(workspace_root, rel_path) {
                    out.push_str(&format!("> 路径: {}\n", abs.display()));
                }
                out.push('\n');
            }
            let trimmed = content.trim();
            let total_chars = trimmed.chars().count();
            if remaining_chars < MIN_INLINE_DOC_CHARS {
                // 总预算耗尽时降级为紧凑索引卡片，避免撑爆上下文窗口
                let summary = extract_summary_line(trimmed, 160);
                if !summary.is_empty() {
                    out.push_str(&format!("- 摘要: {summary}\n"));
                }
                let outline = extract_markdown_outline(trimmed, 8);
                if !outline.is_empty() {
                    out.push_str("- 标题大纲:\n");
                    for heading in outline {
                        out.push_str(&format!("  - {heading}\n"));
                    }
                }
                out.push_str(&format!(
                    "\n（受总上下文预算上限 {docs_max_chars} 字符限制，该文档未内联正文，共 {total_chars} 字符；如需全文请调用 MCP `read_workspace_doc(\"{rel_path}\")` 或按上方路径直接读取。）\n\n---\n\n"
                ));
            } else if total_chars <= single_doc_max_chars && total_chars <= remaining_chars {
                out.push_str(trimmed);
                out.push_str("\n\n---\n\n");
                remaining_chars = remaining_chars.saturating_sub(total_chars);
            } else {
                let allowed = remaining_chars.min(single_doc_max_chars);
                let outline = extract_markdown_outline(trimmed, 10);
                if !outline.is_empty() {
                    out.push_str("#### 文档大纲\n\n");
                    for heading in outline {
                        out.push_str(&format!("- {heading}\n"));
                    }
                    out.push('\n');
                }
                let excerpt: String = trimmed.chars().take(allowed).collect();
                out.push_str(&excerpt);
                out.push_str(&format!(
                    "\n\n…（正文已按预算截断，保留前 {allowed} / {total_chars} 字符；如需完整内容请调用 MCP `read_workspace_doc(\"{rel_path}\")` 或按上方路径直接读取。）\n\n---\n\n"
                ));
                remaining_chars = remaining_chars.saturating_sub(allowed);
            }
        }
    }
    out.push_str("\n## 任务附件\n\n");
    if task.attachments.is_empty() {
        out.push_str("（本次任务没有附件）\n");
    } else {
        out.push_str("用户在任务描述里上传了以下图片 / 文件，可直接按路径读取（文本及 Word/Excel 附件已自动内联预览）：\n\n");
        let attachments_max_chars = budget.attachments_max_chars;
        let single_att_max_chars = budget.single_attachment_max_chars;
        let mut remaining_att_chars = attachments_max_chars;
        for attachment in &task.attachments {
            let path = workspace_root
                .map(|root| {
                    crate::attachments::absolute_path(root, attachment)
                        .to_string_lossy()
                        .to_string()
                })
                .unwrap_or_else(|| attachment.rel_path.clone());
            // 附件可能在派发前被移动/删除，提前标注，避免 AI 反复尝试读取不存在的文件
            let missing = workspace_root.is_some() && !Path::new(&path).is_file();
            out.push_str(&format!(
                "- {}（{}，{} 字节）{}\n  - 路径: {}\n",
                attachment.name,
                attachment.kind,
                attachment.size,
                if missing {
                    "（文件不存在，可能已被移动或删除）"
                } else {
                    ""
                },
                path
            ));
            if !missing && workspace_root.is_some() {
                if let Some(extracted) =
                    crate::import::extract_attachment_text(Path::new(&path), &attachment.kind)
                {
                    let trimmed = extracted.trim();
                    if !trimmed.is_empty() {
                        let total_chars = trimmed.chars().count();
                        if remaining_att_chars < MIN_INLINE_ATTACHMENT_CHARS {
                            out.push_str(&format!(
                                "  - 正文预览: （受附件内联总预算上限 {attachments_max_chars} 字符限制，共 {total_chars} 字符，请按上方路径直接读取。）\n"
                            ));
                        } else if total_chars <= single_att_max_chars
                            && total_chars <= remaining_att_chars
                        {
                            out.push_str("\n~~~~\n");
                            out.push_str(trimmed);
                            out.push_str("\n~~~~\n\n");
                            remaining_att_chars = remaining_att_chars.saturating_sub(total_chars);
                        } else {
                            let allowed = remaining_att_chars.min(single_att_max_chars);
                            let excerpt: String = trimmed.chars().take(allowed).collect();
                            out.push_str("\n~~~~\n");
                            out.push_str(&excerpt);
                            out.push_str(&format!(
                                "\n~~~~\n\n…（附件正文已按预算截断，保留前 {allowed} / {total_chars} 字符；完整内容请按上方路径直接读取。）\n\n"
                            ));
                            remaining_att_chars = remaining_att_chars.saturating_sub(allowed);
                        }
                    }
                }
            }
        }
    }
    if let Some(cmd) = task
        .verify_cmd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push_str("\n## 自动验收要求\n\n");
        out.push_str(&format!(
            "任务完成后 WorkSinan 会自动执行验收命令：`{cmd}`。请确保最终结果可通过该检查。\n"
        ));
    }
    out.push_str("\n> 本文件由 WorkSinan 自动生成，用于向 AI 工具注入任务上下文。\n");
    out
}

/// 构造任务自动召回所用的语义查询文本（组合标题、标签与描述首段）
pub(crate) fn recall_query_for_task(task: &Task) -> String {
    let mut parts: Vec<String> = Vec::new();
    let title = task.title.trim();
    if !title.is_empty() {
        parts.push(title.to_string());
    }
    if !task.tags.is_empty() {
        parts.push(task.tags.join(" "));
    }
    let desc = task.description.trim();
    if !desc.is_empty() {
        let excerpt: String = desc.chars().take(240).collect();
        parts.push(excerpt);
    }
    parts.join(" ")
}

/// 基于任务标题、标签与描述关键词，自动通过「FTS5 + 可选语义向量混合检索」召回高相关知识库/会议文档（排除已手动关联的文档）
pub(crate) fn load_auto_recalled_docs_with_embedding(
    conn: &Connection,
    root: &Path,
    task: &Task,
    limit: usize,
    query_embedding: Option<(&str, &[f32])>,
    sources: &mut Vec<String>,
) -> Vec<(String, String, String)> {
    if limit == 0 {
        return Vec::new();
    }
    let existing: std::collections::HashSet<&str> =
        task.context_doc_ids.iter().map(String::as_str).collect();
    let mut queries: Vec<String> = Vec::new();
    let title = task.title.trim();
    if !title.is_empty() {
        queries.push(title.to_string());
    }
    for tag in &task.tags {
        let t = tag.trim();
        if !t.is_empty() {
            queries.push(t.to_string());
        }
    }
    for token in title.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '，' | '。' | '：' | ':' | '/' | '-' | '（' | '）' | '(' | ')' | '、'
            )
    }) {
        let t = token.trim();
        if t.chars().count() >= 2 && t != title {
            queries.push(t.to_string());
        }
    }

    let mut seen_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut recalled = Vec::new();
    let opts = db::DocumentSearchOptions {
        limit: Some(limit + existing.len() + 2),
        ..Default::default()
    };
    for (idx, query) in queries.into_iter().enumerate() {
        if recalled.len() >= limit {
            break;
        }
        let hits = if idx == 0 {
            if let Some((model, qvec)) = query_embedding {
                match db::hybrid_search_documents_with_options(
                    conn,
                    &query,
                    Some(qvec),
                    model,
                    &opts,
                ) {
                    Ok(h) => h,
                    Err(_) => continue,
                }
            } else {
                match db::search_documents_with_options(conn, &query, &opts) {
                    Ok(h) => h,
                    Err(_) => continue,
                }
            }
        } else {
            match db::search_documents_with_options(conn, &query, &opts) {
                Ok(h) => h,
                Err(_) => continue,
            }
        };
        for hit in hits {
            if recalled.len() >= limit {
                break;
            }
            if existing.contains(hit.id.as_str()) || !seen_ids.insert(hit.id.clone()) {
                continue;
            }
            let Ok(content) = crate::knowledge::context(conn, root, &hit.id) else {
                continue;
            };
            sources.push(hit.id);
            let body = content.chars().take(4000).collect();
            recalled.push((hit.rel_path, format!("[自动召回] {}", hit.title), body));
        }
    }
    recalled
}

/// 召回与当前任务同目录、同标签或标题高度相关的历史已完成任务（`done`）成功交付摘要，
/// 作为 Case-Based Few-Shot 经验注入上下文，让 AI 越做越熟。
pub(crate) fn load_similar_completed_tasks(
    conn: &Connection,
    root: &Path,
    task: &Task,
    limit: usize,
) -> Vec<(String, String)> {
    if limit == 0 {
        return Vec::new();
    }
    let Ok(page) = db::search_tasks(conn, None, Some("closed"), None, 60, 0) else {
        return Vec::new();
    };
    let dep_set: std::collections::HashSet<&str> =
        task.depends_on.iter().map(String::as_str).collect();
    let target_wd = task
        .work_dir
        .as_deref()
        .map(super::normalize_work_dir_key)
        .filter(|s| !s.is_empty());
    let target_tags: std::collections::HashSet<String> = task
        .tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let title_tokens: Vec<String> = task
        .title
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '，' | '。'
                        | '：'
                        | ':'
                        | '/'
                        | '-'
                        | '（'
                        | '）'
                        | '('
                        | ')'
                        | '、'
                        | '['
                        | ']'
                )
        })
        .map(|s| s.trim().to_lowercase())
        .filter(|s| s.chars().count() >= 2)
        .collect();

    let mut scored: Vec<(i64, String, String, String)> = Vec::new();
    for cand in page.items {
        if crate::knowledge::conditional(conn, &cand.id)
            || cand.id == task.id
            || dep_set.contains(cand.id.as_str())
        {
            continue;
        }
        let mut score = 0i64;
        if let (Some(ref twd), Some(ref cwd)) = (&target_wd, &cand.work_dir) {
            if super::normalize_work_dir_key(cwd) == *twd {
                score += 20;
            }
        }
        if !target_tags.is_empty() {
            for tag in &cand.tags {
                if target_tags.contains(&tag.trim().to_lowercase()) {
                    score += 10;
                }
            }
        }
        let cand_title_lower = cand.title.to_lowercase();
        for tok in &title_tokens {
            if cand_title_lower.contains(tok) {
                score += 8;
            }
        }
        if score < 15 {
            continue;
        }
        let cand_dir = cand
            .output_dir
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| output_dir_for(root, &cand.id));
        let Ok(raw) = fs::read_to_string(cand_dir.join("RESULT.md")) else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut excerpt: String = trimmed.chars().take(1500).collect();
        if trimmed.chars().count() > 1500 {
            excerpt.push_str("\n\n（……历史案例摘要已截断）");
        }
        let header = format!("{}（完成于 {}）", cand.title, cand.updated_at);
        scored.push((score, cand.updated_at, header, excerpt));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, header, excerpt)| (header, excerpt))
        .collect()
}

/// 加载前置依赖任务的标题与 RESULT.md 摘要，自动注入下游任务上下文
pub(crate) fn load_dependency_summaries(
    conn: &Connection,
    root: &Path,
    task: &Task,
) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for dep_id in &task.depends_on {
        let Ok(Some(dep)) = db::get_task(conn, dep_id) else {
            continue;
        };
        if crate::knowledge::conditional(conn, &dep.id)
            || dep.status != "done"
            || dep.project_id != task.project_id
        {
            continue;
        }
        let dep_dir = dep
            .output_dir
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| output_dir_for(root, &dep.id));
        let result_path = dep_dir.join("RESULT.md");
        let summary = fs::read_to_string(&result_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "（前置任务状态：{}，未找到 RESULT.md，产物目录：{}）",
                    dep.status,
                    dep_dir.display()
                )
            });
        let clipped: String = summary.chars().take(3000).collect();
        out.push((
            dep_dir.to_string_lossy().to_string(),
            format!("[前置任务结论] {}", dep.title),
            clipped,
        ));
    }
    out
}

pub(crate) fn load_context_docs(
    conn: &Connection,
    root: &Path,
    task: &Task,
) -> Result<Vec<(String, String, String)>, String> {
    let mut result = Vec::new();
    for id in &task.context_doc_ids {
        match db::get_document_by_id(conn, id)? {
            Some(doc) => {
                let content = crate::knowledge::scoped(conn, root, id, task.project_id.as_deref())?;
                if crate::projects::has_projects(conn)? {
                    result.push((String::new(), "项目资料".into(), content));
                } else {
                    result.push((doc.rel_path, doc.title, content));
                }
            }
            // 文档可能已被删除或索引失效；显式写进上下文，避免 AI 误以为「没有关联文档」
            None => result.push((
                String::new(),
                format!("未找到关联文档（ID: {id}）"),
                "（该关联文档已不存在或无法读取正文，请根据任务描述继续执行，必要时向用户确认。）"
                    .to_string(),
            )),
        }
    }
    Ok(result)
}

/// 剪贴板最终内容 = Prompt 正文 + 附件路径清单。
/// Prompt 与附件必须一次写入，分开写会互相覆盖。
pub(crate) fn clipboard_payload(prompt: &str, files: &[PathBuf]) -> String {
    if files.is_empty() {
        return prompt.to_string();
    }
    let mut text = String::from(prompt);
    text.push_str("\n\n附件路径：\n");
    for path in files {
        text.push_str(&format!("- {}\n", path.display()));
    }
    text
}

/// 把任务字段压成 Prompt 里的一句话：空值返回空串，非空时统一补句号。
fn prompt_hint(label: &str, value: &str) -> String {
    let text = value
        .trim()
        .trim_end_matches(['。', '！', '？', '.', '!', '?', '；', ';']);
    if text.is_empty() {
        String::new()
    } else {
        format!("{label}：{text}。")
    }
}

pub(crate) fn build_prompt(
    task: &Task,
    context_path: &Path,
    output_dir: &Path,
    workspace_root: Option<&Path>,
) -> String {
    let title = task.title.split_whitespace().collect::<Vec<_>>().join(" ");
    // 任务描述、标签、上次打回原因、附件路径都必须直接出现在 prompt 里：
    // 无论 CLI 还是桌面工具，AI 第一眼就能看到完整线索，不会漏看附件。
    let description_hint = prompt_hint("任务描述", &task.description);
    let tags_hint = if task.tags.is_empty() {
        String::new()
    } else {
        prompt_hint("任务标签", &task.tags.join(" / "))
    };
    let rework_hint = if task.rework_count > 0 {
        format!(
            "当前为第 {}/{} 次审查打回返工，请严格针对上次审核意见逐项修复。",
            task.rework_count, task.max_reworks
        )
    } else {
        String::new()
    };
    let review_hint = task
        .review_note
        .as_deref()
        .map(|note| prompt_hint("上次审核意见（打回原因）", note))
        .unwrap_or_default();
    let work_dir_hint = task
        .work_dir
        .as_deref()
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
        .map(|dir| format!("本地工作目录：{dir}。"))
        .unwrap_or_default();
    let attachments_hint = if task.attachments.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = task
            .attachments
            .iter()
            .map(|att| {
                let p = workspace_root
                    .map(|root| {
                        crate::attachments::absolute_path(root, att)
                            .to_string_lossy()
                            .to_string()
                    })
                    .unwrap_or_else(|| att.rel_path.clone());
                format!("{}（{}）", att.name, p)
            })
            .collect();
        format!(
            "任务附件（共 {} 个，请务必查阅勿遗漏）：{}。",
            list.len(),
            list.join("；")
        )
    };
    format!(
        "你是 WorkSinan 派发的执行代理。本次任务：{title}。{description_hint}{tags_hint}{rework_hint}{review_hint}{work_dir_hint}{attachments_hint}完整上下文（本地工作目录文件清单、关联知识库 / 会议文档正文、任务附件清单与内联预览）已写入 {}，请先阅读该文件并按其要求执行。如需查阅更多历史知识库或会议纪要，可先通过 MCP search_workspace_docs 检索，再用 read_workspace_doc 读取原文。交付产物请写入 {}（绝对路径），完成后在产物目录的 RESULT.md 中写入 200 字以内的完成摘要。",
        context_path.display(),
        output_dir.display()
    )
}

pub(crate) struct TemplateVars {
    pub(crate) prompt: String,
    pub(crate) output_dir: String,
    pub(crate) workspace_root: String,
    pub(crate) context_file: String,
    pub(crate) task_id: String,
    pub(crate) title: String,
    pub(crate) work_dir: String,
}

pub(crate) fn substitute(template: &str, vars: &TemplateVars) -> String {
    template
        .replace("{prompt}", &vars.prompt)
        .replace("{output_dir}", &vars.output_dir)
        .replace("{workspace_root}", &vars.workspace_root)
        .replace("{context_file}", &vars.context_file)
        .replace("{task_id}", &vars.task_id)
        .replace("{title}", &vars.title)
        .replace("{work_dir}", &vars.work_dir)
}

/// 将指派的数字员工人设、技能 SOP 与权限级别格式化为上下文段落
pub(crate) fn format_employee_context_section(emp: &db::DigitalEmployee) -> String {
    let mut out = String::new();
    out.push_str("\n## 指派数字员工人设与技能\n\n");
    if emp.role.trim().is_empty() {
        out.push_str(&format!("- 身份: {}（@{}）\n", emp.name, emp.handle));
    } else {
        out.push_str(&format!(
            "- 身份: {}（@{}） · {}\n",
            emp.name, emp.handle, emp.role
        ));
    }
    let perm_label = match emp.permission_level.as_str() {
        "readonly" => "只读分析（仅检索与审查，禁止直接改动项目文件）",
        "workspace" => {
            "工作区权限（可操作 WorkSinan 知识库、会议纪要与任务，不直接改动外部项目代码）"
        }
        _ => "完整本地权限（可读写本地项目目录、执行测试命令并调用 WorkSinan MCP）",
    };
    out.push_str(&format!("- 权限边界: {perm_label}\n"));
    for (label, value) in [
        ("预期交付物", &emp.profile.deliverables),
        ("职责边界与人工复核", &emp.profile.boundaries),
    ] {
        if !value.trim().is_empty() {
            out.push_str(&format!("- {label}：{}\n", value.trim()));
        }
    }
    if !emp.persona_prompt.trim().is_empty() {
        out.push_str("\n### 角色人设与行为准则\n\n");
        out.push_str(emp.persona_prompt.trim());
        out.push('\n');
    }
    if !emp.skills.is_empty() {
        out.push_str("\n### 技能与执行 SOP\n\n");
        for skill in &emp.skills {
            out.push_str(&format!("- **{}**", skill.name));
            if !skill.description.trim().is_empty() {
                out.push_str(&format!("：{}", skill.description.trim()));
            }
            out.push('\n');
            if !skill.instructions.trim().is_empty() {
                out.push_str(&format!("  - 执行要求：{}\n", skill.instructions.trim()));
            }
        }
    }
    out
}

/// 创建产物目录并向其中写入上下文文件（默认开启 FTS5 自动召回最多 3 篇相关文档）
pub fn prepare_context(
    workspace_root: &Path,
    conn: &Connection,
    task: &Task,
    context_file: &str,
) -> Result<(PathBuf, PathBuf), String> {
    prepare_context_with_limit(workspace_root, conn, task, context_file, 3)
}

/// 创建产物目录并向其中写入上下文文件，支持按配置控制自动知识召回条数
pub fn prepare_context_with_limit(
    workspace_root: &Path,
    conn: &Connection,
    task: &Task,
    context_file: &str,
    auto_context_limit: usize,
) -> Result<(PathBuf, PathBuf), String> {
    prepare_context_with_options(
        workspace_root,
        conn,
        task,
        context_file,
        auto_context_limit,
        None,
    )
}

/// 创建产物目录并向其中写入上下文文件，支持注入查询向量以启用「FTS5 + 语义向量」混合自动召回
pub fn prepare_context_with_options(
    workspace_root: &Path,
    conn: &Connection,
    task: &Task,
    context_file: &str,
    auto_context_limit: usize,
    query_embedding: Option<(&str, &[f32])>,
) -> Result<(PathBuf, PathBuf), String> {
    let mut sources = Vec::new();
    let paths = prepare_dispatch_context(
        workspace_root,
        conn,
        task,
        context_file,
        auto_context_limit,
        query_embedding,
        &mut sources,
    )?;
    crate::knowledge::replace_task_sources(conn, task, &sources)?;
    Ok(paths)
}

// 在生成上下文时固定版本号，待派发成功后再替换上轮引用。
pub(super) fn prepare_dispatch_context(
    workspace_root: &Path,
    conn: &Connection,
    task: &Task,
    context_file: &str,
    auto_context_limit: usize,
    query_embedding: Option<(&str, &[f32])>,
    sources: &mut Vec<(String, i64)>,
) -> Result<(PathBuf, PathBuf), String> {
    let mut ids = task.context_doc_ids.clone();
    let profile = ContextProfile::infer(task);
    let budget = profile.budget();
    let effective_auto_limit = auto_context_limit.min(budget.auto_recall_cap);

    let out_dir = output_dir_for(workspace_root, &task.id);
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建产物目录失败: {e}"))?;
    let mut docs = load_dependency_summaries(conn, workspace_root, task);
    docs.extend(load_context_docs(conn, workspace_root, task)?);
    let partitioned = crate::projects::has_projects(conn)?;
    if !partitioned {
        docs.extend(load_auto_recalled_docs_with_embedding(
            conn,
            workspace_root,
            task,
            effective_auto_limit,
            query_embedding,
            &mut ids,
        ));
    }
    let mut context = build_context_content_with_profile(
        task,
        &docs,
        (!partitioned).then_some(workspace_root),
        profile,
    );
    // L1 优先召回：将已核验的 canonical_facts 注入在原始知识库/会议文档之前，并提醒待裁决冲突工单数
    let fact_limit = match profile {
        ContextProfile::Light => 10,
        ContextProfile::Standard | ContextProfile::Deep => 20,
    };
    let canonical_facts = db::list_canonical_facts_for_goal(
        conn,
        task.goal_id.as_deref(),
        task.work_dir.as_deref(),
        None,
        Some("active"),
        fact_limit,
    )
    .unwrap_or_default();
    let open_conflicts = db::count_open_conflict_tickets(conn);
    if !partitioned && (!canonical_facts.is_empty() || open_conflicts > 0) {
        let mut l1_section = String::from("\n## L1 规范业务事实（已核验优先采信）\n\n");
        if open_conflicts > 0 {
            l1_section.push_str(&format!(
                "> 注意：当前工作台有 {open_conflicts} 条待裁决的事实冲突工单；若任务涉及争议口径，请先通过 MCP `list_conflict_tickets` 核实后再做结论。\n\n"
            ));
        }
        for fact in &canonical_facts {
            if let Some(id) = &fact.source_doc_id {
                ids.push(id.clone());
            }
            let label = if fact.predicate.trim().is_empty() {
                fact.subject_key.as_str()
            } else {
                fact.predicate.as_str()
            };
            l1_section.push_str(&format!(
                "- `{}`（{}）：**{}**（v{}，来源：`{}`）\n",
                fact.subject_key, label, fact.fact_value, fact.version, fact.source_rel_path
            ));
        }
        if let Some(pos) = context.find("\n## 关联知识库 / 会议文档\n") {
            context.insert_str(pos, &l1_section);
        } else {
            context.push_str(&l1_section);
        }
    }
    // 长期目标权威基线产物注入：优先将前序已完成里程碑冻结的权威交付物注入下游任务上下文，防止跨岗位口径漂移
    if let Some(ref gid) = task.goal_id {
        let baselines = db::list_completed_milestone_baselines(conn, gid).unwrap_or_default();
        if !baselines.is_empty() {
            let baseline_budget = match profile {
                ContextProfile::Light => 1_800,
                ContextProfile::Standard => 3_600,
                ContextProfile::Deep => 6_000,
            };
            let mut used = 0usize;
            let mut bl_section = String::from(
                "\n## 已验收里程碑权威基线产物（跨阶段冻结口径）\n\n> 以下为本长期目标前序里程碑已通过验收并冻结的权威交付物，请优先以此为基准；若与早期草稿冲突，以冻结基线为准。\n\n",
            );
            for (ms, art) in baselines.iter().take(8) {
                if used >= baseline_budget {
                    break;
                }
                let mut entry = format!(
                    "- **M{}. {} / {}**（`{}`）",
                    ms.seq, ms.title, art.title, art.path
                );
                if !art.summary.trim().is_empty() {
                    let clip: String = art.summary.trim().chars().take(300).collect();
                    entry.push_str(&format!("：{clip}"));
                }
                entry.push('\n');
                used += entry.chars().count();
                bl_section.push_str(&entry);
            }
            if let Some(pos) = context.find("\n## 关联知识库 / 会议文档\n") {
                context.insert_str(pos, &bl_section);
            } else {
                context.push_str(&bl_section);
            }
        }
    }
    // 返工轮次自动附带上一轮 RESULT.md 精简基线，帮助 AI 聚焦增量修复而不必重读全部历史
    if task.rework_count > 0 {
        if let Ok(prev_result) = fs::read_to_string(out_dir.join("RESULT.md")) {
            let trimmed = prev_result.trim();
            if !trimmed.is_empty() {
                let excerpt: String = trimmed.chars().take(1_500).collect();
                context.push_str("\n## 上轮交付摘要（返工基线）\n\n");
                context.push_str(&excerpt);
                if trimmed.chars().count() > 1_500 {
                    context.push_str("\n\n（……上轮摘要已截断，完整内容见当前产物目录 RESULT.md）");
                }
                context.push('\n');
            }
        }
    }
    // 重试轮次自动注入上轮失败执行日志尾段，帮助 AI 定位具体异常原因并实现自愈
    if task.retry_count > 0 {
        if let Ok(runs) = db::list_task_runs(conn, &task.id) {
            if let Some(log_path) = runs
                .iter()
                .find(|r| r.exit_code.is_some_and(|c| c != 0))
                .and_then(|r| r.log_path.as_deref())
                .map(str::trim)
                .filter(|p| !p.is_empty())
            {
                if let Ok(raw_log) = fs::read_to_string(log_path) {
                    let non_empty: Vec<&str> = raw_log
                        .lines()
                        .map(str::trim_end)
                        .filter(|l| !l.trim().is_empty())
                        .collect();
                    if !non_empty.is_empty() {
                        let tail_joined = non_empty
                            .iter()
                            .rev()
                            .take(40)
                            .copied()
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join("\n");
                        let total_chars = tail_joined.chars().count();
                        let excerpt: String = if total_chars > 1_200 {
                            tail_joined.chars().skip(total_chars - 1_200).collect()
                        } else {
                            tail_joined
                        };
                        context.push_str("\n## 上轮失败日志尾段（自愈重试诊断）\n\n```text\n");
                        context.push_str(&excerpt);
                        context.push_str("\n```\n");
                    }
                }
            }
        }
    }
    // 若任务指派了数字员工，将其人设、技能 SOP 与权限边界置于动态文档之前（稳定缓存前缀，提升 Prompt Caching 命中率）
    if let Some(emp_id) = task
        .employee_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok(Some(emp)) = db::get_employee(conn, emp_id) {
            let emp_section = format_employee_context_section(&emp);
            if let Some(pos) = context.find("\n## 关联知识库 / 会议文档\n") {
                context.insert_str(pos, &emp_section);
            } else {
                context.push_str(&emp_section);
            }
        }
    }
    // 注入与当前任务高度相关的结构化工作流/避坑记忆（最多 3 条，支持关键词 + 语义向量混合召回与时间衰减）
    let mut terms: Vec<String> = task.tags.clone();
    terms.push(task.title.clone());
    let recalled_memories = db::recall_relevant_memories_with_embedding(
        conn,
        task.work_dir.as_deref(),
        &terms,
        query_embedding,
        3,
    );
    if !partitioned && !recalled_memories.is_empty() {
        let hit_ids: Vec<String> = recalled_memories.iter().map(|m| m.id.clone()).collect();
        db::bump_memory_hits(conn, &hit_ids);
        context.push_str("\n## 历史沉淀经验与避坑约束（司南自动召回）\n\n");
        for mem in recalled_memories {
            context.push_str(&format!("- [{}] {}\n", mem.category, mem.content));
        }
    }
    // 按档位控制历史同类成功案例注入条数，避免轻量/返工任务浪费输入 Token
    if !partitioned && budget.similar_cases_limit > 0 {
        let similar_cases =
            load_similar_completed_tasks(conn, workspace_root, task, budget.similar_cases_limit);
        if !similar_cases.is_empty() {
            context.push_str("\n## 历史同类成功案例（司南自动召回）\n\n");
            for (case_title, case_summary) in similar_cases {
                context.push_str(&format!("### {case_title}\n\n{case_summary}\n\n"));
            }
        }
    }
    if let Some(mid) = task.milestone_id.as_deref() {
        if db::get_goal_milestone(conn, mid)?
            .is_some_and(|m| m.review_task_id.as_deref() == Some(&task.id))
        {
            let ticket = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT OR REPLACE INTO goal_review_sessions(task_id,ticket) VALUES(?1,?2)",
                rusqlite::params![task.id, ticket],
            )
            .map_err(|e| e.to_string())?;
            context.push_str(&format!("\n本轮审核凭据仅用于 resolve_milestone_review 的 review_ticket 字段。不得写入报告或聊天。review_ticket={ticket}\n"));
        }
    }
    ids.sort();
    ids.dedup();
    for id in ids {
        // 显式关联的文档缺失时保留占位，让自动验收转人工处理。
        let version = if db::get_document_by_id(conn, &id)?.is_some() {
            crate::knowledge::current(conn, &id)?
        } else {
            0
        };
        sources.push((id, version));
    }
    let context_path = out_dir.join(context_file);
    fs::write(&context_path, context).map_err(|e| format!("写入上下文文件失败: {e}"))?;
    Ok((out_dir, context_path))
}

#[cfg(test)]
mod tests {
    use super::{build_context_content, build_prompt, clipboard_payload, load_context_docs};
    use crate::db::Task;
    use std::fs;
    use std::path::PathBuf;

    fn sample_task(output_dir: PathBuf) -> Task {
        Task {
            id: "task-1".to_string(),
            title: "测试任务".to_string(),
            description: String::new(),
            status: "done".to_string(),
            assigned_tool: None,
            auto_run: false,
            context_doc_ids: Vec::new(),
            attachments: Vec::new(),
            work_dir: None,
            tags: Vec::new(),
            priority: 0,
            depends_on: Vec::new(),
            scheduled_at: None,
            weak_depends_on: Vec::new(),
            project_id: None,
            autonomy_mode: None,
            revision: 0,
            blocked: None,
            source_key: None,
            topic_id: None,
            verify_cmd: None,
            auto_approve: false,
            max_retries: 0,
            retry_count: 0,
            rework_count: 0,
            max_reworks: crate::db::DEFAULT_MAX_REWORKS,
            clarification_question: None,
            clarification_answer: None,
            employee_id: None,
            source_group_id: None,
            source_message_id: None,
            goal_id: None,
            milestone_id: None,
            output_dir: Some(output_dir.to_string_lossy().to_string()),
            progress: 100,
            review_note: None,
            reviewed_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn context_lists_work_dir_files_and_skips_noisy_dirs() {
        let dir = tempfile::tempdir().expect("临时目录");
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::create_dir_all(root.join("node_modules").join("pkg")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("README.md"), "readme").unwrap();
        fs::write(root.join("src").join("main.ts"), "main").unwrap();
        fs::write(root.join("docs").join("guide.md"), "guide").unwrap();
        fs::write(root.join("node_modules").join("pkg").join("index.js"), "x").unwrap();
        fs::write(root.join(".git").join("config"), "x").unwrap();

        let mut task = sample_task(root.join("out"));
        task.work_dir = Some(root.to_string_lossy().to_string());
        let context = build_context_content(&task, &[], Some(root));

        assert!(context.contains("README.md"), "顶层文件应出现在清单里");
        assert!(context.contains("src/main.ts"), "子目录文件应出现在清单里");
        assert!(
            context.contains("docs/guide.md"),
            "普通子目录应出现在清单里"
        );
        assert!(
            !context.contains("node_modules"),
            "构建目录不应展开，否则上下文会被撑爆"
        );
        assert!(!context.contains(".git/"), "版本库内部文件不应出现在清单里");
    }

    #[test]
    fn context_includes_knowledge_and_meeting_documents() {
        let dir = tempfile::tempdir().expect("临时目录");
        fs::create_dir_all(dir.path().join("data/knowledge")).unwrap();
        fs::create_dir_all(dir.path().join("data/meetings")).unwrap();
        fs::write(
            dir.path().join("data/knowledge/spec.md"),
            "---\ntitle: 需求文档\n---\n\n知识库正文",
        )
        .unwrap();
        fs::write(
            dir.path().join("data/meetings/sync.md"),
            "---\ntitle: 同步会议\n---\n\n会议纪要正文",
        )
        .unwrap();
        let conn = crate::db::init(&dir.path().join("test.db")).expect("初始化数据库");
        let docs = crate::workspace::sync_documents(&conn, dir.path()).expect("同步文档");

        let mut task = sample_task(dir.path().join("out"));
        task.context_doc_ids = docs.iter().map(|doc| doc.id.clone()).collect();
        let loaded = load_context_docs(&conn, dir.path(), &task).expect("加载文档");
        let context = build_context_content(&task, &loaded, Some(dir.path()));

        assert!(context.contains("知识库正文"), "知识库正文必须进入上下文");
        assert!(
            context.contains("会议纪要正文"),
            "会议纪要正文必须进入上下文"
        );
        assert!(context.contains("knowledge/spec.md"), "应标明知识库来源");
        assert!(context.contains("meetings/sync.md"), "应标明会议来源");
    }

    #[test]
    fn context_flags_missing_linked_documents() {
        let dir = tempfile::tempdir().expect("临时目录");
        let conn = crate::db::init(&dir.path().join("test.db")).expect("初始化数据库");
        let mut task = sample_task(dir.path().join("out"));
        task.context_doc_ids = vec!["missing-doc-id".to_string()];

        let docs = load_context_docs(&conn, dir.path(), &task).expect("加载文档");
        let context = build_context_content(&task, &docs, Some(dir.path()));

        assert!(
            context.contains("missing-doc-id"),
            "找不到的关联文档必须显式标注，不能静默省略"
        );
    }

    #[test]
    fn prompt_mentions_work_dir_and_all_context_sections() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut task = sample_task(out.clone());
        task.work_dir = Some(dir.path().to_string_lossy().to_string());

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out, Some(dir.path()));
        assert!(prompt.contains(dir.path().to_string_lossy().as_ref()));
        assert!(prompt.contains("本地工作目录文件清单"));
        assert!(prompt.contains("关联知识库 / 会议文档正文"));
        assert!(prompt.contains("任务附件清单"));
    }

    #[test]
    fn prompt_includes_task_description() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut task = sample_task(out.clone());
        task.description = "额度与工具监控很多数据项不准确，需要修正完善功能。".to_string();

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out, Some(dir.path()));
        assert!(
            prompt.contains("额度与工具监控很多数据项不准确，需要修正完善功能。"),
            "任务描述必须直接出现在 Prompt 里: {prompt}"
        );
    }

    #[test]
    fn prompt_omits_empty_description_cleanly() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let task = sample_task(out.clone());

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out, Some(dir.path()));
        assert!(!prompt.contains("任务描述："), "没有描述时不应出现空字段");
    }

    #[test]
    fn prompt_includes_tags_and_review_note() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut task = sample_task(out.clone());
        task.tags = vec!["紧急".to_string(), "后端".to_string()];
        task.review_note = Some("缺少数据来源".to_string());

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out, Some(dir.path()));
        assert!(prompt.contains("任务标签：紧急 / 后端。"));
        assert!(prompt.contains("上次审核意见（打回原因）：缺少数据来源。"));
    }

    #[test]
    fn context_inlines_text_attachments_and_prompt_lists_attachment_paths() {
        let dir = tempfile::tempdir().expect("临时目录");
        let root = dir.path();
        let att_dir = root.join("data/attachments/task-1");
        fs::create_dir_all(&att_dir).unwrap();
        fs::write(
            att_dir.join("notes.txt"),
            "客户要求：导出报表必须含税额列。",
        )
        .unwrap();
        fs::write(att_dir.join("shot.png"), b"fake-png").unwrap();

        let mut task = sample_task(root.join("out"));
        task.attachments = vec![
            crate::db::Attachment {
                id: "a1".to_string(),
                name: "notes.txt".to_string(),
                rel_path: "data/attachments/task-1/notes.txt".to_string(),
                size: 42,
                kind: "text".to_string(),
            },
            crate::db::Attachment {
                id: "a2".to_string(),
                name: "shot.png".to_string(),
                rel_path: "data/attachments/task-1/shot.png".to_string(),
                size: 8,
                kind: "image".to_string(),
            },
        ];

        let context = build_context_content(&task, &[], Some(root));
        assert!(
            context.contains("导出报表必须含税额列"),
            "文本附件内容必须内联写入上下文文件: {context}"
        );
        assert!(
            context.contains("shot.png"),
            "图片附件路径必须保留在上下文中"
        );

        let prompt = build_prompt(
            &task,
            &root.join("out/AGENTS.md"),
            &root.join("out"),
            Some(root),
        );
        assert!(
            prompt.contains("任务附件（共 2 个"),
            "Prompt 应明确列出附件数量: {prompt}"
        );
        assert!(prompt.contains("notes.txt"));
        assert!(prompt.contains("shot.png"));
    }

    #[test]
    fn context_includes_tags_and_review_note() {
        let dir = tempfile::tempdir().expect("临时目录");
        let mut task = sample_task(dir.path().join("out"));
        task.tags = vec!["紧急".to_string(), "后端".to_string()];
        task.review_note = Some("缺少数据来源".to_string());

        let context = build_context_content(&task, &[], Some(dir.path()));
        assert!(context.contains("- 标签: 紧急 / 后端"));
        assert!(context.contains("## 上次审核意见（打回原因）"));
        assert!(context.contains("缺少数据来源"));
    }

    #[test]
    fn context_flags_missing_attachment_file() {
        let dir = tempfile::tempdir().expect("临时目录");
        let mut task = sample_task(dir.path().join("out"));
        task.attachments = vec![crate::db::Attachment {
            id: "a1".to_string(),
            name: "missing.png".to_string(),
            rel_path: "data/attachments/task/missing.png".to_string(),
            size: 12,
            kind: "image".to_string(),
        }];

        let context = build_context_content(&task, &[], Some(dir.path()));
        assert!(
            context.contains("文件不存在"),
            "丢失的附件必须显式标注: {context}"
        );
    }

    #[test]
    fn clipboard_payload_keeps_prompt_and_all_attachment_formats() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let out = root.join("out");
        let mut task = sample_task(out.clone());
        task.title = "分析项目使用Claude CLI错误根因并修复".to_string();
        task.description = "而且我要用的是Deepseek这个模型，报错的是MiniMax不可用".to_string();
        task.attachments = vec![
            crate::db::Attachment {
                id: "a1".to_string(),
                name: "image.png".to_string(),
                rel_path: "data/attachments/task-1/image.png".to_string(),
                size: 100,
                kind: "image".to_string(),
            },
            crate::db::Attachment {
                id: "a2".to_string(),
                name: "spec.pdf".to_string(),
                rel_path: "data/attachments/task-1/spec.pdf".to_string(),
                size: 200,
                kind: "binary".to_string(),
            },
            crate::db::Attachment {
                id: "a3".to_string(),
                name: "report.docx".to_string(),
                rel_path: "data/attachments/task-1/report.docx".to_string(),
                size: 300,
                kind: "binary".to_string(),
            },
        ];

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out, Some(root));
        let files: Vec<PathBuf> = task
            .attachments
            .iter()
            .map(|att| crate::attachments::absolute_path(root, att))
            .collect();
        let payload = clipboard_payload(&prompt, &files);

        assert!(
            payload.contains(&task.title),
            "剪贴板纯文本必须保留任务标题"
        );
        assert!(
            payload.contains(&task.description),
            "剪贴板纯文本必须保留任务描述"
        );
        assert!(
            payload.contains("AGENTS.md"),
            "剪贴板纯文本必须保留上下文路径"
        );
        assert!(payload.contains("image.png"));
        assert!(payload.contains("spec.pdf"));
        assert!(payload.contains("report.docx"));
    }

    #[test]
    fn clipboard_payload_returns_prompt_when_no_attachments() {
        assert_eq!(clipboard_payload("只有 Prompt", &[]), "只有 Prompt");
    }

    #[test]
    fn context_enforces_single_doc_and_total_budget_with_mcp_guidance() {
        let dir = tempfile::tempdir().unwrap();
        let task = sample_task(dir.path().join("out"));
        let long_body = format!(
            "# 章节一\n\n## 详细规格\n\n{}",
            "对账规则说明".repeat(2_500)
        );
        let docs = vec![
            (
                "knowledge/doc1.md".to_string(),
                "超长规范一".to_string(),
                long_body.clone(),
            ),
            (
                "knowledge/doc2.md".to_string(),
                "超长规范二".to_string(),
                long_body.clone(),
            ),
            (
                "knowledge/doc3.md".to_string(),
                "超长规范三".to_string(),
                long_body.clone(),
            ),
            (
                "meetings/doc4.md".to_string(),
                "第四篇会议纪要".to_string(),
                "# 会议结论\n\n这是一段用于验证总预算耗尽后降级为索引卡片的摘要正文。".to_string(),
            ),
        ];

        let context = build_context_content(&task, &docs, Some(dir.path()));
        assert!(
            context.contains("#### 文档大纲"),
            "单篇超限时应输出文档大纲辅助定位"
        );
        assert!(
            context.contains("正文已按预算截断"),
            "单篇超限时应明确标注截断提示"
        );
        assert!(
            context.contains("read_workspace_doc(\"knowledge/doc1.md\")"),
            "截断后应提供 MCP 读取指引"
        );
        assert!(
            context.contains("受总上下文预算上限"),
            "总预算耗尽后后续文档应降级为紧凑索引卡片"
        );
        assert!(
            context.contains("read_workspace_doc(\"meetings/doc4.md\")"),
            "索引卡片应保留相对路径与 MCP 读取方式"
        );
    }

    #[test]
    fn prepare_context_auto_recalls_fts_docs_and_respects_limit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("data/knowledge")).unwrap();
        fs::write(
            root.join("data/knowledge/erp-reconcile.md"),
            "---\ntitle: ERP 对账口径规范\ntags: [ERP, 财务]\n---\n\n应收应付差额容忍阈值为 0.01 元。",
        )
        .unwrap();
        fs::write(
            root.join("data/knowledge/unrelated.md"),
            "---\ntitle: 行政报销流程\n---\n\n差旅住宿标准说明。",
        )
        .unwrap();

        let conn = crate::db::init(&root.join("data/test.db")).unwrap();
        crate::workspace::sync_documents(&conn, root).unwrap();

        let doc = crate::db::get_document_by_rel(&conn, "knowledge/erp-reconcile.md")
            .unwrap()
            .expect("应已同步知识库文档");
        let version = crate::knowledge::current(&conn, &doc.id).unwrap();

        let mut task = sample_task(root.join("outputs/task-recall"));
        task.id = "task-recall".to_string();
        task.title = "修复 ERP 对账金额精度误差".to_string();

        // v39 证据治理：含金额/数字的关键行在人工核实前不应直接暴露给上下文
        let (_out_pending, ctx_pending) =
            super::prepare_context_with_limit(root, &conn, &task, "AGENTS_PENDING.md", 2).unwrap();
        let pending_content = fs::read_to_string(&ctx_pending).unwrap();
        assert!(
            pending_content.contains("[自动召回] ERP 对账口径规范"),
            "FTS5 自动召回应命中高相关知识库文档"
        );
        assert!(
            !pending_content.contains("0.01 元"),
            "未核实的关键金额行应被 v39 证据治理拦截"
        );

        // 核实文档后，自动召回上下文应注入确认后的关键正文
        crate::knowledge::run(
            &conn,
            root,
            "review",
            &serde_json::json!({
                "doc": doc.id,
                "version": version,
                "line": 0,
                "decision": "confirmed",
                "note": "财务确认口径",
                "expires": "",
                "last": 0
            }),
        )
        .unwrap();

        let (_out, ctx_path) =
            super::prepare_context_with_limit(root, &conn, &task, "AGENTS.md", 2).unwrap();
        let content = fs::read_to_string(&ctx_path).unwrap();
        assert!(
            content.contains("[自动召回] ERP 对账口径规范"),
            "FTS5 自动召回应命中高相关知识库文档"
        );
        assert!(
            content.contains("0.01 元"),
            "核实后的召回文档正文应注入上下文文件"
        );

        let (_out0, ctx_path_zero) =
            super::prepare_context_with_limit(root, &conn, &task, "ZERO.md", 0).unwrap();
        let content_zero = fs::read_to_string(&ctx_path_zero).unwrap();
        assert!(
            !content_zero.contains("[自动召回]"),
            "auto_context_limit 为 0 时不应触发自动召回"
        );
    }

    #[test]
    fn prepare_context_injects_dependency_result_verify_cmd_and_clarification() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = crate::db::init(&root.join("data/test.db")).unwrap();

        let mut upstream = crate::db::Task::new(
            "定位对账根因".to_string(),
            String::new(),
            None,
            false,
            Vec::new(),
        );
        upstream.status = "done".to_string();
        let up_dir = root.join("outputs").join(&upstream.id);
        fs::create_dir_all(&up_dir).unwrap();
        fs::write(
            up_dir.join("RESULT.md"),
            "# 结论\n\n根因是浮点累加未统一按分取整。",
        )
        .unwrap();
        upstream.output_dir = Some(up_dir.to_string_lossy().to_string());
        crate::db::insert_task(&conn, &upstream).unwrap();

        let mut downstream = sample_task(root.join("outputs/task-down"));
        downstream.id = "task-down".to_string();
        downstream.title = "编写精度修复代码".to_string();
        downstream.depends_on = vec![upstream.id.clone()];
        downstream.verify_cmd = Some("cargo test".to_string());
        downstream.clarification_answer = Some("统一使用 Decimal 保留两位小数".to_string());

        let (_out, ctx_path) =
            super::prepare_context_with_limit(root, &conn, &downstream, "AGENTS.md", 0).unwrap();
        let content = fs::read_to_string(&ctx_path).unwrap();
        assert!(
            content.contains("[前置任务结论] 定位对账根因"),
            "下游上下文应包含前置任务标题"
        );
        assert!(
            content.contains("浮点累加未统一按分取整"),
            "下游上下文应注入前置任务 RESULT.md 内容"
        );
        assert!(
            content.contains("## 自动验收要求") && content.contains("cargo test"),
            "上下文应告知 AI 自动验收门禁命令"
        );
        assert!(
            content.contains("## 用户对澄清问题的最新回复")
                && content.contains("Decimal 保留两位小数"),
            "上下文应注入人工澄清回复"
        );
    }

    #[test]
    fn context_auto_mounts_project_memory_for_work_dir() {
        let ws = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let repo_dir = repo.path().to_string_lossy().to_string();
        crate::memory::append_project_memory(
            ws.path(),
            &repo_dir,
            "提交前必须执行 cargo clippy -- -D warnings",
            Some("研发规范"),
        )
        .unwrap();

        let mut task = sample_task(ws.path().join("outputs/mem-task"));
        task.work_dir = Some(repo_dir);
        let context = build_context_content(&task, &[], Some(ws.path()));
        assert!(context.contains("## 项目长期记忆（MEMORY.md）"));
        assert!(context.contains("cargo clippy -- -D warnings"));
    }

    #[test]
    fn prepare_context_injects_assigned_digital_employee_persona_and_skills() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = crate::db::init(&root.join("data/test.db")).unwrap();
        let seeded = crate::db::seed_default_employees(&conn, true).unwrap();
        let jase = seeded.iter().find(|e| e.handle == "Jase").unwrap();

        let mut task = sample_task(root.join("outputs/emp-task"));
        task.id = "emp-task".to_string();
        task.employee_id = Some(jase.id.clone());

        let (_out, ctx_path) =
            super::prepare_context_with_limit(root, &conn, &task, "AGENTS.md", 0).unwrap();
        let content = fs::read_to_string(&ctx_path).unwrap();
        let emp_pos = content
            .find("## 指派数字员工人设与技能")
            .expect("上下文应注入数字员工人设段落");
        let docs_pos = content
            .find("## 关联知识库 / 会议文档")
            .expect("上下文应包含关联文档段落");
        assert!(
            emp_pos < docs_pos,
            "数字员工人设与技能应位于动态文档之前以利 Prompt Caching 复用前缀"
        );
        assert!(content.contains("Jase（@Jase）"));
        assert!(content.contains("软件开发与重构"));
    }

    #[test]
    fn prepare_context_with_options_recalls_semantic_doc_without_keyword_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("data/knowledge")).unwrap();
        fs::write(
            root.join("data/knowledge/settlement.md"),
            "---\ntitle: 应收应付尾差处理规则\ntags: [财务]\n---\n\n统一采用 Decimal 保留两位小数。",
        )
        .unwrap();

        let conn = crate::db::init(&root.join("data/test.db")).unwrap();
        let docs = crate::workspace::sync_documents(&conn, root).unwrap();
        crate::db::upsert_doc_embedding(&conn, &docs[0].id, "embed-v1", "hash-1", &[0.0, 1.0, 0.0])
            .unwrap();

        let mut task = sample_task(root.join("outputs/task-semantic"));
        task.id = "task-semantic".to_string();
        task.title = "优化开票金额舍入异常".to_string();

        let qvec = [0.0_f32, 1.0, 0.0];
        let (_out, ctx_path) = super::prepare_context_with_options(
            root,
            &conn,
            &task,
            "AGENTS.md",
            2,
            Some(("embed-v1", &qvec)),
        )
        .unwrap();
        let content = fs::read_to_string(&ctx_path).unwrap();
        assert!(
            content.contains("[自动召回] 应收应付尾差处理规则"),
            "即使标题无字面重合，语义向量也应自动召回高相关知识文档"
        );
    }

    #[test]
    fn prepare_context_recalls_similar_completed_task_results() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = crate::db::init(&root.join("data/cases.db")).unwrap();

        let mut past = crate::db::Task::new(
            "修复 ERP 核销接口精度问题".to_string(),
            String::new(),
            Some("codex_cli".to_string()),
            false,
            Vec::new(),
        );
        past.status = "done".to_string();
        past.work_dir = Some("/tmp/erp-repo".to_string());
        past.tags = vec!["ERP".to_string(), "财务".to_string()];
        let past_dir = root.join("outputs").join(&past.id);
        fs::create_dir_all(&past_dir).unwrap();
        fs::write(
            past_dir.join("RESULT.md"),
            "# 交付摘要\n\n已将所有金额字段改为 Decimal 并补充对账单测。",
        )
        .unwrap();
        past.output_dir = Some(past_dir.to_string_lossy().to_string());
        crate::db::insert_task(&conn, &past).unwrap();

        let mut current = sample_task(root.join("outputs/task-new"));
        current.id = "task-new".to_string();
        current.title = "新增 ERP 财务核销导出校验".to_string();
        current.work_dir = Some("/tmp/erp-repo".to_string());
        current.tags = vec!["ERP".to_string()];

        let (_out, ctx_path) =
            super::prepare_context_with_limit(root, &conn, &current, "AGENTS.md", 0).unwrap();
        let content = fs::read_to_string(&ctx_path).unwrap();
        assert!(content.contains("## 历史同类成功案例（司南自动召回）"));
        assert!(content.contains("修复 ERP 核销接口精度问题"));
        assert!(content.contains("Decimal"));
    }

    #[test]
    fn context_profile_infers_light_standard_deep_and_rework_injects_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = crate::db::init(&root.join("data/profiles.db")).unwrap();

        let mut clean_task = sample_task(root.join("outputs/t-clean"));
        clean_task.title = "每日会议纪要数据清洗与日报".to_string();
        assert_eq!(
            super::ContextProfile::infer(&clean_task),
            super::ContextProfile::Light
        );

        let mut std_task = sample_task(root.join("outputs/t-std"));
        std_task.title = "修复分页按钮样式".to_string();
        assert_eq!(
            super::ContextProfile::infer(&std_task),
            super::ContextProfile::Standard
        );

        let mut deep_task = sample_task(root.join("outputs/t-deep"));
        deep_task.title = "ERP 结算核心架构深度评审与验收".to_string();
        assert_eq!(
            super::ContextProfile::infer(&deep_task),
            super::ContextProfile::Deep
        );

        // 返工轮次强制走 Light 档位，并自动注入上轮 RESULT.md 精简基线
        let mut rework_task = sample_task(root.join("outputs/t-rework"));
        rework_task.id = "t-rework".to_string();
        rework_task.title = "核心架构重构方案".to_string();
        rework_task.rework_count = 1;
        rework_task.review_note = Some("请补齐边界异常测试用例".to_string());
        let out_dir = root.join("outputs/t-rework");
        fs::create_dir_all(&out_dir).unwrap();
        fs::write(
            out_dir.join("RESULT.md"),
            "# 上轮结论\n\n已完成主流程实现，待补边界用例。",
        )
        .unwrap();
        assert_eq!(
            super::ContextProfile::infer(&rework_task),
            super::ContextProfile::Light
        );

        let (_out, ctx_path) =
            super::prepare_context_with_limit(root, &conn, &rework_task, "AGENTS.md", 3).unwrap();
        let content = fs::read_to_string(&ctx_path).unwrap();
        assert!(content.contains("light（轻量省流）"));
        assert!(content.contains("## 上轮交付摘要（返工基线）"));
        assert!(content.contains("已完成主流程实现，待补边界用例"));
    }

    #[test]
    fn prepare_context_suspends_disputed_amounts_but_keeps_conflict_notice() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = crate::db::init(&root.join("data/l1.db")).unwrap();

        let promoted = crate::db::submit_fact_candidate(
            &conn,
            "erp.settlement.tolerance",
            "尾差容忍阈值",
            "0.01 元",
            None,
            "meetings/2026-12-20.md",
            "尾差容忍阈值为 0.01 元",
            true,
            0.95,
            "资料官",
            Some("/tmp/erp-l1"),
            "warn",
            true,
        )
        .unwrap();
        assert_eq!(promoted.outcome, "promoted_new");

        let conflict = crate::db::submit_fact_candidate(
            &conn,
            "erp.settlement.tolerance",
            "尾差容忍阈值",
            "0.05 元",
            None,
            "meetings/2026-12-25.md",
            "尾差容忍阈值拟放宽至 0.05 元",
            true,
            0.9,
            "资料官",
            Some("/tmp/erp-l1"),
            "high",
            true,
        )
        .unwrap();
        assert_eq!(conflict.outcome, "conflict_created");

        let mut task = sample_task(root.join("outputs/l1-task"));
        task.id = "l1-task".to_string();
        task.title = "核对 ERP 结算金额".to_string();
        task.work_dir = Some("/tmp/erp-l1".to_string());

        let (_out, ctx_path) =
            super::prepare_context_with_limit(root, &conn, &task, "AGENTS.md", 0).unwrap();
        let content = fs::read_to_string(&ctx_path).unwrap();
        let l1_pos = content
            .find("## L1 规范业务事实（已核验优先采信）")
            .expect("上下文应注入 L1 规范事实段落");
        let docs_pos = content
            .find("## 关联知识库 / 会议文档")
            .expect("上下文应包含关联文档段落");
        assert!(l1_pos < docs_pos, "L1 事实应位于原始文档段落之前");
        assert!(!content.contains("0.01 元"), "旧值有争议时不得作为正式事实");
        assert!(!content.contains("0.05 元"), "新值不得在裁决前进入上下文");
        assert!(content.contains("1 条待裁决的事实冲突工单"));
    }

    #[test]
    fn prepare_context_injects_previous_failed_run_log_tail_on_retry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = crate::db::init(&root.join("data/retry.db")).unwrap();

        let mut task = sample_task(root.join("outputs/retry-task"));
        task.id = "retry-task".to_string();
        task.retry_count = 1;
        crate::db::insert_task(&conn, &task).unwrap();

        let log_path = root.join("outputs/retry-task/run-1.log");
        fs::create_dir_all(log_path.parent().unwrap()).unwrap();
        fs::write(
            &log_path,
            "[info] starting build\nerror[E0425]: cannot find value `missing_var` in this scope\n",
        )
        .unwrap();

        let run_id =
            crate::db::insert_run(&conn, &task.id, "codex", "cli", &log_path.to_string_lossy())
                .unwrap();
        crate::db::finish_run(&conn, run_id, 1).unwrap();

        let (_out, ctx_path) = super::prepare_dispatch_context(
            root,
            &conn,
            &task,
            "AGENTS.md",
            0,
            None,
            &mut Vec::new(),
        )
        .unwrap();
        let content = fs::read_to_string(&ctx_path).unwrap();
        assert!(content.contains("## 上轮失败日志尾段（自愈重试诊断）"));
        assert!(content.contains("cannot find value `missing_var`"));
    }
}
