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
    pub playbook_id: Option<String>,
    pub employee_id: Option<String>,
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
        playbook_id: input
            .playbook_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        employee_id: input
            .employee_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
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
        playbook_id: match input.playbook_id {
            Some(raw) => {
                let t = raw.trim().to_string();
                if t.is_empty() {
                    None
                } else {
                    Some(t)
                }
            }
            None => existing.playbook_id,
        },
        employee_id: match input.employee_id {
            Some(raw) => {
                let t = raw.trim().to_string();
                if t.is_empty() {
                    None
                } else {
                    Some(t)
                }
            }
            None => existing.employee_id,
        },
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
        let first_task = if let Some(pb_id) = trigger
            .playbook_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut tasks = build_playbook_tasks(
                &conn,
                pb_id,
                &title,
                trigger.work_dir.clone(),
                trigger.assigned_tool.clone(),
                trigger.verify_cmd.clone(),
                trigger.auto_run,
            )?;
            for t in &mut tasks {
                if !trigger.context_doc_ids.is_empty() {
                    t.context_doc_ids = trigger.context_doc_ids.clone();
                }
                db::insert_task(&conn, t)?;
            }
            tasks
                .into_iter()
                .next()
                .ok_or_else(|| "流水线未生成任何任务".to_string())?
        } else {
            let emp = trigger
                .employee_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|eid| db::get_employee(&conn, eid).ok().flatten());
            let resolved_tool = trigger
                .assigned_tool
                .clone()
                .or_else(|| emp.as_ref().and_then(|e| e.tool_key.clone()));
            let mut task = Task::new(
                title,
                desc,
                resolved_tool,
                trigger.auto_run,
                trigger.context_doc_ids.clone(),
            );
            task.employee_id = emp.as_ref().map(|e| e.id.clone());
            task.work_dir = trigger
                .work_dir
                .clone()
                .or_else(|| emp.as_ref().and_then(|e| e.default_work_dir.clone()));
            task.verify_cmd = trigger
                .verify_cmd
                .clone()
                .or_else(|| emp.as_ref().and_then(|e| e.default_verify_cmd.clone()));
            task.auto_approve = trigger.auto_approve;
            task.max_retries = trigger.max_retries;
            task.priority = trigger.priority;
            task.tags = trigger.tags.clone();
            db::insert_task(&conn, &task)?;
            task
        };
        if let Ok(next_at) = db::compute_next_run(&trigger.schedule_kind, &trigger.schedule_value) {
            let _ = db::mark_trigger_fired(&conn, &trigger.id, &now_str, &next_at);
        }
        first_task
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "trigger-manual", "taskId": task.id }),
    );
    let _ = app.emit("triggers-changed", json!({ "reason": "fired" }));
    if task.auto_run {
        crate::scheduler::wake_tasks();
    }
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
    revision: Option<i64>,
) -> Result<Option<String>, String> {
    let answer = answer.trim();
    if answer.is_empty() {
        return Err("回复内容不能为空".to_string());
    }
    let assigned_tool = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        if revision.is_some_and(|r| r != task.revision) {
            return Err("问题已变化，请刷新".into());
        }
        db::answer_task_clarification(&conn, &id, answer)?;
        task.assigned_tool
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "clarification-answered", "taskId": id }),
    );
    if dispatch_now.unwrap_or(false) {
        if let Some(tool_key) = assigned_tool {
            return Ok(runner::dispatch(
                state.db.clone(),
                state.config.clone(),
                state.running.clone(),
                id,
                Some(tool_key),
                Arc::new(AppSink { app: app.clone() }),
            )
            .await
            .err());
        }
        return Ok(Some("尚未选择执行工具".into()));
    }
    crate::scheduler::wake_tasks();
    Ok(None)
}

