//! 云端大模型（`cloud_llm`）后台直跑执行器：
//! 复用「数字员工」的权限边界（`permission_level` / `allowed_mcp_tools`）、
//! 进程内 MCP 工具调用、模型分层路由、SSE 流式输出、只读工具并行执行、多模态图片附件与上下文压缩，
//! 让任务工作台与主动巡检无需唤起本地 CLI 或桌面 AI 客户端，即可在后台完成资料调研、文档撰写、
//! 纪要提炼与子任务拆解，并写入 `RESULT.md`。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::cloud_llm::{self, CloudLlmConfig, ModelTier, OpenAiToolCall};
use crate::config::{ConfigBundle, CLOUD_LLM_TOOL_KEY};
use crate::db::{self, DigitalEmployee, Task};
use crate::mcp::{self, McpShared};

use super::context::{append_log, ContextProfile};
use super::usage::publish_progress;
use super::{
    is_aborted, register_child_task, run_verify_command, wait_cancel, EventSink, RunKind,
    RunningProc,
};

const MAX_CLOUD_TOOL_ROUNDS: usize = 8;
const CLOUD_TOOL_RESULT_MAX_CHARS: usize = 16_000;
const STREAM_LOG_FLUSH_INTERVAL: Duration = Duration::from_millis(400);
const STREAM_LOG_FLUSH_CHARS: usize = 120;

pub(crate) struct CloudLaunchCtx {
    pub(crate) run_id: i64,
    pub(crate) task: Task,
    pub(crate) employee: Option<DigitalEmployee>,
    pub(crate) cloud_cfg: CloudLlmConfig,
    pub(crate) workspace_root: PathBuf,
    pub(crate) out_dir: PathBuf,
    pub(crate) run_dir: PathBuf,
    pub(crate) context_path: PathBuf,
    pub(crate) log_path: PathBuf,
    pub(crate) db_handle: Arc<Mutex<Connection>>,
    pub(crate) cfg_handle: Arc<RwLock<ConfigBundle>>,
    pub(crate) running: Arc<Mutex<HashMap<String, RunningProc>>>,
    pub(crate) sink: Arc<dyn EventSink>,
}

/// 判断工具调用是否纯只读无副作用（可安全并发执行且不触发 `possibly_committed`）
pub(crate) fn is_readonly_tool(name: &str) -> bool {
    mcp::scope::is_document(name)
        || matches!(
            name,
            "web_search"
                | "get_goal_board"
                | "get_task_result"
                | "list_tasks"
                | "list_canonical_facts"
                | "list_conflict_tickets"
        )
}

/// 按任务复杂度、复核标签与是否含图片附件自动选择云端模型分层档位
pub(crate) fn select_model_tier(task: &Task, has_images: bool) -> ModelTier {
    if has_images {
        return ModelTier::Vision;
    }
    if task.tags.iter().any(|t| t == "milestone-review") {
        return ModelTier::Reasoning;
    }
    match ContextProfile::infer(task) {
        ContextProfile::Deep => ModelTier::Reasoning,
        ContextProfile::Light => ModelTier::Fast,
        ContextProfile::Standard => ModelTier::Standard,
    }
}

/// 将连续的只读工具调用合并为可并发执行的批次，写/副作用工具保持严格串行顺序
pub(crate) fn partition_tool_call_batches(
    calls: Vec<OpenAiToolCall>,
) -> Vec<(bool, Vec<OpenAiToolCall>)> {
    let mut batches: Vec<(bool, Vec<OpenAiToolCall>)> = Vec::new();
    for tc in calls {
        if is_readonly_tool(&tc.name) {
            if let Some((true, group)) = batches.last_mut() {
                group.push(tc);
            } else {
                batches.push((true, vec![tc]));
            }
        } else {
            batches.push((false, vec![tc]));
        }
    }
    batches
}

fn prepare_tool_args(
    tc: &OpenAiToolCall,
    task: &Task,
    employee: Option<&DigitalEmployee>,
) -> Value {
    let mut args: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
    if !args.is_object() {
        args = json!({});
    }
    if let Some(gid) = &task.goal_id {
        if matches!(
            tc.name.as_str(),
            "submit_goal_evidence"
                | "record_metric_observation"
                | "request_goal_decision"
                | "get_goal_board"
                | "upsert_goal_milestones"
                | "submit_fact_candidate"
                | "list_canonical_facts"
                | "list_conflict_tickets"
        ) {
            args["goal_id"] = json!(gid);
        }
        if matches!(
            tc.name.as_str(),
            "submit_goal_evidence" | "record_metric_observation"
        ) {
            args["task_id"] = json!(task.id);
        }
    }
    if tc.name == "resolve_milestone_review" {
        args["review_task_id"] = json!(task.id);
        args["reviewer_employee_id"] = json!(task.employee_id);
    }
    if tc.name == "create_subtask" {
        if let Some(obj) = args.as_object_mut() {
            if let Some(gid) = &task.goal_id {
                obj.insert("goal_id".into(), json!(gid));
                obj.insert("milestone_id".into(), json!(task.milestone_id));
            }
            if let Some(ref eid) = task.employee_id {
                obj.entry("employee_id".to_string())
                    .or_insert_with(|| json!(eid));
            }
            if let Some(ref wd) = task.work_dir {
                obj.entry("work_dir".to_string())
                    .or_insert_with(|| json!(wd));
            }
        }
    } else if matches!(
        tc.name.as_str(),
        "post_task_review_note" | "reject_and_requeue_task"
    ) {
        if let Some(obj) = args.as_object_mut() {
            if let Some(emp) = employee {
                obj.entry("reviewer_employee_id".to_string())
                    .or_insert_with(|| json!(emp.id));
                obj.entry("reviewer".to_string())
                    .or_insert_with(|| json!(emp.name));
            } else if let Some(ref eid) = task.employee_id {
                obj.entry("reviewer_employee_id".to_string())
                    .or_insert_with(|| json!(eid));
            }
        }
    }
    args
}

