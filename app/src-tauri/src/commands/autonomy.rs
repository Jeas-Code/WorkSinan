use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{Duration, Local};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::db::{self, Task, Trigger};
use crate::{config, runner, AppSink, AppState};

// ------------------------------------------------------------------ 定时触发器

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerInputDto {
    pub name: String,
    pub enabled: Option<bool>,
    pub schedule_kind: String,
    pub schedule_value: String,
    pub task_title: String,
    pub task_description: Option<String>,
    pub assigned_tool: Option<String>,
    pub work_dir: Option<String>,
    pub verify_cmd: Option<String>,
    pub auto_run: Option<bool>,
    pub auto_approve: Option<bool>,
    pub max_retries: Option<i64>,
    pub priority: Option<i64>,
    pub tags: Option<Vec<String>>,
    pub context_doc_ids: Option<Vec<String>>,
}

#[tauri::command]
pub fn list_triggers(state: State<'_, AppState>) -> Result<Vec<Trigger>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_triggers(&conn)
}

#[tauri::command]
pub fn create_trigger(
    app: AppHandle,
    state: State<'_, AppState>,
    input: TriggerInputDto,
) -> Result<Trigger, String> {
    let name = input.name.trim().to_string();
    let task_title = input.task_title.trim().to_string();
    if name.is_empty() || task_title.is_empty() {
        return Err("触发器名称与任务标题不能为空".to_string());
    }
    let next_run_at = db::compute_next_run(&input.schedule_kind, &input.schedule_value)?;
    let now = db::now_string();
    let tags = db::normalize_tags(&input.tags.unwrap_or_default())?;
    let mut context_doc_ids = input.context_doc_ids.unwrap_or_default();
    context_doc_ids.retain(|id| !id.trim().is_empty());
    context_doc_ids.sort();
    context_doc_ids.dedup();
    let trigger = Trigger {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        enabled: input.enabled.unwrap_or(true),
        schedule_kind: input.schedule_kind.trim().to_string(),
        schedule_value: input.schedule_value.trim().to_string(),
        task_title,
        task_description: input
            .task_description
            .unwrap_or_default()
            .trim()
            .to_string(),
        assigned_tool: input.assigned_tool.filter(|s| !s.trim().is_empty()),
        work_dir: input.work_dir.filter(|s| !s.trim().is_empty()),
        verify_cmd: input.verify_cmd.filter(|s| !s.trim().is_empty()),
        auto_run: input.auto_run.unwrap_or(true),
        auto_approve: input.auto_approve.unwrap_or(false),
        max_retries: input.max_retries.unwrap_or(1).clamp(0, 5),
        priority: input.priority.unwrap_or(0).clamp(0, 2),
        tags,
        context_doc_ids,
        last_run_at: None,
        next_run_at: Some(next_run_at),
        created_at: now.clone(),
        updated_at: now,
    };
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::insert_trigger(&conn, &trigger)?;
    }
    let _ = app.emit("triggers-changed", json!({ "reason": "created" }));
    Ok(trigger)
}

#[tauri::command]
pub fn update_trigger(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    input: TriggerInputDto,
) -> Result<Trigger, String> {
    let existing = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_trigger(&conn, &id)?.ok_or_else(|| "定时触发器不存在".to_string())?
    };
    let name = input.name.trim().to_string();
    let task_title = input.task_title.trim().to_string();
    if name.is_empty() || task_title.is_empty() {
        return Err("触发器名称与任务标题不能为空".to_string());
    }
    let next_run_at = db::compute_next_run(&input.schedule_kind, &input.schedule_value)?;
    let tags = db::normalize_tags(&input.tags.unwrap_or_default())?;
    let mut context_doc_ids = input.context_doc_ids.unwrap_or(existing.context_doc_ids);
    context_doc_ids.retain(|id| !id.trim().is_empty());
    context_doc_ids.sort();
    context_doc_ids.dedup();
    let updated = Trigger {
        id: existing.id,
        name,
        enabled: input.enabled.unwrap_or(existing.enabled),
        schedule_kind: input.schedule_kind.trim().to_string(),
        schedule_value: input.schedule_value.trim().to_string(),
        task_title,
        task_description: input
            .task_description
            .unwrap_or_default()
            .trim()
            .to_string(),
        assigned_tool: input.assigned_tool.filter(|s| !s.trim().is_empty()),
        work_dir: input.work_dir.filter(|s| !s.trim().is_empty()),
        verify_cmd: input.verify_cmd.filter(|s| !s.trim().is_empty()),
        auto_run: input.auto_run.unwrap_or(existing.auto_run),
        auto_approve: input.auto_approve.unwrap_or(existing.auto_approve),
        max_retries: input
            .max_retries
            .unwrap_or(existing.max_retries)
            .clamp(0, 5),
        priority: input.priority.unwrap_or(existing.priority).clamp(0, 2),
        tags,
        context_doc_ids,
        last_run_at: existing.last_run_at,
        next_run_at: Some(next_run_at),
        created_at: existing.created_at,
        updated_at: db::now_string(),
    };
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::update_trigger(&conn, &updated)?;
    }
    let _ = app.emit("triggers-changed", json!({ "reason": "updated" }));
    Ok(updated)
}