// ------------------------------------------------------------------ Playbook 流水线

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookStepDto {
    pub title: String,
    pub role: String,
    #[serde(default)]
    pub prompt_template: String,
    #[serde(default)]
    pub auto_approve: bool,
    #[serde(default)]
    pub verify_cmd: Option<String>,
    #[serde(default)]
    pub assigned_tool: Option<String>,
    #[serde(default)]
    pub employee_id: Option<String>,
    #[serde(default)]
    pub checklist: Vec<String>,
    #[serde(default)]
    pub anti_patterns: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookDto {
    pub id: String,
    pub name: String,
    pub description: String,
    pub steps: Vec<PlaybookStepDto>,
    pub tags: Vec<String>,
    pub custom: bool,
    pub input_vars: Vec<db::PlaybookInputVar>,
    pub checklist: Vec<String>,
    pub anti_patterns: Vec<String>,
    pub source_kind: Option<String>,
    pub source_refs: Vec<String>,
    pub run_count: i64,
    pub pass_count: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCustomPlaybookInput {
    pub id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub steps: Vec<PlaybookStepDto>,
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub input_vars: Option<Vec<db::PlaybookInputVar>>,
    #[serde(default)]
    pub checklist: Option<Vec<String>>,
    #[serde(default)]
    pub anti_patterns: Option<Vec<String>>,
    #[serde(default)]
    pub source_kind: Option<String>,
    #[serde(default)]
    pub source_refs: Option<Vec<String>>,
}

fn clean_string_list(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn step_dto_from_custom(s: db::CustomPlaybookStep) -> PlaybookStepDto {
    PlaybookStepDto {
        title: s.title,
        role: s.role,
        prompt_template: s.prompt_template,
        auto_approve: s.auto_approve,
        verify_cmd: s.verify_cmd,
        assigned_tool: s.assigned_tool,
        employee_id: s.employee_id,
        checklist: s.checklist,
        anti_patterns: s.anti_patterns,
    }
}

fn playbook_dto_from_custom(pb: db::CustomPlaybook) -> PlaybookDto {
    PlaybookDto {
        id: pb.id,
        name: pb.name,
        description: pb.description,
        steps: pb.steps.into_iter().map(step_dto_from_custom).collect(),
        tags: pb.tags,
        custom: true,
        input_vars: pb.input_vars,
        checklist: pb.checklist,
        anti_patterns: pb.anti_patterns,
        source_kind: pb.source_kind,
        source_refs: pb.source_refs,
        run_count: pb.run_count,
        pass_count: pb.pass_count,
    }
}

fn builtin_step(
    title: &str,
    role: &str,
    prompt_template: &str,
    auto_approve: bool,
) -> PlaybookStepDto {
    PlaybookStepDto {
        title: title.to_string(),
        role: role.to_string(),
        prompt_template: prompt_template.to_string(),
        auto_approve,
        verify_cmd: None,
        assigned_tool: None,
        employee_id: None,
        checklist: Vec::new(),
        anti_patterns: Vec::new(),
    }
}

fn builtin_playbook(
    id: &str,
    name: &str,
    description: &str,
    steps: Vec<PlaybookStepDto>,
    tags: Vec<&str>,
) -> PlaybookDto {
    PlaybookDto {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        steps,
        tags: tags.into_iter().map(ToString::to_string).collect(),
        custom: false,
        input_vars: Vec::new(),
        checklist: Vec::new(),
        anti_patterns: Vec::new(),
        source_kind: None,
        source_refs: Vec::new(),
        run_count: 0,
        pass_count: 0,
    }
}

#[tauri::command]
pub fn list_playbooks(state: State<'_, AppState>) -> Vec<PlaybookDto> {
    let mut list = vec![
        builtin_playbook(
            "code_fix_pipeline",
            "代码修复与单测流水线",
            "三步自动接力：复现定位根因 → 编写修复与单测（带自动验收与重试）→ 变更审查与说明",
            vec![
                builtin_step(
                    "步骤 1：复现问题并定位根因",
                    "分析与方案设计",
                    "围绕目标「{topic}」定位根因与影响范围，给出清晰修复方案并写入 RESULT.md（本步只分析，不改核心业务代码）。",
                    true,
                ),
                builtin_step(
                    "步骤 2：编写修复代码与单元测试",
                    "编码实现 + 验收门禁",
                    "严格按照前置任务给出的根因与修复方案，完成「{topic}」的代码修改与单元测试，确保验收命令通过。",
                    true,
                ),
                builtin_step(
                    "步骤 3：变更审查与总结说明",
                    "Diff Review + 交付摘要",
                    "检查前置任务针对「{topic}」的全部代码变更与测试结果：若发现 Blocker/Major 缺陷或测试未通过，调用 MCP reject_and_requeue_task 自动打回前置实现任务返工；全部通过后调用 post_task_review_note(decision=\"approve\") 放行，并输出审查结论、潜在风险与变更摘要到 RESULT.md。",
                    false,
                ),
            ],
            vec!["代码修复"],
        ),
        builtin_playbook(
            "deep_research_pipeline",
            "深度调研与知识沉淀流水线",
            "两步自动接力：检索本地知识与外部资料梳理大纲 → 撰写完整调研报告并写入知识库",
            vec![
                builtin_step(
                    "步骤 1：资料收集与核心大纲",
                    "信息检索与结构化",
                    "围绕「{topic}」检索本地知识库、会议纪要与相关资料，提炼关键事实与对比维度，输出结构化大纲到 RESULT.md。",
                    true,
                ),
                builtin_step(
                    "步骤 2：撰写完整报告并沉淀知识库",
                    "报告交付 + 知识反哺",
                    "基于前置调研大纲撰写完整的「{topic}」分析报告写入产物目录，并将核心结论通过 MCP write_workspace_doc 沉淀至知识库。",
                    false,
                ),
            ],
            vec!["调研"],
        ),
        builtin_playbook(
            "daily_digest_pipeline",
            "项目进度与日报整理",
            "扫描工作目录近期变更与会议纪要，输出当日进度、风险点与明日建议",
            vec![builtin_step(
                "汇总当日变更与会议待办并输出日报",
                "自动巡检 + 汇总交付",
                "扫描工作目录近期 Git 提交与会议纪要，围绕「{topic}」生成今日进展、阻塞项与明日优先事项，写入 RESULT.md。",
                true,
            )],
            vec!["日报"],
        ),
        builtin_playbook(
            "video_production_pipeline",
            "视频生产与多模态抽帧质检流水线",
            "三步自动接力：分镜脚本与素材规划 → 调用媒体 MCP 生成配音/画面并 ffmpeg 合成 → 多模态模型抽帧质检与验收交付",
            vec![
                builtin_step(
                    "步骤 1：撰写分镜脚本与口播文案",
                    "编剧与分镜规划",
                    "围绕主题「{topic}」设计完整视频分镜脚本，包含口播文案、镜头画面提示词、单镜时长、字幕清单与预期验收标准，输出结构化脚本到 RESULT.md。",
                    true,
                ),
                builtin_step(
                    "步骤 2：生成配音/画面并 ffmpeg 合成成片",
                    "媒体生成 + 合成 + 门禁",
                    "严格按前置分镜脚本，调用外部媒体 MCP 工具（ext__media__synthesize_speech、ext__media__generate_image / ext__media__generate_video_clip、ext__media__compose_video）生成音频与视觉素材并合成为标准 MP4 成片，确保通过验收门禁，并将成片路径与参数摘要写入 RESULT.md。",
                    true,
                ),
                builtin_step(
                    "步骤 3：多模态模型抽帧质检与交付验收",
                    "抽帧质检 + 自动打回/放行",
                    "调用 ext__media__inspect_video_frames 对前置生成的「{topic}」成片视频执行技术参数校验、均匀抽帧与多模态模型视觉打分，生成 video-qa-report.md：若发现黑帧、花屏、字幕乱码或内容偏离脚本等未达标问题，调用 MCP reject_and_requeue_task 自动打回前置合成任务返工；全部达标后调用 post_task_review_note(decision=\"approve\") 放行并输出验收结论到 RESULT.md。",
                    false,
                ),
            ],
            vec!["视频生产", "多模态"],
        ),
    ];
    if let Ok(conn) = state.db.lock() {
        if let Ok(customs) = db::list_custom_playbooks(&conn) {
            for pb in customs {
                list.push(playbook_dto_from_custom(pb));
            }
        }
    }
    list
}

#[tauri::command]
pub fn save_custom_playbook(
    state: State<'_, AppState>,
    input: SaveCustomPlaybookInput,
) -> Result<PlaybookDto, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("请填写流水线名称".to_string());
    }
    let steps: Vec<db::CustomPlaybookStep> = input
        .steps
        .into_iter()
        .filter_map(|s| {
            let title = s.title.trim().to_string();
            if title.is_empty() {
                return None;
            }
            Some(db::CustomPlaybookStep {
                title,
                role: s.role.trim().to_string(),
                prompt_template: s.prompt_template.trim().to_string(),
                auto_approve: s.auto_approve,
                verify_cmd: s
                    .verify_cmd
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty()),
                assigned_tool: s
                    .assigned_tool
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty()),
                employee_id: s
                    .employee_id
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty()),
                checklist: clean_string_list(s.checklist),
                anti_patterns: clean_string_list(s.anti_patterns),
            })
        })
        .collect();
    if steps.is_empty() {
        return Err("请至少保留 1 个有效子任务步骤".to_string());
    }
    let description = input.description.unwrap_or_default().trim().to_string();
    let tags = db::normalize_tags(&input.tags.unwrap_or_default()).unwrap_or_default();
    let clean_vars = |vars: Vec<db::PlaybookInputVar>| -> Vec<db::PlaybookInputVar> {
        vars.into_iter()
            .filter_map(|v| {
                let key = v.key.trim().to_string();
                let label = v.label.trim().to_string();
                if key.is_empty() || label.is_empty() {
                    return None;
                }
                Some(db::PlaybookInputVar {
                    key,
                    label,
                    default_value: v
                        .default_value
                        .map(|d| d.trim().to_string())
                        .filter(|d| !d.is_empty()),
                    required: v.required,
                })
            })
            .collect()
    };
    let now = db::now_string();
    let existing_id = input
        .id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let pb = if let Some(id) = existing_id {
        let existing = db::get_custom_playbook(&conn, &id)?
            .ok_or_else(|| "自定义 Playbook 不存在".to_string())?;
        let updated = db::CustomPlaybook {
            id: existing.id,
            name,
            description,
            steps,
            tags,
            input_vars: input
                .input_vars
                .map(clean_vars)
                .unwrap_or(existing.input_vars),
            checklist: input
                .checklist
                .map(clean_string_list)
                .unwrap_or(existing.checklist),
            anti_patterns: input
                .anti_patterns
                .map(clean_string_list)
                .unwrap_or(existing.anti_patterns),
            source_kind: input
                .source_kind
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or(existing.source_kind),
            source_refs: input
                .source_refs
                .map(clean_string_list)
                .unwrap_or(existing.source_refs),
            run_count: existing.run_count,
            pass_count: existing.pass_count,
            created_at: existing.created_at,
            updated_at: now,
        };
        db::update_custom_playbook(&conn, &updated)?;
        updated
    } else {
        let created = db::CustomPlaybook {
            id: format!("custom_{}", &uuid::Uuid::new_v4().to_string()[..8]),
            name,
            description,
            steps,
            tags,
            input_vars: input.input_vars.map(clean_vars).unwrap_or_default(),
            checklist: input.checklist.map(clean_string_list).unwrap_or_default(),
            anti_patterns: input
                .anti_patterns
                .map(clean_string_list)
                .unwrap_or_default(),
            source_kind: input
                .source_kind
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| Some("manual".to_string())),
            source_refs: input.source_refs.map(clean_string_list).unwrap_or_default(),
            run_count: 0,
            pass_count: 0,
            created_at: now.clone(),
            updated_at: now,
        };
        db::insert_custom_playbook(&conn, &created)?;
        created
    };

    Ok(playbook_dto_from_custom(pb))
}