/// 复用 `mcp::openai_tool_definitions` 按数字员工权限导出 MCP 工具，
/// 并补充任务工作台专属的 `write_artifact` 与 `request_clarification`。
fn build_task_tools(employee: Option<&DigitalEmployee>) -> Vec<Value> {
    let (perm_level, allowed_tools): (&str, Vec<String>) = match employee {
        Some(emp) => (emp.permission_level.as_str(), emp.allowed_mcp_tools.clone()),
        None => ("full_local", vec!["*".to_string()]),
    };
    let mut tools = mcp::openai_tool_definitions(perm_level, &allowed_tools);
    tools.push(json!({
        "type": "function",
        "function": {
            "name": "write_artifact",
            "description": "在当前任务产物目录写入交付文件（如 RESULT.md、report.md、checklist.csv）",
            "parameters": {
                "type": "object",
                "properties": {
                    "filename": {
                        "type": "string",
                        "description": "产物相对文件名，不能包含 .. 或绝对路径"
                    },
                    "content": { "type": "string", "description": "完整文本内容" }
                },
                "required": ["filename", "content"]
            }
        }
    }));
    tools.push(json!({
        "type": "function",
        "function": {
            "name": "request_clarification",
            "description": "当任务目标存在关键歧义或缺少必要决策信息时，挂起任务并向用户提出明确问题",
            "parameters": {
                "type": "object",
                "properties": {
                    "question": {
                        "type": "string",
                        "description": "需要用户拍板或补充的问题"
                    }
                },
                "required": ["question"]
            }
        }
    }));
    tools
}

fn safe_artifact_path(out_dir: &Path, raw_name: &str) -> Result<PathBuf, String> {
    let cleaned = raw_name.trim().replace('\\', "/");
    if cleaned.is_empty()
        || cleaned.starts_with('/')
        || cleaned.contains("..")
        || cleaned.contains(':')
    {
        return Err(format!("非法产物文件名: {raw_name}"));
    }
    let rel = Path::new(&cleaned);
    let mut target = out_dir.to_path_buf();
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(seg) => target.push(seg),
            _ => return Err(format!("非法产物路径片段: {raw_name}")),
        }
    }
    Ok(target)
}

fn execute_write_artifact(out_dir: &Path, args: &Value) -> Result<String, String> {
    let filename = args.get("filename").and_then(Value::as_str).unwrap_or("");
    let content = args.get("content").and_then(Value::as_str).unwrap_or("");
    let target = safe_artifact_path(out_dir, filename)?;
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&target, content).map_err(|e| format!("写入产物失败: {e}"))?;
    Ok(format!("已写入产物文件：{filename}"))
}

fn build_system_prompt(employee: Option<&DigitalEmployee>) -> String {
    let base_persona = match employee {
        Some(emp) if !emp.persona_prompt.trim().is_empty() => emp.persona_prompt.trim().to_string(),
        Some(emp) => format!("你是数字员工「{}」（{}）。", emp.name, emp.role),
        None => "你是 WorkSinan（司南）任务工作台的后台云端执行助手。".to_string(),
    };
    format!(
        "{base_persona}\n\n\
        请认真阅读完整任务上下文并直接完成交付。\n\
        1. 你可以使用已授权的 WorkSinan 工具检索或沉淀知识库文档、查询/创建/派发下游任务、\
        更新项目记忆，以及调用 `write_artifact` 向当前任务产物目录写入交付文件。\n\
        2. 如果需求存在关键歧义或高风险决策必须由用户拍板，请调用 `request_clarification`。\n\
        3. 任务完成时，请输出结构清晰、可直接审阅的中文 Markdown 交付结论（包含核心结论、详细产出与后续建议）。"
    )
}

fn flush_stream_buffer(
    buf: &mut String,
    log_path: &Path,
    sink: &Arc<dyn EventSink>,
    task_id: &str,
) {
    let text = buf.trim();
    if !text.is_empty() {
        let line = format!("[stream] {}", text.replace('\n', " "));
        append_log(log_path, &line);
        sink.log(task_id, &line);
    }
    buf.clear();
}

