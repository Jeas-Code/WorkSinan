mod documents;
mod migrations;
mod quota;
mod runs;
mod tasks;

use chrono::Local;
use serde::{Deserialize, Serialize};

pub use documents::{
    all_document_rel_paths, delete_document_by_rel, get_document_by_id, get_document_by_rel,
    list_document_versions, list_documents, read_document_version, record_document_version,
    replace_context_doc_id, search_documents, upsert_document, DocumentVersion, DOC_VERSION_KEEP,
};
pub use migrations::{init, LATEST_VERSION};
pub use quota::{
    add_quota_log, evaluate_quota, has_quota_log_for_task, list_quota_logs, quota_summary,
    reset_quota,
};
pub use runs::{
    finish_run, insert_run, latest_open_run, list_external_runs, list_task_runs,
    reset_interrupted_tasks, set_run_pid, ExternalRun,
};
pub use tasks::{
    apply_review, claim_task_for_mcp, create_tag, delete_tag, delete_task, get_task, insert_task,
    list_tags, normalize_tag, normalize_tags, pending_tasks, search_tasks, set_task_attachments,
    set_task_dispatch, set_task_output_dir, set_task_progress, set_task_status, task_status_counts,
    task_work_dir_counts, update_task, StatusCounts, TagInfo, TaskPage, WorkDirCount, TAG_MAX_LEN,
    TASK_PAGE_MAX, TASK_TAG_MAX, WORK_DIR_UNASSIGNED,
};

pub fn now_string() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: String,
    pub doc_type: String,
    pub title: String,
    pub rel_path: String,
    pub tags: String,
    pub summary: String,
    pub updated_at: String,
}

/// 任务附件（图片 / 文档 / 任意文件）。
///
/// `rel_path` 是相对工作区根目录的路径（`data/attachments/<任务ID>/<文件名>`），
/// 派发任务时会被写进上下文文件，AI 可直接按绝对路径读取。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: String,
    /// 展示用文件名（可能因为重名被追加序号）
    pub name: String,
    pub rel_path: String,
    pub size: u64,
    /// image / text / binary，前端据此决定预览方式
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub assigned_tool: Option<String>,
    pub auto_run: bool,
    pub context_doc_ids: Vec<String>,
    /// 任务描述里上传的图片与附件
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// 用户指定的本地工作目录：AI 可在其中检索资料，界面也按它分类任务
    pub work_dir: Option<String>,
    /// 任务分类标签（自由文本，规范化后存 JSON 数组）
    pub tags: Vec<String>,
    pub output_dir: Option<String>,
    pub progress: i64,
    pub review_note: Option<String>,
    pub reviewed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRun {
    pub id: i64,
    pub task_id: String,
    pub tool_key: Option<String>,
    pub mode: Option<String>,
    pub pid: Option<i64>,
    pub exit_code: Option<i64>,
    pub log_path: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentHit {
    pub id: String,
    pub doc_type: String,
    pub title: String,
    pub rel_path: String,
    pub tags: String,
    pub summary: String,
    pub updated_at: String,
    pub snippet: String,
}

impl Task {
    pub fn new(
        title: String,
        description: String,
        assigned_tool: Option<String>,
        auto_run: bool,
        context_doc_ids: Vec<String>,
    ) -> Self {
        let now = now_string();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title,
            description,
            status: "todo".to_string(),
            assigned_tool,
            auto_run,
            context_doc_ids,
            attachments: Vec::new(),
            work_dir: None,
            tags: Vec::new(),
            output_dir: None,
            progress: 0,
            review_note: None,
            reviewed_at: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSummary {
    pub calls_5h: i64,
    pub calls_today: i64,
    pub calls_month: i64,
    pub input_tokens_month: i64,
    pub output_tokens_month: i64,
    pub cost_month: f64,
    pub unknown_logs_month: i64,
    /// 最近一条流水的记录时间，用来判断数据是否过期
    pub last_log_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaLog {
    pub id: i64,
    pub tool_key: String,
    pub task_id: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub estimated_cost_usd: f64,
    pub request_count: i64,
    pub usage_source: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaCheck {
    pub level: String,
    pub ratio: f64,
    pub message: String,
}