#[tauri::command]
pub fn delete_trigger(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_trigger(&conn, &id)?;
    }
    let _ = app.emit("triggers-changed", json!({ "reason": "deleted" }));
    Ok(())
}

/// 立即试跑一次定时触发器，生成待办任务并更新 last_run_at
#[tauri::command]
pub fn run_trigger_now(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Task, String> {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let now_str = db::now_string();
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let trigger = db::get_trigger(&conn, &id)?.ok_or_else(|| "定时触发器不存在".to_string())?;
        let title = trigger.task_title.replace("{date}", &today);
        let desc = trigger.task_description.replace("{date}", &today);
        let mut task = Task::new(
            title,
            desc,
            trigger.assigned_tool.clone(),
            trigger.auto_run,
            trigger.context_doc_ids.clone(),
        );
        task.work_dir = trigger.work_dir.clone();
        task.verify_cmd = trigger.verify_cmd.clone();
        task.auto_approve = trigger.auto_approve;
        task.max_retries = trigger.max_retries;
        task.priority = trigger.priority;
        task.tags = trigger.tags.clone();
        db::insert_task(&conn, &task)?;
        if let Ok(next_at) = db::compute_next_run(&trigger.schedule_kind, &trigger.schedule_value) {
            let _ = db::mark_trigger_fired(&conn, &trigger.id, &now_str, &next_at);
        }
        task
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "trigger-manual", "taskId": task.id }),
    );
    let _ = app.emit("triggers-changed", json!({ "reason": "fired" }));
    Ok(task)
}

// ------------------------------------------------------------------ 澄清回复