pub(crate) fn launch_cloud(ctx: CloudLaunchCtx) -> Result<(), String> {
    let CloudLaunchCtx {
        run_id,
        task,
        employee,
        cloud_cfg,
        workspace_root,
        out_dir,
        run_dir,
        context_path,
        log_path,
        db_handle,
        cfg_handle,
        running,
        sink,
    } = ctx;

    let task_id = task.id.clone();

    let proc_entry = RunningProc::new(0, CLOUD_LLM_TOOL_KEY.to_string(), RunKind::Cloud)
        .with_work_dir(task.work_dir.clone());
    let cancel = proc_entry.cancel.clone();
    if let Ok(mut map) = running.lock() {
        map.insert(task_id.clone(), proc_entry);
    }

    let mut tools = build_task_tools(employee.as_ref());
    let mode = task.autonomy_mode.as_deref().unwrap_or("smart");
    // 仅在员工已有授权的工具集合内收窄能力。高度自治也不能突破项目边界。
    if mode != "autonomous" {
        tools.retain(|tool| {
            let name = tool
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            !matches!(
                name,
                "create_subtask" | "dispatch_task" | "upsert_goal_milestones"
            ) || (mode == "smart"
                && employee
                    .as_ref()
                    .is_some_and(|e| e.allowed_mcp_tools.iter().any(|v| v == name)))
        });
    }
    if db_handle
        .lock()
        .map(|c| db::chat_topics::partitioned(&c))
        .unwrap_or(true)
    {
        tools.retain(|def| {
            def.pointer("/function/name")
                .and_then(Value::as_str)
                .is_some_and(|name| {
                    mcp::scope::is_document(name)
                        || matches!(
                            name,
                            "request_clarification" | "write_artifact" | "web_search"
                        )
                        || (task.goal_id.is_some()
                            && matches!(
                                name,
                                "get_goal_board"
                                    | "request_goal_decision"
                                    | "submit_goal_evidence"
                                    | "record_metric_observation"
                                    | "resolve_milestone_review"
                            ))
                })
        });
    }
    let has_image_attachments = task.attachments.iter().any(|a| a.kind == "image");
    let initial_tier = select_model_tier(&task, has_image_attachments);
    let initial_model = cloud_cfg.model_for_tier(initial_tier).to_string();
    let emp_label = employee
        .as_ref()
        .map(|e| format!("，数字员工：{} (@{})", e.name, e.handle))
        .unwrap_or_default();
    let start_msg = format!(
        "[WorkSinan] 启动云端大模型直跑（模型：{initial_model}，档位：{}{}），已挂载 {} 个工具",
        initial_tier.label(),
        emp_label,
        tools.len()
    );
    append_log(&log_path, &start_msg);
    sink.log(&task_id, &start_msg);
    publish_progress(&db_handle, &sink, &task_id, 15);

    tokio::spawn(async move {
        let context_text = fs::read_to_string(&context_path).unwrap_or_default();
        let clipped_context: String = context_text.chars().take(28_000).collect();

        let system_prompt = build_system_prompt(employee.as_ref());
        let user_prompt = format!(
            "请完成以下任务并输出最终交付结果：\n\n- 任务标题：{}\n- 产物目录：{}\n\n---\n\n{}",
            task.title,
            out_dir.display(),
            clipped_context
        );

        let mut image_urls: Vec<String> = Vec::new();
        for att in task
            .attachments
            .iter()
            .filter(|a| a.kind == "image")
            .take(6)
        {
            if let Ok(data_url) = crate::attachments::read_attachment(&workspace_root, att) {
                if data_url.starts_with("data:image/") {
                    image_urls.push(data_url);
                }
            }
        }
        let has_multimodal_images = !image_urls.is_empty();
        let mut active_tier = select_model_tier(&task, has_multimodal_images);
        let user_msg_json = if has_multimodal_images {
            let mut parts = vec![json!({ "type": "text", "text": user_prompt.clone() })];
            for url in image_urls {
                parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
            }
            json!({ "role": "user", "content": parts })
        } else {
            json!({ "role": "user", "content": user_prompt.clone() })
        };

        let mut messages: Vec<Value> = vec![
            json!({ "role": "system", "content": system_prompt }),
            user_msg_json,
        ];

        let mcp_shared = Arc::new(McpShared {
            db: db_handle.clone(),
            cfg: cfg_handle.clone(),
            running: running.clone(),
            sink: sink.clone(),
        });

        let mut total_input_tokens: i64 = 0;
        let mut total_output_tokens: i64 = 0;
        let mut total_tokens: i64 = 0;
        let mut total_cached_tokens: i64 = 0;
        let mut possibly_committed = false;
        let mut final_reply = String::new();
        let mut failure_reason: Option<String> = None;
        let mut clarification_question: Option<String> = None;
        let mut last_progress: i64 = 15;
        let is_readonly_emp = employee
            .as_ref()
            .is_some_and(|e| e.permission_level == "readonly");

        for round in 1..=MAX_CLOUD_TOOL_ROUNDS {
            if is_aborted(&running, &task_id) {
                break;
            }
            let round_msg = format!("[WorkSinan] 云端推理第 {round}/{MAX_CLOUD_TOOL_ROUNDS} 轮…");
            append_log(&log_path, &round_msg);
            sink.log(&task_id, &round_msg);

            if round > 1 {
                crate::chat_orchestrator::compact_old_tool_messages(&mut messages, 4);
            }

            let mut stream_buf = String::new();
            let mut last_flush = Instant::now();
            let step_result = tokio::select! {
                _ = wait_cancel(&cancel) => {
                    let msg = "[WorkSinan] 收到中止指令，已停止云端模型执行";
                    append_log(&log_path, msg);
                    sink.log(&task_id, msg);
                    break;
                }
                res = cloud_llm::chat_step_stream_with_tools_for_tier(
                    &cloud_cfg,
                    active_tier,
                    &messages,
                    &tools,
                    |delta| {
                        stream_buf.push_str(delta);
                        if stream_buf.contains('\n')
                            || stream_buf.chars().count() >= STREAM_LOG_FLUSH_CHARS
                            || last_flush.elapsed() >= STREAM_LOG_FLUSH_INTERVAL
                        {
                            flush_stream_buffer(&mut stream_buf, &log_path, &sink, &task_id);
                            last_flush = Instant::now();
                        }
                    },
                ) => res,
            };
            flush_stream_buffer(&mut stream_buf, &log_path, &sink, &task_id);

            let step = match step_result {
                Ok(s) => s,
                Err(err)
                    if round == 1
                        && has_multimodal_images
                        && (err.contains("HTTP 400") || err.contains("HTTP 422")) =>
                {
                    let note = "[WorkSinan] 当前云端模型不支持图片多模态输入，已自动降级为纯文本上下文重试…";
                    append_log(&log_path, note);
                    sink.log(&task_id, note);
                    active_tier = select_model_tier(&task, false);
                    messages[1] = json!({
                        "role": "user",
                        "content": format!(
                            "{user_prompt}\n\n> 注：当前云端模型不支持直接识图，图片附件已保存为本地路径。"
                        )
                    });
                    let mut retry_buf = String::new();
                    let mut retry_flush = Instant::now();
                    let retry_res = tokio::select! {
                        _ = wait_cancel(&cancel) => {
                            let msg = "[WorkSinan] 收到中止指令，已停止云端模型执行";
                            append_log(&log_path, msg);
                            sink.log(&task_id, msg);
                            break;
                        }
                        res = cloud_llm::chat_step_stream_with_tools_for_tier(
                            &cloud_cfg,
                            active_tier,
                            &messages,
                            &tools,
                            |delta| {
                                retry_buf.push_str(delta);
                                if retry_buf.contains('\n')
                                    || retry_buf.chars().count() >= STREAM_LOG_FLUSH_CHARS
                                    || retry_flush.elapsed() >= STREAM_LOG_FLUSH_INTERVAL
                                {
                                    flush_stream_buffer(&mut retry_buf, &log_path, &sink, &task_id);
                                    retry_flush = Instant::now();
                                }
                            },
                        ) => res,
                    };
                    flush_stream_buffer(&mut retry_buf, &log_path, &sink, &task_id);
                    match retry_res {
                        Ok(s) => s,
                        Err(retry_err) => {
                            failure_reason = Some(retry_err);
                            break;
                        }
                    }
                }
                Err(err) => {
                    failure_reason = Some(err);
                    break;
                }
            };
            total_input_tokens += step.input_tokens;
            total_output_tokens += step.output_tokens;
            total_tokens += step.total_tokens;
            total_cached_tokens += step.cached_tokens;

            let next_prog = (15 + round as i64 * 9).min(88);
            if next_prog > last_progress {
                last_progress = next_prog;
                publish_progress(&db_handle, &sink, &task_id, next_prog);
            }

            if step.tool_calls.is_empty() {
                final_reply = step.content;
                break;
            }

            messages.push(step.assistant_message);
            let batches = partition_tool_call_batches(step.tool_calls);
            let mut aborted_during_tools = false;

            for (is_readonly_batch, batch) in batches {
                if is_aborted(&running, &task_id) {
                    aborted_during_tools = true;
                    break;
                }

                // 连续多个只读工具调用并行执行，按原始顺序回填 tool 消息
                if is_readonly_batch && batch.len() > 1 {
                    let par_msg = format!("[WorkSinan] 并行执行 {} 个只读工具调用…", batch.len());
                    append_log(&log_path, &par_msg);
                    sink.log(&task_id, &par_msg);

                    let mut results: Vec<Option<(String, String, String)>> =
                        vec![None; batch.len()];
                    let mut join_set = tokio::task::JoinSet::new();
                    for (idx, tc) in batch.into_iter().enumerate() {
                        let authorized = tools.iter().any(|def| {
                            def.pointer("/function/name").and_then(Value::as_str)
                                == Some(tc.name.as_str())
                        });
                        if !authorized {
                            results[idx] = Some((
                                tc.id,
                                tc.name,
                                "该工具不在当前任务的授权范围内".to_string(),
                            ));
                            continue;
                        }
                        let args = prepare_tool_args(&tc, &task, employee.as_ref());
                        let call_log = format!("[tool] 调用 {}({})", tc.name, tc.arguments);
                        append_log(&log_path, &call_log);
                        sink.log(&task_id, &call_log);

                        let shared = mcp_shared.clone();
                        let project_id = task.project_id.clone();
                        join_set.spawn(async move {
                            let (raw_output, _is_err) = mcp::scope::execute(
                                &shared,
                                project_id.as_deref(),
                                &tc.name,
                                &args,
                                is_readonly_emp,
                            )
                            .await;
                            (idx, tc.id, tc.name, raw_output)
                        });
                    }

                    while !join_set.is_empty() {
                        let next = tokio::select! {
                            _ = wait_cancel(&cancel) => {
                                join_set.abort_all();
                                let msg = "[WorkSinan] 收到中止指令，已停止并行工具调用";
                                append_log(&log_path, msg);
                                sink.log(&task_id, msg);
                                aborted_during_tools = true;
                                break;
                            }
                            res = join_set.join_next() => res,
                        };
                        match next {
                            Some(Ok((idx, tc_id, tc_name, raw_output))) => {
                                results[idx] = Some((tc_id, tc_name, raw_output));
                            }
                            Some(Err(err)) => {
                                eprintln!("并行只读工具执行任务异常: {err}");
                            }
                            None => break,
                        }
                    }

                    if aborted_during_tools {
                        break;
                    }

                    for item in results.into_iter().flatten() {
                        let (tc_id, tc_name, output) = item;
                        let clipped_output: String =
                            output.chars().take(CLOUD_TOOL_RESULT_MAX_CHARS).collect();
                        let preview: String = clipped_output.chars().take(180).collect();
                        let res_log = format!("[tool] {tc_name} -> {}", preview.replace('\n', " "));
                        append_log(&log_path, &res_log);
                        sink.log(&task_id, &res_log);
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tc_id,
                            "content": clipped_output
                        }));
                    }
                    continue;
                }

                for tc in batch {
                    if is_aborted(&running, &task_id) {
                        aborted_during_tools = true;
                        break;
                    }
                    if !tools.iter().any(|def| {
                        def.pointer("/function/name").and_then(Value::as_str)
                            == Some(tc.name.as_str())
                    }) {
                        messages.push(json!({"role":"tool","tool_call_id":tc.id,"content":"该工具不在当前任务的授权范围内"}));
                        continue;
                    }
                    if !is_readonly_tool(&tc.name) {
                        possibly_committed = true;
                    }
                    let args = prepare_tool_args(&tc, &task, employee.as_ref());

                    let call_log = if tc.name == "resolve_milestone_review" {
                        "[tool] 提交独立复核".to_owned()
                    } else {
                        format!("[tool] 调用 {}({})", tc.name, tc.arguments)
                    };
                    append_log(&log_path, &call_log);
                    sink.log(&task_id, &call_log);

                    if tc.name == "request_clarification" {
                        let question = args
                            .get("question")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        if question.is_empty() {
                            messages.push(json!({
                                "role": "tool",
                                "tool_call_id": tc.id,
                                "content": "澄清问题不能为空"
                            }));
                            continue;
                        }
                        clarification_question = Some(question.to_string());
                        break;
                    }

                    let output = if tc.name == "write_artifact" {
                        match execute_write_artifact(&out_dir, &args) {
                            Ok(msg) => {
                                sink.output_changed(&task_id);
                                msg
                            }
                            Err(e) => e,
                        }
                    } else {
                        let (raw_output, _is_err) = tokio::select! {
                            _ = wait_cancel(&cancel) => {
                                let msg = "[WorkSinan] 收到中止指令，已停止工具调用";
                                append_log(&log_path, msg);
                                sink.log(&task_id, msg);
                                aborted_during_tools = true;
                                break;
                            }
                            res = mcp::scope::execute(
                                &mcp_shared,
                                task.project_id.as_deref(),
                                &tc.name,
                                &args,
                                is_readonly_emp,
                            ) => res,
                        };
                        if let Ok(parsed_out) = serde_json::from_str::<Value>(&raw_output) {
                            if let Some(tid) = parsed_out.get("taskId").and_then(Value::as_str) {
                                if !tid.is_empty() {
                                    register_child_task(&running, &task_id, tid);
                                }
                            }
                        }
                        raw_output
                    };

                    let clipped_output: String =
                        output.chars().take(CLOUD_TOOL_RESULT_MAX_CHARS).collect();
                    let preview: String = clipped_output.chars().take(180).collect();
                    let res_log = format!("[tool] {} -> {}", tc.name, preview.replace('\n', " "));
                    append_log(&log_path, &res_log);
                    sink.log(&task_id, &res_log);

                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": tc.id,
                        "content": clipped_output
                    }));
                }
                if clarification_question.is_some() || aborted_during_tools {
                    break;
                }
            }
            if clarification_question.is_some() || aborted_during_tools {
                break;
            }
        }

        let aborted = is_aborted(&running, &task_id);

        // 若模型发起人机澄清，挂起任务等待用户回复
        if !aborted {
            if let Some(question) = clarification_question {
                if let Ok(mut map) = running.lock() {
                    map.remove(&task_id);
                }
                let msg = format!("[WorkSinan] 云端助手发起人工澄清：{question}");
                append_log(&log_path, &msg);
                sink.log(&task_id, &msg);
                if let Ok(conn) = db_handle.lock() {
                    let _ = db::finish_run(&conn, run_id, 0);
                    let _ = db::set_task_clarification_question(&conn, &task_id, &question);
                    let _ = db::add_run_quota_log(
                        &conn,
                        Some(run_id),
                        CLOUD_LLM_TOOL_KEY,
                        Some(&task_id),
                        total_input_tokens,
                        total_output_tokens,
                        0.0,
                        1,
                        if total_tokens > 0 {
                            "json"
                        } else {
                            "unavailable"
                        },
                    );
                    if let Some(ref gid) = task.goal_id {
                        if total_tokens > 0 {
                            let _ = db::consume_goal_token_budget(
                                &conn,
                                gid,
                                total_tokens,
                                &db::today_date_string(),
                            );
                        }
                    }
                }
                sink.status(&task_id, "waiting_review", last_progress);
                crate::scheduler::wake_tasks();
                sink.notify(
                    "AI 请求澄清",
                    &format!("「{}」需要你确认：{question}", task.title),
                );
                return;
            }
        }

        // 若达到轮次上限仍未输出正文且未生成产物，追加一轮不带 tools 的总结请求
        if !aborted
            && failure_reason.is_none()
            && final_reply.trim().is_empty()
            && !super::artifacts::has_deliverable_artifact(&out_dir)
        {
            let synth_msg = "[WorkSinan] 工具调用结束，正在汇总最终交付结论…";
            append_log(&log_path, synth_msg);
            sink.log(&task_id, synth_msg);
            messages.push(json!({
                "role": "user",
                "content": "工具调用已结束，请不要再调用任何工具。请直接根据以上上下文与工具结果，输出结构清晰、可直接审阅的最终中文 Markdown 交付结论。"
            }));
            let mut synth_buf = String::new();
            let mut synth_flush = Instant::now();
            let synth_res = tokio::select! {
                _ = wait_cancel(&cancel) => None,
                res = cloud_llm::chat_step_stream_with_tools_for_tier(
                    &cloud_cfg,
                    active_tier,
                    &messages,
                    &[],
                    |delta| {
                        synth_buf.push_str(delta);
                        if synth_buf.contains('\n')
                            || synth_buf.chars().count() >= STREAM_LOG_FLUSH_CHARS
                            || synth_flush.elapsed() >= STREAM_LOG_FLUSH_INTERVAL
                        {
                            flush_stream_buffer(&mut synth_buf, &log_path, &sink, &task_id);
                            synth_flush = Instant::now();
                        }
                    },
                ) => Some(res),
            };
            flush_stream_buffer(&mut synth_buf, &log_path, &sink, &task_id);
            if let Some(Ok(step)) = synth_res {
                total_input_tokens += step.input_tokens;
                total_output_tokens += step.output_tokens;
                total_tokens += step.total_tokens;
                total_cached_tokens += step.cached_tokens;
                if !step.content.trim().is_empty() {
                    final_reply = step.content;
                }
            }
        }

        let aborted = is_aborted(&running, &task_id);

        // 若正常结束且产物目录还没有 RESULT.md，自动把模型最终回复落盘为 RESULT.md
        if !aborted && failure_reason.is_none() {
            let result_md = out_dir.join("RESULT.md");
            let has_result = fs::metadata(&result_md)
                .map(|m| m.len() > 0)
                .unwrap_or(false);
            if !has_result {
                let body = final_reply.trim();
                if body.is_empty() {
                    if !super::artifacts::has_deliverable_artifact(&out_dir) {
                        failure_reason = Some(
                            "云端模型未返回正文内容且未生成交付产物，判定执行失败".to_string(),
                        );
                    }
                } else {
                    let doc = format!("# {}\n\n{}\n", task.title, body);
                    if let Err(e) = fs::write(&result_md, doc) {
                        failure_reason = Some(format!("写入 RESULT.md 失败: {e}"));
                    } else {
                        sink.output_changed(&task_id);
                    }
                }
            }
        }

        // 若配置了自动验收命令，执行验收门禁
        let mut verify_error: Option<String> = None;
        if !aborted && failure_reason.is_none() {
            possibly_committed = true;
            let generation = db_handle
                .lock()
                .map_err(|_| "数据库不可用".to_string())
                .and_then(|c| super::checkpoint::mark(&c, run_id, "generated"));
            if let Err(err) = generation {
                verify_error = Some(err);
            } else if let Some(cmd) = task
                .verify_cmd
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                publish_progress(&db_handle, &sink, &task_id, 95);
                let started = db_handle
                    .lock()
                    .map_err(|_| "数据库不可用".to_string())
                    .and_then(|c| super::checkpoint::mark(&c, run_id, "verifying"));
                verify_error = match started {
                    Err(err) => Some(err),
                    Ok(()) => run_verify_command(
                        &run_dir, cmd, &log_path, &task_id, &running, &cancel, &sink,
                    )
                    .await
                    .and_then(|()| {
                        let conn = db_handle.lock().map_err(|_| "数据库不可用")?;
                        let current = db::get_task(&conn, &task_id)?.ok_or("任务不存在")?;
                        super::checkpoint::verified(&conn, run_id, &workspace_root, &current)
                    })
                    .err(),
                };
            }
        }

        let aborted = is_aborted(&running, &task_id);
        if let Ok(mut map) = running.lock() {
            map.remove(&task_id);
        }

        let final_error = failure_reason.or(verify_error);
        let mut will_retry_attempt: Option<i64> = None;
        let (status, progress, exit_code) = if aborted {
            ("failed", last_progress, -1)
        } else if let Some(ref reason) = final_error {
            if super::checkpoint::can_retry_cloud(reason, possibly_committed)
                && task.retry_count < task.max_retries
            {
                let attempt = task.retry_count + 1;
                let retry_note = format!(
                    "自动自愈重试（第 {attempt}/{} 次）原因：{reason}",
                    task.max_retries
                );
                if db_handle.lock().is_ok_and(|conn| {
                    super::checkpoint::mark(&conn, run_id, "not_started").is_ok()
                        && db::increment_task_retry(&conn, &task_id, &retry_note).is_ok()
                }) {
                    will_retry_attempt = Some(attempt);
                    ("todo", 0, 1)
                } else {
                    ("failed", last_progress, 1)
                }
            } else {
                ("failed", last_progress, 1)
            }
        } else if task.auto_approve
            && db_handle
                .lock()
                .is_ok_and(|c| !crate::knowledge::needs_review(&c, &task_id))
        {
            ("done", 100, 0)
        } else {
            ("waiting_review", 100, 0)
        };

        if let Ok(conn) = db_handle.lock() {
            let _ = db::finish_run(&conn, run_id, exit_code);
            let _ = db::add_run_quota_log(
                &conn,
                Some(run_id),
                CLOUD_LLM_TOOL_KEY,
                Some(&task_id),
                total_input_tokens,
                total_output_tokens,
                0.0,
                1,
                if total_tokens > 0 {
                    "json"
                } else {
                    "unavailable"
                },
            );
            if let Some(ref gid) = task.goal_id {
                if total_tokens > 0 {
                    let _ = db::consume_goal_token_budget(
                        &conn,
                        gid,
                        total_tokens,
                        &db::today_date_string(),
                    );
                }
            }
            if will_retry_attempt.is_none() {
                if status == "done" && task.auto_approve {
                    if let Err(err) = db::auto_complete(&conn, &task_id, "云端执行并通过自动验收")
                    {
                        eprintln!("自动验收未生效: {err}");
                    }
                } else {
                    let _ = db::set_task_status(&conn, &task_id, status, Some(progress));
                    if status == "failed" && !aborted {
                        if let Some(ref reason) = final_error {
                            let summary_note: String = reason.chars().take(260).collect();
                            let _ = db::set_task_review_note(&conn, &task_id, &summary_note);
                        }
                    }
                }
            }
        }

        let cache_note = if total_cached_tokens > 0 {
            format!("（其中缓存命中 {total_cached_tokens} tokens）")
        } else {
            String::new()
        };
        let summary = format!(
            "[WorkSinan] 云端执行结束：状态 {status}，累计消耗 {total_tokens} tokens{cache_note}"
        );
        append_log(&log_path, &summary);
        sink.log(&task_id, &summary);
        sink.status(&task_id, status, progress);
        crate::scheduler::wake_tasks();

        if aborted {
            sink.notify("任务已中止", &format!("「{}」已手动中止", task.title));
        } else if let Some(attempt) = will_retry_attempt {
            sink.notify(
                "任务将自动重试",
                &format!(
                    "「{}」将进入第 {attempt}/{} 次自动重试",
                    task.title, task.max_retries
                ),
            );
        } else if status == "done" {
            sink.notify(
                "云端任务已完成",
                &format!("「{}」已由云端模型自动完成并归档", task.title),
            );
        } else if status == "waiting_review" {
            sink.notify(
                "云端任务执行完成",
                &format!("「{}」已生成产物，等待审核", task.title),
            );
        } else {
            let detail = final_error
                .as_deref()
                .and_then(|s| s.lines().next())
                .unwrap_or("请查看运行日志");
            sink.notify("云端任务执行失败", &format!("「{}」{detail}", task.title));
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_names(tools: &[Value]) -> Vec<String> {
        tools
            .iter()
            .filter_map(|v| v.pointer("/function/name").and_then(Value::as_str))
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn build_task_tools_reuses_mcp_permissions_and_adds_task_tools() {
        let full = tool_names(&build_task_tools(None));
        assert!(full.contains(&"search_workspace_docs".to_string()));
        assert!(full.contains(&"create_subtask".to_string()));
        assert!(full.contains(&"dispatch_task".to_string()));
        assert!(full.contains(&"write_artifact".to_string()));
        assert!(full.contains(&"request_clarification".to_string()));

        let readonly_emp = DigitalEmployee {
            id: "e1".to_string(),
            name: "只读参谋".to_string(),
            handle: "ro".to_string(),
            role: "分析师".to_string(),
            avatar_color: "indigo".to_string(),
            bio: String::new(),
            persona_prompt: String::new(),
            skills: Vec::new(),
            runtime_mode: "cloud_llm".to_string(),
            tool_key: None,
            default_work_dir: None,
            default_verify_cmd: None,
            permission_level: "readonly".to_string(),
            allowed_mcp_tools: vec!["*".to_string()],
            profile: Default::default(),
            enabled: true,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let ro = tool_names(&build_task_tools(Some(&readonly_emp)));
        assert!(ro.contains(&"search_workspace_docs".to_string()));
        assert!(!ro.contains(&"create_subtask".to_string()));
        assert!(!ro.contains(&"write_workspace_doc".to_string()));
        assert!(ro.contains(&"write_artifact".to_string()));
        assert!(ro.contains(&"request_clarification".to_string()));

        let custom_emp = DigitalEmployee {
            permission_level: "full_local".to_string(),
            allowed_mcp_tools: vec!["list_tasks".to_string()],
            ..readonly_emp
        };
        let custom = tool_names(&build_task_tools(Some(&custom_emp)));
        assert!(custom.contains(&"list_tasks".to_string()));
        assert!(!custom.contains(&"search_workspace_docs".to_string()));
        assert!(custom.contains(&"write_artifact".to_string()));
        assert!(custom.contains(&"request_clarification".to_string()));
    }

    #[test]
    fn safe_artifact_path_rejects_traversal_and_absolute_paths() {
        let dir = tempfile::tempdir().unwrap();
        assert!(safe_artifact_path(dir.path(), "../secret.txt").is_err());
        assert!(safe_artifact_path(dir.path(), "/etc/passwd").is_err());
        assert!(safe_artifact_path(dir.path(), "C:\\a.txt").is_err());
        let ok = safe_artifact_path(dir.path(), "reports/RESULT.md").unwrap();
        assert_eq!(ok, dir.path().join("reports").join("RESULT.md"));
    }

    #[test]
    fn select_model_tier_routes_vision_reasoning_fast_and_standard() {
        let mut task = Task::new(
            "修复分页按钮样式".into(),
            String::new(),
            None,
            false,
            vec![],
        );
        assert_eq!(select_model_tier(&task, false), ModelTier::Standard);
        assert_eq!(select_model_tier(&task, true), ModelTier::Vision);

        task.title = "每日巡检日报汇总".into();
        assert_eq!(select_model_tier(&task, false), ModelTier::Fast);

        task.title = "系统核心架构深度评审".into();
        assert_eq!(select_model_tier(&task, false), ModelTier::Reasoning);

        task.title = "普通标题".into();
        task.tags = vec!["milestone-review".into()];
        assert_eq!(select_model_tier(&task, false), ModelTier::Reasoning);
    }

    #[test]
    fn partition_tool_call_batches_groups_consecutive_readonly_calls() {
        let calls = vec![
            OpenAiToolCall {
                id: "1".into(),
                name: "search_workspace_docs".into(),
                arguments: "{}".into(),
            },
            OpenAiToolCall {
                id: "2".into(),
                name: "web_search".into(),
                arguments: "{}".into(),
            },
            OpenAiToolCall {
                id: "3".into(),
                name: "write_artifact".into(),
                arguments: "{}".into(),
            },
            OpenAiToolCall {
                id: "4".into(),
                name: "list_tasks".into(),
                arguments: "{}".into(),
            },
            OpenAiToolCall {
                id: "5".into(),
                name: "get_goal_board".into(),
                arguments: "{}".into(),
            },
        ];
        let batches = partition_tool_call_batches(calls);
        assert_eq!(batches.len(), 3);
        assert!(batches[0].0);
        assert_eq!(batches[0].1.len(), 2);
        assert!(!batches[1].0);
        assert_eq!(batches[1].1[0].name, "write_artifact");
        assert!(batches[2].0);
        assert_eq!(batches[2].1.len(), 2);
    }
}
