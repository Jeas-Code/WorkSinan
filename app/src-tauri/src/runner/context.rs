use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::config::ToolDef;
use crate::db::{self, Task};
use crate::workspace;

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

fn collect_work_dir_entries(
    dir: &Path,
    base: &Path,
    depth: usize,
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
        if entries.len() >= WORK_DIR_MAX_ENTRIES {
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
            collect_work_dir_entries(&path, base, depth + 1, entries, truncated);
        }
    }
}

/// 生成工作目录的文件清单，让 AI 无需先执行 ls 也能知道目录里有什么。
fn work_dir_overview(work_dir: &Path) -> String {
    if !work_dir.is_dir() {
        return "（目录不存在或不可访问）\n".to_string();
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    collect_work_dir_entries(work_dir, work_dir, 0, &mut entries, &mut truncated);
    let mut out = String::new();
    if entries.is_empty() {
        out.push_str("（目录为空）\n");
    } else {
        out.push_str(&format!(
            "以下清单最多列出 {WORK_DIR_MAX_DEPTH} 层、{WORK_DIR_MAX_ENTRIES} 项，仅用于快速了解目录结构；需要正文或更深层文件时，请按路径直接读取。\n\n"
        ));
        for entry in &entries {
            out.push_str(&format!("- {entry}\n"));
        }
        if truncated {
            out.push_str(&format!(
                "\n（条目超过 {WORK_DIR_MAX_ENTRIES} 项，已截断；请直接在目录中检索剩余文件）\n"
            ));
        }
    }
    out
}

pub(crate) fn build_context_content(
    task: &Task,
    docs: &[(String, String, String)],
    workspace_root: Option<&Path>,
) -> String {
    let mut out = String::new();
    out.push_str("# WorkSinan 任务上下文\n\n");
    out.push_str("## 任务信息\n\n");
    out.push_str(&format!("- 任务 ID: {}\n", task.id));
    out.push_str(&format!("- 任务标题: {}\n", task.title));
    out.push_str(&format!("- 创建时间: {}\n", task.created_at));
    out.push_str(&format!(
        "- 自动执行: {}\n",
        if task.auto_run { "是" } else { "否" }
    ));
    if !task.tags.is_empty() {
        out.push_str(&format!("- 标签: {}\n", task.tags.join(" / ")));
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
    out.push_str("\n## 本地工作目录\n\n");
    match task.work_dir.as_deref() {
        Some(dir) => {
            out.push_str(&format!("- 路径: {dir}\n"));
            out.push_str("- 用途: 本次任务以该目录为 AI 工作目录，可检索资料并按任务要求修改其中的项目文件。\n");
            out.push_str("- 约束: 只改动与任务相关的内容，不要删除或重写无关文件。\n\n");
            out.push_str("### 目录内容概览\n\n");
            out.push_str(&work_dir_overview(Path::new(dir)));
        }
        None => out.push_str("（本次任务未指定本地工作目录）\n"),
    }
    out.push_str("\n## 关联知识库 / 会议文档\n\n");
    if docs.is_empty() {
        out.push_str("（本次任务未关联文档）\n");
    } else {
        for (rel_path, title, content) in docs {
            out.push_str(&format!("### {title}\n\n"));
            if !rel_path.is_empty() {
                out.push_str(&format!("> 来源: {rel_path}\n\n"));
            }
            out.push_str(content.trim());
            out.push_str("\n\n---\n\n");
        }
    }
    out.push_str("\n## 任务附件\n\n");
    if task.attachments.is_empty() {
        out.push_str("（本次任务没有附件）\n");
    } else {
        out.push_str("用户在任务描述里上传了以下图片 / 文件，可直接按路径读取：\n\n");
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
        }
    }
    out.push_str("\n> 本文件由 WorkSinan 自动生成，用于向 AI 工具注入任务上下文。\n");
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
                let content = workspace::read_document(root, &doc.rel_path)
                    .unwrap_or_else(|e| format!("（读取失败: {e}）"));
                result.push((doc.rel_path.clone(), doc.title.clone(), content));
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

pub(crate) fn build_prompt(task: &Task, context_path: &Path, output_dir: &Path) -> String {
    let title = task.title.split_whitespace().collect::<Vec<_>>().join(" ");
    // 任务描述、标签、上次打回原因都必须直接出现在 prompt 里：
    // 桌面工具从剪贴板粘贴时，用户/AI 第一眼看到的就是这段文字，
    // 不能只把它们藏在上下文文件里。
    let description_hint = prompt_hint("任务描述", &task.description);
    let tags_hint = if task.tags.is_empty() {
        String::new()
    } else {
        prompt_hint("任务标签", &task.tags.join(" / "))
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
    format!(
        "你是 WorkSinan 派发的执行代理。本次任务：{title}。{description_hint}{tags_hint}{review_hint}{work_dir_hint}完整上下文（本地工作目录文件清单、关联知识库 / 会议文档正文、任务附件清单）已写入 {}，请先阅读该文件并按其要求执行。交付产物请写入 {}（绝对路径），完成后在产物目录的 RESULT.md 中写入 200 字以内的完成摘要。",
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

/// 创建产物目录并向其中写入上下文文件，返回 (产物目录, 上下文文件路径)
pub fn prepare_context(
    workspace_root: &Path,
    conn: &Connection,
    task: &Task,
    context_file: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let out_dir = output_dir_for(workspace_root, &task.id);
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建产物目录失败: {e}"))?;
    let docs = load_context_docs(conn, workspace_root, task)?;
    let context = build_context_content(task, &docs, Some(workspace_root));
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

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out);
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

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out);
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

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out);
        assert!(!prompt.contains("任务描述："), "没有描述时不应出现空字段");
    }

    #[test]
    fn prompt_includes_tags_and_review_note() {
        let dir = tempfile::tempdir().expect("临时目录");
        let out = dir.path().join("out");
        let mut task = sample_task(out.clone());
        task.tags = vec!["紧急".to_string(), "后端".to_string()];
        task.review_note = Some("缺少数据来源".to_string());

        let prompt = build_prompt(&task, &out.join("AGENTS.md"), &out);
        assert!(prompt.contains("任务标签：紧急 / 后端。"));
        assert!(prompt.contains("上次审核意见（打回原因）：缺少数据来源。"));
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
    fn clipboard_payload_keeps_prompt_and_attachment_paths() {
        let files = vec![PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b.md")];
        let payload = clipboard_payload("完整的任务 Prompt", &files);

        assert!(
            payload.starts_with("完整的任务 Prompt"),
            "Prompt 必须保留在最前面"
        );
        assert!(payload.contains("/tmp/a.png"));
        assert!(payload.contains("/tmp/b.md"));
    }

    #[test]
    fn clipboard_payload_returns_prompt_when_no_attachments() {
        assert_eq!(clipboard_payload("只有 Prompt", &[]), "只有 Prompt");
    }
}