#[tauri::command]
pub async fn answer_clarification(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    answer: String,
    dispatch_now: Option<bool>,
) -> Result<(), String> {
    let answer = answer.trim();
    if answer.is_empty() {
        return Err("回复内容不能为空".to_string());
    }
    let assigned_tool = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        db::answer_task_clarification(&conn, &id, answer)?;
        task.assigned_tool
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "clarification-answered", "taskId": id }),
    );
    if dispatch_now.unwrap_or(false) {
        if let Some(tool_key) = assigned_tool {
            runner::dispatch(
                state.db.clone(),
                state.config.clone(),
                state.running.clone(),
                id,
                Some(tool_key),
                Arc::new(AppSink { app: app.clone() }),
            )
            .await?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ Playbook 流水线

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookStepDto {
    pub title: String,
    pub role: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookDto {
    pub id: String,
    pub name: String,
    pub description: String,
    pub steps: Vec<PlaybookStepDto>,
    pub custom: bool,
}

#[tauri::command]
pub fn list_playbooks(state: State<'_, AppState>) -> Vec<PlaybookDto> {
    let mut list = vec![
        PlaybookDto {
            id: "code_fix_pipeline".to_string(),
            name: "代码修复与单测流水线".to_string(),
            description:
                "三步自动接力：复现定位根因 → 编写修复与单测（带自动验收与重试）→ 变更审查与说明"
                    .to_string(),
            steps: vec![
                PlaybookStepDto {
                    title: "步骤 1：复现问题并定位根因".to_string(),
                    role: "分析与方案设计".to_string(),
                },
                PlaybookStepDto {
                    title: "步骤 2：编写修复代码与单元测试".to_string(),
                    role: "编码实现 + 验收门禁".to_string(),
                },
                PlaybookStepDto {
                    title: "步骤 3：变更审查与总结说明".to_string(),
                    role: "Diff Review + 交付摘要".to_string(),
                },
            ],
            custom: false,
        },
        PlaybookDto {
            id: "deep_research_pipeline".to_string(),
            name: "深度调研与知识沉淀流水线".to_string(),
            description:
                "两步自动接力：检索本地知识与外部资料梳理大纲 → 撰写完整调研报告并写入知识库"
                    .to_string(),
            steps: vec![
                PlaybookStepDto {
                    title: "步骤 1：资料收集与核心大纲".to_string(),
                    role: "信息检索与结构化".to_string(),
                },
                PlaybookStepDto {
                    title: "步骤 2：撰写完整报告并沉淀知识库".to_string(),
                    role: "报告交付 + 知识反哺".to_string(),
                },
            ],
            custom: false,
        },
        PlaybookDto {
            id: "daily_digest_pipeline".to_string(),
            name: "项目进度与日报整理".to_string(),
            description: "扫描工作目录近期变更与会议纪要，输出当日进度、风险点与明日建议"
                .to_string(),
            steps: vec![PlaybookStepDto {
                title: "汇总当日变更与会议待办并输出日报".to_string(),
                role: "自动巡检 + 汇总交付".to_string(),
            }],
            custom: false,
        },
    ];
    if let Ok(conn) = state.db.lock() {
        if let Ok(customs) = db::list_custom_playbooks(&conn) {
            for pb in customs {
                list.push(PlaybookDto {
                    id: pb.id,
                    name: pb.name,
                    description: pb.description,
                    steps: pb
                        .steps
                        .into_iter()
                        .map(|s| PlaybookStepDto {
                            title: s.title,
                            role: s.role,
                        })
                        .collect(),
                    custom: true,
                });
            }
        }
    }
    list
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunPlaybookInput {
    pub playbook_id: String,
    pub topic: String,
    pub work_dir: Option<String>,
    pub assigned_tool: Option<String>,
    pub verify_cmd: Option<String>,
    pub auto_run: Option<bool>,
}

#[tauri::command]
pub fn run_playbook(
    app: AppHandle,
    state: State<'_, AppState>,
    input: RunPlaybookInput,
) -> Result<Vec<Task>, String> {
    let topic = input.topic.trim();
    if topic.is_empty() {
        return Err("请填写流水线主题或目标".to_string());
    }
    let auto_run = input.auto_run.unwrap_or(true);
    let work_dir = input
        .work_dir
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let assigned_tool = input
        .assigned_tool
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let verify_cmd = input
        .verify_cmd
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut created: Vec<Task> = Vec::new();
    match input.playbook_id.as_str() {
        "code_fix_pipeline" => {
            let mut t1 = Task::new(
                format!("[1/3 定位] {topic}"),
                format!("围绕目标「{topic}」定位根因与影响范围，给出清晰修复方案并写入 RESULT.md（本步只分析，不改核心业务代码）。"),
                assigned_tool.clone(),
                auto_run,
                Vec::new(),
            );
            t1.work_dir = work_dir.clone();
            t1.priority = 1;
            t1.auto_approve = true;
            t1.max_retries = 1;
            t1.tags = vec!["流水线".to_string(), "代码修复".to_string()];

            let mut t2 = Task::new(
                format!("[2/3 实现] {topic}"),
                format!("严格按照前置任务给出的根因与修复方案，完成「{topic}」的代码修改与单元测试，确保验收命令通过。"),
                assigned_tool.clone(),
                auto_run,
                Vec::new(),
            );
            t2.work_dir = work_dir.clone();
            t2.depends_on = vec![t1.id.clone()];
            t2.verify_cmd = verify_cmd;
            t2.priority = 1;
            t2.auto_approve = true;
            t2.max_retries = 2;
            t2.tags = vec!["流水线".to_string(), "代码修复".to_string()];

            let mut t3 = Task::new(
                format!("[3/3 审查] {topic}"),
                format!("检查前置任务针对「{topic}」的全部代码变更与测试结果，输出审查结论、潜在风险与变更摘要到 RESULT.md。"),
                assigned_tool,
                auto_run,
                Vec::new(),
            );
            t3.work_dir = work_dir;
            t3.depends_on = vec![t2.id.clone()];
            t3.priority = 1;
            t3.auto_approve = false;
            t3.tags = vec!["流水线".to_string(), "代码审查".to_string()];

            created.extend([t1, t2, t3]);
        }
        "deep_research_pipeline" => {
            let mut t1 = Task::new(
                format!("[1/2 调研大纲] {topic}"),
                format!("围绕「{topic}」检索本地知识库、会议纪要与相关资料，提炼关键事实与对比维度，输出结构化大纲到 RESULT.md。"),
                assigned_tool.clone(),
                auto_run,
                Vec::new(),
            );
            t1.work_dir = work_dir.clone();
            t1.auto_approve = true;
            t1.max_retries = 1;
            t1.tags = vec!["流水线".to_string(), "调研".to_string()];

            let mut t2 = Task::new(
                format!("[2/2 报告与沉淀] {topic}"),
                format!(
                    "基于前置调研大纲撰写完整的「{topic}」分析报告写入产物目录，并将核心结论通过 MCP write_workspace_doc 沉淀至知识库。"
                ),
                assigned_tool,
                auto_run,
                Vec::new(),
            );
            t2.work_dir = work_dir;
            t2.depends_on = vec![t1.id.clone()];
            t2.tags = vec!["流水线".to_string(), "调研".to_string()];

            created.extend([t1, t2]);
        }
        "daily_digest_pipeline" => {
            let today = Local::now().format("%Y-%m-%d").to_string();
            let mut t1 = Task::new(
                format!("[日报 {today}] {topic}"),
                format!("扫描工作目录近期 Git 提交与会议纪要，围绕「{topic}」生成今日进展、阻塞项与明日优先事项，写入 RESULT.md。"),
                assigned_tool,
                auto_run,
                Vec::new(),
            );
            t1.work_dir = work_dir;
            t1.auto_approve = true;
            t1.tags = vec!["日报".to_string()];
            created.push(t1);
        }
        other => {
            let custom_pb = {
                let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
                db::get_custom_playbook(&conn, other)?
            }
            .ok_or_else(|| format!("未知 Playbook 模板: {other}"))?;
            let total = custom_pb.steps.len().max(1);
            let mut prev_id: Option<String> = None;
            for (idx, step) in custom_pb.steps.iter().enumerate() {
                let step_title = if step.title.contains("{topic}") {
                    step.title.replace("{topic}", topic)
                } else {
                    format!("[{}/{} {}] {topic}", idx + 1, total, step.title)
                };
                let desc = if step.prompt_template.trim().is_empty() {
                    format!(
                        "围绕「{topic}」完成阶段「{}」（{}），将结论写入 RESULT.md。",
                        step.title, step.role
                    )
                } else {
                    step.prompt_template.replace("{topic}", topic)
                };
                let mut t = Task::new(
                    step_title,
                    desc,
                    assigned_tool.clone(),
                    auto_run,
                    Vec::new(),
                );
                t.work_dir = work_dir.clone();
                if let Some(pid) = prev_id.clone() {
                    t.depends_on = vec![pid];
                }
                if idx + 1 == total {
                    t.verify_cmd = verify_cmd.clone();
                }
                t.auto_approve = step.auto_approve;
                t.priority = 1;
                let mut tags = vec!["流水线".to_string()];
                tags.extend(custom_pb.tags.clone());
                t.tags = db::normalize_tags(&tags).unwrap_or_else(|_| vec!["流水线".to_string()]);
                prev_id = Some(t.id.clone());
                created.push(t);
            }
        }
    }

    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        for task in &created {
            db::insert_task(&conn, task)?;
        }
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "playbook-created", "count": created.len() }),
    );
    Ok(created)
}

// ------------------------------------------------------------------ 司南主动简报

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestTaskItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub summary: String,
    pub clarification_question: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestQuotaAlert {
    pub tool_key: String,
    pub tool_name: String,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyDigestDto {
    pub generated_at: String,
    pub completed_24h: Vec<DigestTaskItem>,
    pub waiting_action: Vec<DigestTaskItem>,
    pub failed_count: i64,
    pub running_count: i64,
    pub todo_count: i64,
    pub active_triggers: usize,
    pub next_trigger_at: Option<String>,
    pub quota_alerts: Vec<DigestQuotaAlert>,
}

fn read_result_excerpt(root: &std::path::Path, task: &Task) -> String {
    let dir = task
        .output_dir
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| runner::output_dir_for(root, &task.id));
    let Ok(raw) = fs::read_to_string(dir.join("RESULT.md")) else {
        return task.review_note.clone().unwrap_or_default();
    };
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("- 任务"))
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(140)
        .collect()
}