/// 从已完成任务、流水线批次或群聊记录反向提炼可复用 SOP 草案（只读，不落库）
#[tauri::command]
pub async fn distill_sop_draft(
    state: State<'_, AppState>,
    input: crate::sop_distill::SopDistillRequest,
) -> Result<crate::sop_distill::SopDistillDraft, String> {
    let workspace_root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let evidence = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::sop_distill::collect_source_evidence(&conn, &workspace_root, &input.source)?
    };
    crate::sop_distill::distill_from_evidence(&workspace_root, &input, &evidence).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunPlaybookInput {
    pub project_id: Option<String>,
    pub playbook_id: String,
    pub topic: String,
    pub work_dir: Option<String>,
    pub assigned_tool: Option<String>,
    pub verify_cmd: Option<String>,
    pub auto_run: Option<bool>,
    #[serde(default)]
    pub variables: Option<std::collections::HashMap<String, String>>,
}

/// 根据 Playbook ID 展开生成带 `depends_on` 依赖链的一组串联任务（供手动拉起与定时触发器共用）
pub(crate) fn build_playbook_tasks(
    conn: &rusqlite::Connection,
    playbook_id: &str,
    topic: &str,
    work_dir: Option<String>,
    assigned_tool: Option<String>,
    verify_cmd: Option<String>,
    auto_run: bool,
) -> Result<Vec<Task>, String> {
    build_playbook_tasks_with_vars(
        conn,
        playbook_id,
        topic,
        work_dir,
        assigned_tool,
        verify_cmd,
        auto_run,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_playbook_tasks_with_vars(
    conn: &rusqlite::Connection,
    playbook_id: &str,
    topic: &str,
    work_dir: Option<String>,
    assigned_tool: Option<String>,
    verify_cmd: Option<String>,
    auto_run: bool,
    variables: Option<&std::collections::HashMap<String, String>>,
) -> Result<Vec<Task>, String> {
    let topic = topic.trim();
    if topic.is_empty() {
        return Err("请填写流水线主题或目标".to_string());
    }
    let work_dir = work_dir
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let assigned_tool = assigned_tool
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let verify_cmd = verify_cmd
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut created: Vec<Task> = Vec::new();
    match playbook_id {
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
                format!("检查前置任务针对「{topic}」的全部代码变更与测试结果：若发现 Blocker/Major 缺陷或测试未通过，调用 MCP reject_and_requeue_task 自动打回前置实现任务返工；全部通过后调用 post_task_review_note(decision=\"approve\") 放行，并输出审查结论、潜在风险与变更摘要到 RESULT.md。"),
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
        "video_production_pipeline" => {
            let mut t1 = Task::new(
                format!("[1/3 分镜脚本] {topic}"),
                format!("围绕主题「{topic}」设计完整视频分镜脚本，包含口播文案、镜头画面提示词、单镜时长、字幕清单与预期验收标准，输出结构化脚本到 RESULT.md。"),
                assigned_tool.clone(),
                auto_run,
                Vec::new(),
            );
            t1.work_dir = work_dir.clone();
            t1.priority = 1;
            t1.auto_approve = true;
            t1.max_retries = 1;
            t1.tags = vec!["流水线".to_string(), "视频生产".to_string()];

            let mut t2 = Task::new(
                format!("[2/3 媒体合成] {topic}"),
                "严格按前置分镜脚本，调用外部媒体 MCP 工具（ext__media__synthesize_speech、ext__media__generate_image / ext__media__generate_video_clip、ext__media__compose_video）生成音频与视觉素材并合成为标准 MP4 成片，确保通过验收门禁，并将成片路径与参数摘要写入 RESULT.md。".to_string(),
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
            t2.tags = vec!["流水线".to_string(), "视频生产".to_string()];

            let mut t3 = Task::new(
                format!("[3/3 抽帧质检] {topic}"),
                format!("调用 ext__media__inspect_video_frames 对前置生成的「{topic}」成片视频执行技术参数校验、均匀抽帧与多模态模型视觉打分，生成 video-qa-report.md：若发现黑帧、花屏、字幕乱码或内容偏离脚本等未达标问题，调用 MCP reject_and_requeue_task 自动打回前置合成任务返工；全部达标后调用 post_task_review_note(decision=\"approve\") 放行并输出验收结论到 RESULT.md。"),
                assigned_tool,
                auto_run,
                Vec::new(),
            );
            t3.work_dir = work_dir;
            t3.depends_on = vec![t2.id.clone()];
            t3.priority = 1;
            t3.auto_approve = false;
            t3.tags = vec!["流水线".to_string(), "抽帧质检".to_string()];

            created.extend([t1, t2, t3]);
        }
        other => {
            let custom_pb = db::get_custom_playbook(conn, other)?
                .ok_or_else(|| format!("未知 Playbook 模板: {other}"))?;
            let mut vars_map: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            for v in &custom_pb.input_vars {
                if let Some(ref dv) = v.default_value {
                    if !dv.trim().is_empty() {
                        vars_map.insert(v.key.clone(), dv.trim().to_string());
                    }
                }
            }
            if let Some(provided) = variables {
                for (k, v) in provided {
                    if !k.trim().is_empty() && !v.trim().is_empty() {
                        vars_map.insert(k.trim().to_string(), v.trim().to_string());
                    }
                }
            }
            let total = custom_pb.steps.len().max(1);
            let any_step_verify = custom_pb.steps.iter().any(|s| {
                s.verify_cmd
                    .as_deref()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
            });
            let mut prev_id: Option<String> = None;
            for (idx, step) in custom_pb.steps.iter().enumerate() {
                let rendered_title =
                    crate::sop_distill::render_template_vars(&step.title, topic, Some(&vars_map));
                let step_title = if step.title.contains("{topic}") || rendered_title != step.title {
                    rendered_title
                } else {
                    format!("[{}/{} {}] {topic}", idx + 1, total, rendered_title)
                };
                let mut desc = if step.prompt_template.trim().is_empty() {
                    format!(
                        "围绕「{topic}」完成阶段「{}」（{}），将结论写入 RESULT.md。",
                        step.title, step.role
                    )
                } else {
                    crate::sop_distill::render_template_vars(
                        &step.prompt_template,
                        topic,
                        Some(&vars_map),
                    )
                };

                let mut step_checklist: Vec<String> = step.checklist.clone();
                if idx + 1 == total {
                    for item in &custom_pb.checklist {
                        if !step_checklist.contains(item) {
                            step_checklist.push(item.clone());
                        }
                    }
                }
                if !step_checklist.is_empty() {
                    desc.push_str("\n\n### 验收清单\n");
                    for item in &step_checklist {
                        desc.push_str(&format!("- [ ] {item}\n"));
                    }
                }

                let mut step_anti: Vec<String> = step.anti_patterns.clone();
                for item in &custom_pb.anti_patterns {
                    if !step_anti.contains(item) {
                        step_anti.push(item.clone());
                    }
                }
                if !step_anti.is_empty() {
                    desc.push_str("\n\n### 历史反例与避坑提醒\n");
                    for item in &step_anti {
                        desc.push_str(&format!("- {item}\n"));
                    }
                }

                let emp = step
                    .employee_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .and_then(|eid| db::get_employee(conn, eid).ok().flatten());
                let step_tool = step
                    .assigned_tool
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| emp.as_ref().and_then(|e| e.tool_key.clone()))
                    .or_else(|| assigned_tool.clone());
                let mut t = Task::new(step_title, desc, step_tool, auto_run, Vec::new());
                t.employee_id = emp.as_ref().map(|e| e.id.clone());
                t.work_dir = work_dir
                    .clone()
                    .or_else(|| emp.as_ref().and_then(|e| e.default_work_dir.clone()));
                if let Some(pid) = prev_id.clone() {
                    t.depends_on = vec![pid];
                }
                let step_verify = step
                    .verify_cmd
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| emp.as_ref().and_then(|e| e.default_verify_cmd.clone()));
                if let Some(cmd) = step_verify {
                    t.verify_cmd = Some(cmd);
                    t.max_retries = 2;
                } else if !any_step_verify && idx + 1 == total {
                    t.verify_cmd = verify_cmd.clone();
                    if t.verify_cmd.is_some() {
                        t.max_retries = 2;
                    }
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
    Ok(created)
}

#[tauri::command]
pub fn run_playbook(
    app: AppHandle,
    state: State<'_, AppState>,
    input: RunPlaybookInput,
) -> Result<Vec<Task>, String> {
    let created = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let mut tasks = build_playbook_tasks_with_vars(
            &conn,
            &input.playbook_id,
            &input.topic,
            input.work_dir,
            input.assigned_tool,
            input.verify_cmd,
            input.auto_run.unwrap_or(true),
            input.variables.as_ref(),
        )?;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        if let Some(id) = &input.project_id {
            crate::projects::active(&tx, id)?;
        }
        let is_custom = db::get_custom_playbook(&tx, &input.playbook_id)?.is_some();
        for task in &mut tasks {
            task.project_id.clone_from(&input.project_id);
            db::insert_task(&tx, task)?;
            if is_custom {
                tx.execute(
                    "UPDATE tasks SET source_playbook_id = ?1 WHERE id = ?2",
                    rusqlite::params![&input.playbook_id, &task.id],
                )
                .map_err(|e| format!("回写任务来源 Playbook 失败: {e}"))?;
            }
        }
        if is_custom {
            db::record_custom_playbook_run(&tx, &input.playbook_id)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        tasks
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "playbook-created", "count": created.len() }),
    );
    if created.iter().any(|t| t.auto_run) {
        crate::scheduler::wake_tasks();
    }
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
pub struct DigestGoalItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub planning_phase: String,
    pub daily_token_budget: i64,
    pub tokens_used_today: i64,
    pub group_id: String,
    pub group_name: String,
    pub owner_employee_id: String,
    pub owner_name: String,
    pub schedule_kind: String,
    pub schedule_value: String,
    pub turns_used_today: i64,
    pub daily_turn_budget: i64,
    pub total_token_budget: Option<i64>,
    pub total_tokens_used: i64,
    pub max_hops: i64,
    pub current_state: String,
    pub last_heartbeat_at: Option<String>,
    pub next_heartbeat_at: Option<String>,
    pub needs_human: bool,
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
    pub active_goals: usize,
    pub goals_needing_human: usize,
    pub next_goal_heartbeat_at: Option<String>,
    pub goal_highlights: Vec<DigestGoalItem>,
}

fn build_daily_digest_goals(
    conn: &rusqlite::Connection,
    since_24h: &str,
) -> (usize, usize, Option<String>, Vec<DigestGoalItem>) {
    let goals = db::list_goals(conn, None).unwrap_or_default();
    if goals.is_empty() {
        return (0, 0, None, Vec::new());
    }
    let group_names: std::collections::HashMap<String, String> = db::list_chat_groups(conn)
        .unwrap_or_default()
        .into_iter()
        .map(|g| (g.id, g.name))
        .collect();
    let emp_names: std::collections::HashMap<String, String> = db::list_employees(conn, false)
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.id, format!("{} (@{})", e.name, e.handle)))
        .collect();

    let active_goals = goals.iter().filter(|g| g.status == "active").count();
    let next_goal_heartbeat_at = goals
        .iter()
        .filter(|g| g.status == "active")
        .filter_map(|g| g.next_heartbeat_at.as_ref())
        .min()
        .cloned();

    // 缓存每个群组最近 24h 员工消息是否请求人类拍板，避免同群多目标重复查询
    let mut group_needs_human_cache: std::collections::HashMap<String, bool> =
        std::collections::HashMap::new();
    let mut items: Vec<(u8, String, DigestGoalItem)> = Vec::new();
    let mut goals_needing_human = 0usize;

    let mut active_by_group = std::collections::HashMap::new();
    for item in goals.iter().filter(|g| g.status == "active") {
        *active_by_group
            .entry(item.group_id.clone())
            .or_insert(0usize) += 1;
    }
    for g in goals {
        if g.status == "archived" {
            continue;
        }
        let group_flagged = !db::chat_topics::partitioned(conn)
            && *group_needs_human_cache
                .entry(g.group_id.clone())
                .or_insert_with(|| {
                    db::list_chat_messages(conn, &g.group_id, 15)
                        .unwrap_or_default()
                        .into_iter()
                        .any(|m| {
                            m.sender_type == "employee"
                                && m.created_at.as_str() >= since_24h
                                && crate::chat_orchestrator::needs_human_attention(&m.content)
                        })
                });
        let needs_human = g.status != "completed"
            && (g.planning_phase == "awaiting_approval"
                || conn.query_row("SELECT EXISTS(SELECT 1 FROM goal_decisions WHERE goal_id=?1 AND answer IS NULL AND version=(SELECT COALESCE(MAX(version),0) FROM goal_policies WHERE goal_id=?1))",[&g.id],|r|r.get::<_,bool>(0)).unwrap_or(false)
                || (group_flagged && active_by_group.get(&g.group_id)==Some(&1))
                || crate::chat_orchestrator::needs_human_attention(&g.current_state));
        if needs_human {
            goals_needing_human += 1;
        }
        let rank = match (needs_human, g.status.as_str()) {
            (true, "active") => 0,
            (true, _) => 1,
            (false, "active") => 2,
            (false, "paused") => 3,
            _ => 4,
        };
        let group_name = group_names
            .get(&g.group_id)
            .cloned()
            .unwrap_or_else(|| "未命名群组".to_string());
        let owner_name = emp_names
            .get(&g.owner_employee_id)
            .cloned()
            .unwrap_or_else(|| "未指定".to_string());
        let updated_at = g.updated_at.clone();
        items.push((
            rank,
            updated_at,
            DigestGoalItem {
                id: g.id,
                title: g.title,
                status: g.status,
                planning_phase: g.planning_phase,
                daily_token_budget: g.daily_token_budget,
                tokens_used_today: g.tokens_used_today,
                group_id: g.group_id,
                group_name,
                owner_employee_id: g.owner_employee_id,
                owner_name,
                schedule_kind: g.schedule_kind,
                schedule_value: g.schedule_value,
                turns_used_today: g.turns_used_today,
                daily_turn_budget: g.daily_turn_budget,
                total_token_budget: g.total_token_budget,
                total_tokens_used: g.total_tokens_used,
                max_hops: g.max_hops,
                current_state: g.current_state,
                last_heartbeat_at: g.last_heartbeat_at,
                next_heartbeat_at: g.next_heartbeat_at,
                needs_human,
            },
        ));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let goal_highlights = items.into_iter().take(6).map(|(_, _, item)| item).collect();
    (
        active_goals,
        goals_needing_human,
        next_goal_heartbeat_at,
        goal_highlights,
    )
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

    let (active_goals, goals_needing_human, next_goal_heartbeat_at, goal_highlights) =
        build_daily_digest_goals(&conn, &since_24h);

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
        active_goals,
        goals_needing_human,
        next_goal_heartbeat_at,
        goal_highlights,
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

#[cfg(test)]
mod tests {
    use super::build_daily_digest_goals;
    use crate::db::{self, ChatGroupInput, ChatMessage, GoalInput};

    #[test]
    fn daily_digest_goals_aggregates_active_counts_and_human_escalations() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("digest_goals.db")).unwrap();
        let emps = db::seed_default_employees(&conn, true).unwrap();
        let owner = &emps[0];
        let group = db::insert_chat_group(
            &conn,
            &ChatGroupInput {
                name: "核心研发群".to_string(),
                description: Some(String::new()),
                default_work_dir: None,
                member_ids: Some(vec![owner.id.clone()]),
                context_message_limit: Some(15),
                pinned: None,
            },
        )
        .unwrap();

        let g1 = db::insert_goal(
            &conn,
            &GoalInput {
                project_id: None,
                title: "冲刺 v0.4 版本".to_string(),
                description: "完成 Phase 3".to_string(),
                success_criteria: "测试全绿".to_string(),
                status: Some("active".to_string()),
                group_id: group.id.clone(),
                owner_employee_id: owner.id.clone(),
                work_dir: None,
                schedule_kind: Some("daily".to_string()),
                schedule_value: Some("09:30".to_string()),
                max_hops: Some(3),
                daily_turn_budget: Some(10),
                current_state: Some("常规推进中".to_string()),
                planning_phase: None,
                daily_token_budget: None,
                total_token_budget: None,
                stall_timeout_minutes: None,
            },
        )
        .unwrap();
        let g2 = db::insert_goal(
            &conn,
            &GoalInput {
                project_id: None,
                title: "上线前合规确认".to_string(),
                description: String::new(),
                success_criteria: String::new(),
                status: Some("paused".to_string()),
                group_id: group.id.clone(),
                owner_employee_id: owner.id.clone(),
                work_dir: None,
                schedule_kind: Some("daily".to_string()),
                schedule_value: Some("10:00".to_string()),
                max_hops: Some(2),
                daily_turn_budget: Some(5),
                current_state: Some("[[NEED_HUMAN]] 请确认发布窗口".to_string()),
                planning_phase: None,
                daily_token_budget: None,
                total_token_budget: None,
                stall_timeout_minutes: None,
            },
        )
        .unwrap();

        let now = db::now_string();
        db::insert_chat_message(
            &conn,
            &ChatMessage {
                topic_id: None,
                id: uuid::Uuid::new_v4().to_string(),
                group_id: group.id.clone(),
                sender_type: "employee".to_string(),
                sender_id: owner.id.clone(),
                content: "接口已修好，请 @用户 确认是否今晚发版".to_string(),
                mentions: Vec::new(),
                reply_to_id: None,
                linked_task_ids: Vec::new(),
                tool_calls_log: Vec::new(),
                attachments: Vec::new(),
                status: "done".to_string(),
                created_at: now.clone(),
                updated_at: now,
            },
        )
        .unwrap();

        let (active_cnt, need_human_cnt, next_hb, highlights) =
            build_daily_digest_goals(&conn, "2000-01-01 00:00:00");
        assert_eq!(active_cnt, 1);
        assert_eq!(need_human_cnt, 2);
        assert!(next_hb.is_some());
        assert_eq!(highlights.len(), 2);
        assert_eq!(highlights[0].id, g1.id);
        assert!(highlights[0].needs_human);
        assert_eq!(highlights[0].group_name, "核心研发群");
        assert_eq!(highlights[1].id, g2.id);
    }

    #[test]
    fn build_playbook_tasks_creates_chained_video_production_pipeline() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("video_playbook.db")).unwrap();
        let tasks = super::build_playbook_tasks(
            &conn,
            "video_production_pipeline",
            "司南 v0.4 产品宣传片",
            Some("/tmp/video-work".to_string()),
            Some("codex_cli".to_string()),
            Some("node verify-video.js --dir . --min-score 75".to_string()),
            true,
        )
        .unwrap();

        assert_eq!(tasks.len(), 3);
        assert!(tasks[0].depends_on.is_empty());
        assert_eq!(tasks[1].depends_on, vec![tasks[0].id.clone()]);
        assert_eq!(
            tasks[1].verify_cmd.as_deref(),
            Some("node verify-video.js --dir . --min-score 75")
        );
        assert_eq!(tasks[1].max_retries, 2);
        assert_eq!(tasks[2].depends_on, vec![tasks[1].id.clone()]);
        assert!(!tasks[2].auto_approve);
    }

    #[test]
    fn build_playbook_tasks_expands_variables_checklist_and_anti_patterns() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("custom_sop_playbook.db")).unwrap();
        let now = db::now_string();
        let pb = db::CustomPlaybook {
            id: "custom_sop_01".to_string(),
            name: "月度对账 SOP".to_string(),
            description: "按账期核对账单".to_string(),
            steps: vec![
                db::CustomPlaybookStep {
                    title: "拉取 {period} 原始账单".to_string(),
                    role: "数据采集".to_string(),
                    prompt_template: "针对「{topic}」拉取 {period} 账期（币种 {currency}）原始数据"
                        .to_string(),
                    auto_approve: true,
                    verify_cmd: None,
                    assigned_tool: None,
                    employee_id: None,
                    checklist: vec!["账单行数 > 0".to_string()],
                    anti_patterns: vec!["不要混入上月已结账数据".to_string()],
                },
                db::CustomPlaybookStep {
                    title: "输出差异报告".to_string(),
                    role: "验收交付".to_string(),
                    prompt_template: "汇总「{topic}」的 {period} 差异项".to_string(),
                    auto_approve: false,
                    verify_cmd: Some("cargo test".to_string()),
                    assigned_tool: None,
                    employee_id: None,
                    checklist: vec!["差异率 <= 0.01%".to_string()],
                    anti_patterns: Vec::new(),
                },
            ],
            tags: vec!["财务".to_string()],
            input_vars: vec![
                db::PlaybookInputVar {
                    key: "period".to_string(),
                    label: "账期".to_string(),
                    default_value: Some("2026-01".to_string()),
                    required: true,
                },
                db::PlaybookInputVar {
                    key: "currency".to_string(),
                    label: "币种".to_string(),
                    default_value: Some("CNY".to_string()),
                    required: false,
                },
            ],
            checklist: vec!["完整结论写入 RESULT.md".to_string()],
            anti_patterns: vec!["禁止使用 float 累加金额".to_string()],
            source_kind: Some("task".to_string()),
            source_refs: vec!["task-seed-1".to_string()],
            run_count: 0,
            pass_count: 0,
            created_at: now.clone(),
            updated_at: now,
        };
        db::insert_custom_playbook(&conn, &pb).unwrap();

        let mut vars = std::collections::HashMap::new();
        vars.insert("period".to_string(), "2026-12".to_string());

        let tasks = super::build_playbook_tasks_with_vars(
            &conn,
            "custom_sop_01",
            "华东区年末对账",
            None,
            None,
            None,
            true,
            Some(&vars),
        )
        .unwrap();

        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].title, "拉取 2026-12 原始账单");
        assert!(tasks[0].description.contains("2026-12 账期（币种 CNY）"));
        assert!(tasks[0].description.contains("### 验收清单"));
        assert!(tasks[0].description.contains("账单行数 > 0"));
        assert!(tasks[0].description.contains("### 历史反例与避坑提醒"));
        assert!(tasks[0].description.contains("不要混入上月已结账数据"));
        assert!(tasks[0].description.contains("禁止使用 float 累加金额"));

        assert_eq!(tasks[1].depends_on, vec![tasks[0].id.clone()]);
        assert!(tasks[1].description.contains("完整结论写入 RESULT.md"));
        assert!(tasks[1].description.contains("差异率 <= 0.01%"));
        assert_eq!(tasks[1].verify_cmd.as_deref(), Some("cargo test"));
    }
}
