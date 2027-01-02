mod analytics;
mod chat;
pub mod chat_topics;
mod documents;
mod employees;
mod evolution;
mod facts;
mod goals;
mod migrations;
mod quick_chat;
mod quota;
mod runs;
mod tasks;
mod triggers;
mod watch_folders;

use chrono::Local;
use serde::{Deserialize, Serialize};

pub use analytics::{
    get_task_board, DailyTrendPoint, DimensionStat, FilterOption, TaskBoardData, TaskBoardFilter,
    TaskBoardOptions, TaskBoardSummary, TaskBoardTaskRow, ToolDimensionStat, TAG_UNTAGGED,
    TOOL_UNASSIGNED,
};
pub use chat::{
    clear_chat_messages, delete_chat_group, delete_chat_message_thread, delete_chat_replies,
    get_chat_group, get_chat_message, insert_chat_group, insert_chat_message, list_chat_groups,
    list_chat_messages, list_group_attachment_message_ids, list_running_replies,
    list_running_replies_in_group, list_running_tasks_for_chat_message, list_topic_messages,
    reset_interrupted_chat_messages, seed_default_chat_group, update_chat_group,
    update_chat_message, update_chat_message_content, ChatGroup, ChatGroupInput, ChatMessage,
    ChatToolCallLog,
};
pub use documents::{
    all_document_mtimes, all_document_rel_paths, delete_document_by_rel, get_document_by_id,
    get_document_by_rel, list_document_versions, list_documents, read_document_version,
    record_document_version, replace_context_doc_id, search_documents,
    search_documents_with_options, tokenize_for_fts, upsert_document, DocumentSearchOptions,
    DocumentVersion, DOC_VERSION_KEEP,
};
pub use employees::{
    default_employee_presets, delete_employee, get_employee, get_employee_by_handle,
    insert_employee, list_employees, normalize_handle, seed_default_employees, update_employee,
    DigitalEmployee, EmployeeInput, EmployeeSkill,
};
pub use evolution::{
    bump_memory_hits, confirm_memory_item, consolidate_memories, cosine_similarity,
    delete_custom_playbook, delete_memory_embedding, delete_memory_item, embedding_index_status,
    get_custom_playbook, get_doc_embedding_hash, get_insight, get_memory_embedding_hash,
    get_memory_item, hybrid_search_documents, hybrid_search_documents_with_options,
    insert_custom_playbook, insert_memory_item, latest_reflection_cursor, list_custom_playbooks,
    list_insights, list_memory_items, list_recent_dismissed_feedback, list_reflection_runs,
    recall_relevant_memories, recall_relevant_memories_with_embedding, record_custom_playbook_pass,
    record_custom_playbook_run, record_reflection_run, replace_doc_embedding_chunks,
    resolve_insight, update_custom_playbook, update_memory_item, upsert_doc_embedding,
    upsert_insight_with_cooldown, upsert_memory_embedding, upsert_memory_item, CustomPlaybook,
    CustomPlaybookStep, DocChunkRecord, EmbeddingIndexStatus, InsightEvidence,
    MemoryConsolidateResult, MemoryItem, PlaybookInputVar, ProactiveInsight, ReflectionRun,
};
pub use facts::{
    conflict_page, count_open_conflict_tickets, get_active_canonical_fact, list_canonical_facts,
    list_canonical_facts_for_goal, list_conflict_tickets, list_conflict_tickets_for_goal,
    normalize_for_quote_match, normalize_subject_key, resolve_conflict_ticket,
    submit_fact_candidate, submit_fact_candidate_for_goal, verify_source_quote,
    CandidateSubmissionResult, CanonicalFact, ConflictTicket, FactCandidate,
};
pub use goals::{
    complete_goal_verification_db, consume_goal_token_budget, consume_goal_turn_budget,
    delete_goal, delete_goal_milestone, get_goal, get_goal_milestone, insert_goal,
    is_goal_event_wakeup_cooling_down, is_goal_token_budget_exceeded, list_active_executing_goals,
    list_completed_milestone_baselines, list_due_goals, list_goal_milestones, list_goals,
    list_goals_with_pending_events, list_recent_goal_events, list_unhandled_goal_events,
    mark_goal_event_wakeup, mark_goal_events_handled, mark_goal_heartbeat, mark_goal_stall_alert,
    record_goal_event, set_goal_final_report_path, set_goal_milestone_baselines,
    set_goal_milestone_review_task, today_date_string, update_goal, update_goal_milestone_status,
    update_goal_planning_phase, update_goal_state, upsert_goal_milestones, Goal, GoalEvent,
    GoalInput, GoalMilestone, GoalMilestoneInput, MilestoneBaselineArtifact,
};
pub use migrations::{init, LATEST_VERSION};
pub use quick_chat::{
    delete_quick_chat_session, get_quick_chat_session, insert_quick_chat_message,
    insert_quick_chat_session, list_quick_chat_messages, list_quick_chat_sessions,
    make_session_title, reset_interrupted_quick_chat_messages, update_quick_chat_message,
    update_quick_chat_session, QuickChatAttachmentMeta, QuickChatMessage, QuickChatSession,
    QuickChatSessionFilter, QuickChatSessionPatch,
};
pub use quota::{
    add_quota_log, add_run_quota_log, evaluate_quota, has_quota_log_for_task, list_quota_logs,
    quota_summary, reset_quota,
};
pub use runs::{
    finish_run, insert_run, latest_open_run, list_external_runs, list_task_runs,
    reset_interrupted_tasks, set_run_pid, ExternalRun,
};
pub use tasks::{
    all_goal_tasks, answer_task_clarification, apply_review, auto_complete, auto_pending,
    claim_task_for_mcp, create_tag, delete_tag, delete_task, detect_dependency_cycle,
    escalate_task_rework_limit, get_task, increment_task_retry, insert_task, list_tags,
    list_tasks_by_goal, list_tasks_for_export, normalize_depends_on, normalize_tag, normalize_tags,
    pending_tasks, requeue_task_for_rework, search_tasks, set_task_attachments,
    set_task_clarification_question, set_task_dispatch, set_task_output_dir, set_task_progress,
    set_task_review_note, set_task_status, task_status_counts, task_work_dir_counts, update_task,
    StatusCounts, TagInfo, TaskPage, WorkDirCount, DEFAULT_MAX_REWORKS, MAX_REWORKS_CAP,
    TAG_MAX_LEN, TASK_PAGE_MAX, TASK_TAG_MAX, WORK_DIR_UNASSIGNED,
};
pub use triggers::{
    compute_next_run, delete_trigger, get_trigger, insert_trigger, list_due_triggers,
    list_triggers, mark_trigger_fired, update_trigger, Trigger,
};
pub use watch_folders::{
    delete_watch_folder, find_imported_record_by_hash, get_watch_folder,
    get_watch_record_by_source, insert_watch_folder, list_watch_folders, list_watch_records,
    normalize_auto_tags, normalize_extensions, normalize_target_doc_type, normalize_target_subdir,
    update_watch_folder, update_watch_folder_sync_status, upsert_watch_record, WatchFolder,
    WatchFolderInput, WatchFolderRecord, DEFAULT_WATCH_EXTENSIONS,
};