#[tauri::command]
pub fn get_daily_digest(state: State<'_, AppState>) -> Result<DailyDigestDto, String> {
    let bundle = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();
    let root = &bundle.workspace_root;
    let since_24h = (Local::now() - Duration::hours(24))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let counts = db::task_status_counts(&conn)?;
    let recent_done = db::search_tasks(&conn, None, Some("closed"), None, 20, 0)?.items;
    let completed_24h: Vec<DigestTaskItem> = recent_done
        .into_iter()
        .filter(|t| t.updated_at >= since_24h)
        .take(6)
        .map(|t| DigestTaskItem {
            summary: read_result_excerpt(root, &t),
            id: t.id,
            title: t.title,
            status: t.status,
            clarification_question: t.clarification_question,
            updated_at: t.updated_at,
        })
        .collect();

    let waiting_tasks = db::search_tasks(&conn, None, Some("waiting_review"), None, 10, 0)?.items;
    let waiting_action: Vec<DigestTaskItem> = waiting_tasks
        .into_iter()
        .map(|t| DigestTaskItem {
            summary: read_result_excerpt(root, &t),
            id: t.id,
            title: t.title,
            status: t.status,
            clarification_question: t.clarification_question,
            updated_at: t.updated_at,
        })
        .collect();

    let triggers = db::list_triggers(&conn).unwrap_or_default();
    let active_triggers = triggers.iter().filter(|t| t.enabled).count();
    let next_trigger_at = triggers
        .iter()
        .filter(|t| t.enabled)
        .filter_map(|t| t.next_run_at.as_ref())
        .min()
        .cloned();

    let mut quota_alerts = Vec::new();
    for key in config::ordered_tool_keys(&bundle.tools.tools) {
        if let Some(tool) = bundle.tools.tools.get(&key) {
            if let Ok(check) = db::evaluate_quota(&conn, &key, tool) {
                if check.level != "ok" {
                    quota_alerts.push(DigestQuotaAlert {
                        tool_key: key,
                        tool_name: tool.name.clone(),
                        level: check.level,
                        message: check.message,
                    });
                }
            }
        }
    }

    Ok(DailyDigestDto {
        generated_at: db::now_string(),
        completed_24h,
        waiting_action,
        failed_count: counts.failed,
        running_count: counts.running,
        todo_count: counts.todo,
        active_triggers,
        next_trigger_at,
        quota_alerts,
    })
}

// ------------------------------------------------------------------ 项目记忆卡

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMemoryDto {
    pub work_dir: String,
    pub content: String,
    pub path: String,
}

#[tauri::command]
pub fn get_project_memory(
    state: State<'_, AppState>,
    work_dir: String,
) -> Result<ProjectMemoryDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let trimmed = work_dir.trim().to_string();
    let path = crate::memory::memory_file_path(&root, &trimmed);
    let content = crate::memory::read_managed_memory(&root, &trimmed);
    Ok(ProjectMemoryDto {
        work_dir: trimmed,
        content,
        path: path.to_string_lossy().to_string(),
    })
}

#[tauri::command]
pub fn save_project_memory(
    state: State<'_, AppState>,
    work_dir: String,
    content: String,
) -> Result<ProjectMemoryDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let trimmed = work_dir.trim().to_string();
    let path = crate::memory::save_project_memory(&root, &trimmed, &content)?;
    Ok(ProjectMemoryDto {
        work_dir: trimmed,
        content,
        path: path.to_string_lossy().to_string(),
    })
}