pub fn now_string() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn default_max_reworks() -> i64 {
    DEFAULT_MAX_REWORKS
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
    #[serde(default)]
    pub scheduled_at: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub autonomy_mode: Option<String>,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub blocked: Option<String>,
    #[serde(default)]
    pub source_key: Option<String>,
    #[serde(default)]
    pub topic_id: Option<String>,
    #[serde(default)]
    pub weak_depends_on: Vec<String>,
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
    /// 调度优先级：0 普通 / 1 高 / 2 紧急
    #[serde(default)]
    pub priority: i64,
    /// 前置依赖任务 ID 列表：全部完成后当前任务才可被调度，且前置结论自动注入上下文
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// 可选自动验收命令（例如 `cargo test` / `npm test`），CLI 正常退出后在工作目录执行
    #[serde(default)]
    pub verify_cmd: Option<String>,
    /// 验收通过后自动流转 done，无需人工点击审核
    #[serde(default)]
    pub auto_approve: bool,
    /// 失败或验收不通过时的最大自动重试次数（0 表示不重试）
    #[serde(default)]
    pub max_retries: i64,
    /// 已自动重试的次数
    #[serde(default)]
    pub retry_count: i64,
    /// 审查员打回自动返工的累计次数
    #[serde(default)]
    pub rework_count: i64,
    /// 审查员允许自动打回返工的最大次数（默认 2，上限 5；达上限后升级人工处理）
    #[serde(default = "default_max_reworks")]
    pub max_reworks: i64,
    /// AI 通过 MCP 发起的人工澄清问题（非空表示等待用户回复）
    #[serde(default)]
    pub clarification_question: Option<String>,
    /// 用户对澄清问题的回复（恢复执行时自动注入上下文）
    #[serde(default)]
    pub clarification_answer: Option<String>,
    /// 指派的数字员工 ID（派发时自动注入该员工的人设与技能）
    #[serde(default)]
    pub employee_id: Option<String>,
    /// 由聊天群组发起时的来源群组 ID
    #[serde(default)]
    pub source_group_id: Option<String>,
    /// 由聊天群组发起时的来源消息 ID
    #[serde(default)]
    pub source_message_id: Option<String>,
    /// 所属长期目标 ID（强绑定 Goal → Task）
    #[serde(default)]
    pub goal_id: Option<String>,
    /// 所属长期目标里程碑 ID（强绑定 Milestone → Task）
    #[serde(default)]
    pub milestone_id: Option<String>,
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
            max_reworks: DEFAULT_MAX_REWORKS,
            clarification_question: None,
            clarification_answer: None,
            employee_id: None,
            source_group_id: None,
            source_message_id: None,
            goal_id: None,
            milestone_id: None,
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
