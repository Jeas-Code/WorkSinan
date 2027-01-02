//! 反向 SOP / Playbook 提炼引擎：
//! 支持从已完成任务、多步流水线批次或群聊记录采集证据，调用云端大模型（或离线启发式兜底）
//! 提炼结构化 SOP 草案（输入变量、步骤、验收清单、反例库），并通过受控提案进入参谋收件箱。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{Duration, Local};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cloud_llm;
use crate::db::{
    self, CustomPlaybookStep, InsightEvidence, PlaybookInputVar, ProactiveInsight, Task,
};
use crate::runner;

/// 24 小时内允许通过 MCP 提交的 SOP 提案上限（防止数字员工刷屏）
pub const MAX_DAILY_SOP_PROPOSALS: i64 = 5;
/// 单个 SOP 允许的最大步骤数
pub const MAX_SOP_STEPS: usize = 8;
/// 单个 SOP 允许的最大输入变量数
pub const MAX_SOP_INPUT_VARS: usize = 12;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DistillSource {
    Task {
        #[serde(alias = "taskId")]
        task_id: String,
    },
    PipelineBatch {
        #[serde(default, alias = "taskIds")]
        task_ids: Vec<String>,
        #[serde(default, alias = "rootTaskId", alias = "batchId", alias = "batch_id")]
        root_task_id: Option<String>,
    },
    ChatGroup {
        #[serde(alias = "groupId")]
        group_id: String,
        #[serde(default, alias = "limitMessages")]
        limit_messages: Option<usize>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SopDistillRequest {
    pub source: DistillSource,
    #[serde(default, alias = "hint_name")]
    pub hint_name: Option<String>,
    #[serde(default = "default_true", alias = "include_anti_patterns")]
    pub include_anti_patterns: bool,
    #[serde(default = "default_true", alias = "include_verify_cmd")]
    pub include_verify_cmd: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SopDistillDraft {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, alias = "input_vars")]
    pub input_vars: Vec<PlaybookInputVar>,
    pub steps: Vec<CustomPlaybookStep>,
    #[serde(default)]
    pub checklist: Vec<String>,
    #[serde(default, alias = "anti_patterns")]
    pub anti_patterns: Vec<String>,
    #[serde(alias = "source_kind")]
    pub source_kind: String,
    #[serde(default, alias = "source_refs")]
    pub source_refs: Vec<String>,
    #[serde(default, alias = "evidence_summary")]
    pub evidence_summary: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default, alias = "tokens_used")]
    pub tokens_used: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposeSopRequest {
    pub draft: SopDistillDraft,
    pub rationale: String,
    #[serde(default)]
    pub severity: Option<String>,
    #[serde(default, alias = "proposer_employee_id")]
    pub proposer_employee_id: Option<String>,
    #[serde(default, alias = "proposer_handle")]
    pub proposer_handle: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposeSopResult {
    pub accepted: bool,
    pub deduplicated: bool,
    pub insight_id: Option<String>,
    pub fingerprint: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct CollectedEvidence {
    pub source_kind: String,
    pub source_refs: Vec<String>,
    pub primary_title: String,
    pub evidence_summary: String,
    pub prompt_context: String,
    pub tasks: Vec<Task>,
    pub tags: Vec<String>,
}

// ------------------------------------------------------------------ 脱敏护栏

/// 对常见密钥/令牌前缀执行确定性脱敏，防止外泄到云端提示词或提案收件箱
pub fn redact_sensitive_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    const TOKEN_PREFIXES: &[&str] = &[
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "AIza",
        "wsn_",
    ];
    while !rest.is_empty() {
        let mut earliest: Option<(usize, &str)> = None;
        for prefix in TOKEN_PREFIXES {
            if let Some(pos) = rest.find(prefix) {
                let is_boundary = pos == 0
                    || !rest[..pos]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                if is_boundary && earliest.is_none_or(|(best_pos, _)| pos < best_pos) {
                    earliest = Some((pos, prefix));
                }
            }
        }
        let Some((pos, prefix)) = earliest else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let token_len = after
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(c, '"' | '\'' | ',' | ';' | ')' | ']' | '}' | '<' | '>')
            })
            .unwrap_or(after.len());
        let token = &after[..token_len];
        if token.len() >= prefix.len() + 6 {
            out.push_str("[REDACTED]");
        } else {
            out.push_str(token);
        }
        rest = &after[token_len..];
    }

    // 脱敏 Authorization: Bearer <token>
    let mut final_lines = Vec::new();
    for line in out.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(idx) = lower.find("bearer ") {
            let prefix_part = &line[..idx + 7];
            let tail = &line[idx + 7..];
            let tok_end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';'))
                .unwrap_or(tail.len());
            if tok_end >= 8 {
                final_lines.push(format!("{prefix_part}[REDACTED]{}", &tail[tok_end..]));
                continue;
            }
        }
        final_lines.push(line.to_string());
    }
    if out.ends_with('\n') {
        format!("{}\n", final_lines.join("\n"))
    } else {
        final_lines.join("\n")
    }
}

pub fn redact_draft(draft: &mut SopDistillDraft) {
    draft.name = redact_sensitive_text(draft.name.trim());
    draft.description = redact_sensitive_text(draft.description.trim());
    draft.evidence_summary = redact_sensitive_text(draft.evidence_summary.trim());
    for var in &mut draft.input_vars {
        var.label = redact_sensitive_text(var.label.trim());
        var.default_value = var
            .default_value
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(redact_sensitive_text);
    }
    for step in &mut draft.steps {
        step.title = redact_sensitive_text(step.title.trim());
        step.role = redact_sensitive_text(step.role.trim());
        step.prompt_template = redact_sensitive_text(step.prompt_template.trim());
        step.verify_cmd = step
            .verify_cmd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(redact_sensitive_text);
        step.checklist = step
            .checklist
            .iter()
            .map(|s| redact_sensitive_text(s.trim()))
            .filter(|s| !s.is_empty())
            .collect();
        step.anti_patterns = step
            .anti_patterns
            .iter()
            .map(|s| redact_sensitive_text(s.trim()))
            .filter(|s| !s.is_empty())
            .collect();
    }
    draft.checklist = draft
        .checklist
        .iter()
        .map(|s| redact_sensitive_text(s.trim()))
        .filter(|s| !s.is_empty())
        .collect();
    draft.anti_patterns = draft
        .anti_patterns
        .iter()
        .map(|s| redact_sensitive_text(s.trim()))
        .filter(|s| !s.is_empty())
        .collect();
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut s: String = text.chars().take(max_chars).collect();
        s.push('…');
        s
    }
}

fn collect_task_block(root: &Path, task: &Task) -> String {
    let mut parts = vec![format!(
        "### 任务：{}\n- ID: {}\n- 状态: {}\n- 工具: {}\n- 验收命令: {}\n- 返工次数: {}",
        task.title,
        task.id,
        task.status,
        task.assigned_tool.as_deref().unwrap_or("未指定"),
        task.verify_cmd.as_deref().unwrap_or("无"),
        task.rework_count
    )];
    if !task.tags.is_empty() {
        parts.push(format!("- 标签: {}", task.tags.join(", ")));
    }
    if !task.description.trim().is_empty() {
        parts.push(format!(
            "- 任务说明:\n{}",
            clip_chars(task.description.trim(), 1200)
        ));
    }
    if let Some(note) = task
        .review_note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("- 审核/打回备注:\n{}", clip_chars(note, 800)));
    }
    let listing = runner::list_artifacts(root, task).unwrap_or_default();
    if !listing.items.is_empty() {
        let names: Vec<String> = listing
            .items
            .iter()
            .take(15)
            .map(|a| a.rel_path.clone())
            .collect();
        parts.push(format!("- 产物清单: {}", names.join(", ")));
    }
    if let Ok(result_md) = runner::read_artifact(root, task, "RESULT.md") {
        if !result_md.trim().is_empty() {
            parts.push(format!(
                "- RESULT.md 摘要:\n{}",
                clip_chars(result_md.trim(), 2000)
            ));
        }
    }
    if let Ok(review_md) = runner::read_artifact(root, task, "REVIEW.md") {
        if !review_md.trim().is_empty() {
            parts.push(format!(
                "- REVIEW.md 审查记录:\n{}",
                clip_chars(review_md.trim(), 1200)
            ));
        }
    }
    let log_text = runner::read_task_log(root, task);
    if !log_text.trim().is_empty() {
        let tail: Vec<&str> = log_text.lines().rev().take(20).collect();
        let joined = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        parts.push(format!("- 最近运行日志:\n{}", clip_chars(&joined, 800)));
    }
    parts.join("\n")
}

/// 若只给出单个种子任务，沿 depends_on 链路收集其上游依赖以还原完整流水线
fn expand_pipeline_chain(conn: &Connection, seed_ids: &[String]) -> Result<Vec<Task>, String> {
    let mut visited: HashSet<String> = HashSet::new();
    let mut ordered: Vec<Task> = Vec::new();
    let mut stack: Vec<String> = seed_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    while let Some(id) = stack.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        if let Some(task) = db::get_task(conn, &id)? {
            for dep in &task.depends_on {
                if !visited.contains(dep) {
                    stack.push(dep.clone());
                }
            }
            ordered.push(task);
        }
        if ordered.len() >= MAX_SOP_STEPS {
            break;
        }
    }
    // 拓扑排序（确保 depends_on 上游步骤始终排在下游之前），同层按创建时间与标题稳定排序
    let mut by_id: HashMap<String, Task> = ordered.into_iter().map(|t| (t.id.clone(), t)).collect();
    let mut indegree: HashMap<String, usize> = HashMap::new();
    let mut dependents: HashMap<String, Vec<String>> = HashMap::new();
    for (id, task) in &by_id {
        let mut deg = 0usize;
        for dep in &task.depends_on {
            if dep != id && by_id.contains_key(dep) {
                deg += 1;
                dependents.entry(dep.clone()).or_default().push(id.clone());
            }
        }
        indegree.insert(id.clone(), deg);
    }
    let mut ready: Vec<String> = indegree
        .iter()
        .filter(|(_, &deg)| deg == 0)
        .map(|(id, _)| id.clone())
        .collect();
    let mut sorted = Vec::with_capacity(by_id.len());
    while !ready.is_empty() {
        ready.sort_by(|a, b| {
            let ta = &by_id[a];
            let tb = &by_id[b];
            ta.created_at
                .cmp(&tb.created_at)
                .then_with(|| ta.title.cmp(&tb.title))
        });
        let next_id = ready.remove(0);
        if let Some(children) = dependents.get(&next_id) {
            for child in children {
                if let Some(d) = indegree.get_mut(child) {
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        ready.push(child.clone());
                    }
                }
            }
        }
        if let Some(task) = by_id.remove(&next_id) {
            sorted.push(task);
        }
    }
    if !by_id.is_empty() {
        let mut rest: Vec<Task> = by_id.into_values().collect();
        rest.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.title.cmp(&b.title))
        });
        sorted.extend(rest);
    }
    Ok(sorted)
}

/// 从 SQLite 与产物目录采集提炼所需的全部结构化证据（同步函数，不跨 await 持锁）
pub fn collect_source_evidence(
    conn: &Connection,
    workspace_root: &Path,
    source: &DistillSource,
) -> Result<CollectedEvidence, String> {
    match source {
        DistillSource::Task { task_id } => {
            let tid = task_id.trim();
            if tid.is_empty() {
                return Err("缺少 task_id 参数".to_string());
            }
            let task = db::get_task(conn, tid)?.ok_or_else(|| format!("未找到任务: {tid}"))?;
            let mut terms = vec![task.title.clone()];
            terms.extend(task.tags.clone());
            let memories = db::recall_relevant_memories(conn, task.work_dir.as_deref(), &terms, 3);
            let mut context = collect_task_block(workspace_root, &task);
            if !memories.is_empty() {
                let mem_lines: Vec<String> = memories
                    .iter()
                    .map(|m| format!("- [{}] {}", m.category, m.content))
                    .collect();
                context.push_str(&format!("\n\n### 相关历史经验\n{}", mem_lines.join("\n")));
            }
            let redacted = redact_sensitive_text(&context);
            let summary = format!("单任务「{}」（状态：{}）", task.title, task.status);
            let tags = task.tags.clone();
            let primary_title = task.title.clone();
            Ok(CollectedEvidence {
                source_kind: "task".to_string(),
                source_refs: vec![task.id.clone()],
                primary_title,
                evidence_summary: summary,
                prompt_context: redacted,
                tasks: vec![task],
                tags,
            })
        }
        DistillSource::PipelineBatch {
            task_ids,
            root_task_id,
        } => {
            let mut seeds: Vec<String> = task_ids
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if let Some(root_id) = root_task_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if !seeds.iter().any(|s| s == root_id) {
                    seeds.push(root_id.to_string());
                }
            }
            if seeds.is_empty() {
                return Err("pipeline_batch 至少需要提供 task_ids 或 root_task_id".to_string());
            }
            let tasks = expand_pipeline_chain(conn, &seeds)?;
            if tasks.is_empty() {
                return Err("未找到对应的流水线任务记录".to_string());
            }
            let mut blocks = Vec::with_capacity(tasks.len());
            let mut all_tags: Vec<String> = Vec::new();
            let mut refs = Vec::with_capacity(tasks.len());
            for (idx, task) in tasks.iter().enumerate() {
                refs.push(task.id.clone());
                all_tags.extend(task.tags.clone());
                blocks.push(format!(
                    "## 阶段 {}/{}\n{}",
                    idx + 1,
                    tasks.len(),
                    collect_task_block(workspace_root, task)
                ));
            }
            let norm_tags = db::normalize_tags(&all_tags).unwrap_or_default();
            let primary_title = tasks[0].title.clone();
            let summary = format!("流水线批次共 {} 个阶段任务", tasks.len());
            Ok(CollectedEvidence {
                source_kind: "pipeline_batch".to_string(),
                source_refs: refs,
                primary_title,
                evidence_summary: summary,
                prompt_context: redact_sensitive_text(&blocks.join("\n\n")),
                tasks,
                tags: norm_tags,
            })
        }
        DistillSource::ChatGroup {
            group_id,
            limit_messages,
        } => {
            let gid = group_id.trim();
            if gid.is_empty() {
                return Err("缺少 group_id 参数".to_string());
            }
            let group =
                db::get_chat_group(conn, gid)?.ok_or_else(|| format!("未找到群聊: {gid}"))?;
            let limit = limit_messages.unwrap_or(30).clamp(5, 60) as i64;
            let messages = db::list_chat_messages(conn, gid, limit)?;
            if messages.is_empty() {
                return Err(format!("群聊「{}」暂无消息可供提炼", group.name));
            }
            let emp_map: HashMap<String, String> = db::list_employees(conn, false)
                .unwrap_or_default()
                .into_iter()
                .map(|e| (e.id, format!("{} (@{})", e.name, e.handle)))
                .collect();
            let mut lines = vec![format!(
                "### 群聊：{}\n- 群说明: {}\n- 采样本数: {} 条消息",
                group.name,
                if group.description.trim().is_empty() {
                    "无"
                } else {
                    group.description.trim()
                },
                messages.len()
            )];
            for msg in &messages {
                let speaker = if msg.sender_type == "user" {
                    "用户".to_string()
                } else {
                    emp_map
                        .get(&msg.sender_id)
                        .cloned()
                        .unwrap_or_else(|| msg.sender_id.clone())
                };
                lines.push(format!(
                    "- [{}] {}: {}",
                    msg.created_at,
                    speaker,
                    clip_chars(msg.content.trim(), 600)
                ));
            }
            let summary = format!("群聊「{}」最近 {} 条协作记录", group.name, messages.len());
            Ok(CollectedEvidence {
                source_kind: "chat_group".to_string(),
                source_refs: vec![group.id],
                primary_title: group.name,
                evidence_summary: summary,
                prompt_context: redact_sensitive_text(&lines.join("\n")),
                tasks: Vec::new(),
                tags: vec!["群聊沉淀".to_string()],
            })
        }
    }
}

// ------------------------------------------------------------------ 提示词构建与解析

const DISTILL_SYSTEM_PROMPT: &str = r#"你是 WorkSinan（司南）的流程沉淀架构师。
你的任务是将真实完成的工作任务、多步流水线或群聊协作记录，反向提炼为一份可重复执行的结构化 SOP（CustomPlaybook）JSON。

严格输出单个 JSON 对象（禁止输出多余解释），字段结构如下：
{
  "name": "简短清晰的 SOP 名称（<= 30 字）",
  "description": "适用场景与预期产出说明（1~2 句话）",
  "tags": ["标签1", "标签2"],
  "inputVars": [
    { "key": "topic", "label": "任务主题", "defaultValue": null, "required": true }
  ],
  "steps": [
    {
      "title": "步骤标题",
      "role": "本步角色定位",
      "promptTemplate": "可执行提示词模板，用 {var_key} 引用 inputVars 中的变量",
      "autoApprove": true,
      "verifyCmd": "可选的自动化验收命令，无则为 null",
      "assignedTool": "可选工具 key，无则为 null",
      "employeeId": "可选数字员工 ID，无则为 null",
      "checklist": ["本步验收项1"],
      "antiPatterns": ["本步避坑反例1"]
    }
  ],
  "checklist": ["全局总验收标准1", "全局总验收标准2"],
  "antiPatterns": ["从真实返工/踩坑中提炼的全局反例1"]
}

要求：
1. 将具体项目名、文件名、日期等一次性细节抽象为 `{var_key}` 变量（key 仅用小写字母/数字/下划线，至少保留 `{topic}`）；
2. steps 数量控制在 1~6 步，每步 promptTemplate 清晰可执行；
3. 若证据中出现审查打回、失败重试或踩坑记录，务必提炼进 antiPatterns；
4. 严禁包含任何真实密钥、Token 或个人隐私。"#;

pub fn parse_llm_draft_json(
    val: &Value,
    req: &SopDistillRequest,
    evidence: &CollectedEvidence,
    tokens_used: i64,
) -> Result<SopDistillDraft, String> {
    let name = val
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            req.hint_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| format!("{} SOP", clip_chars(&evidence.primary_title, 20)));

    let description = val
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();

    let tags: Vec<String> = val
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| evidence.tags.clone());

    let mut input_vars: Vec<PlaybookInputVar> = val
        .get("inputVars")
        .or_else(|| val.get("input_vars"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    input_vars.retain(|v| !v.key.trim().is_empty() && !v.label.trim().is_empty());
    input_vars.truncate(MAX_SOP_INPUT_VARS);
    if input_vars.is_empty() {
        input_vars.push(PlaybookInputVar {
            key: "topic".to_string(),
            label: "任务主题".to_string(),
            default_value: None,
            required: true,
        });
    }

    let mut steps: Vec<CustomPlaybookStep> = val
        .get("steps")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    steps.retain(|s| !s.title.trim().is_empty());
    steps.truncate(MAX_SOP_STEPS);
    if !req.include_verify_cmd {
        for s in &mut steps {
            s.verify_cmd = None;
        }
    }
    if !req.include_anti_patterns {
        for s in &mut steps {
            s.anti_patterns.clear();
        }
    }
    if steps.is_empty() {
        return Err("模型返回的 SOP 草案缺少有效步骤".to_string());
    }

    let checklist: Vec<String> = val
        .get("checklist")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();

    let anti_patterns: Vec<String> = if req.include_anti_patterns {
        val.get("antiPatterns")
            .or_else(|| val.get("anti_patterns"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let mut draft = SopDistillDraft {
        name,
        description,
        tags,
        input_vars,
        steps,
        checklist,
        anti_patterns,
        source_kind: evidence.source_kind.clone(),
        source_refs: evidence.source_refs.clone(),
        evidence_summary: evidence.evidence_summary.clone(),
        mode: "cloud_llm".to_string(),
        tokens_used,
    };
    redact_draft(&mut draft);
    Ok(draft)
}

/// 当未配置云端大模型时的确定性启发式提炼兜底：保证离线场景与单测同样可产出可用 SOP 草案
pub fn build_heuristic_draft(
    req: &SopDistillRequest,
    evidence: &CollectedEvidence,
) -> SopDistillDraft {
    let name = req
        .hint_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("{} 标准流程", clip_chars(&evidence.primary_title, 22)));

    let mut anti_patterns = Vec::new();
    let mut checklist = vec!["交付物完整并写入 RESULT.md".to_string()];

    let steps = if !evidence.tasks.is_empty() {
        evidence
            .tasks
            .iter()
            .take(MAX_SOP_STEPS)
            .enumerate()
            .map(|(idx, t)| {
                let mut step_anti = Vec::new();
                if req.include_anti_patterns {
                    if let Some(note) = t
                        .review_note
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let item = format!("避免历史审查问题：{}", clip_chars(note, 120));
                        step_anti.push(item.clone());
                        anti_patterns.push(item);
                    }
                }
                let verify = if req.include_verify_cmd {
                    t.verify_cmd.clone()
                } else {
                    None
                };
                if let Some(ref cmd) = verify {
                    checklist.push(format!("通过验收命令：`{cmd}`"));
                }
                let prompt_template = if t.description.trim().is_empty() {
                    format!(
                        "围绕「{{topic}}」执行「{}」，并将结果写入 RESULT.md。",
                        t.title
                    )
                } else {
                    format!(
                        "围绕「{{topic}}」参考以下要求完成本步：\n{}",
                        clip_chars(t.description.trim(), 500)
                    )
                };
                CustomPlaybookStep {
                    title: format!("步骤 {}：{}", idx + 1, clip_chars(&t.title, 36)),
                    role: if idx + 1 == evidence.tasks.len() {
                        "交付与验收".to_string()
                    } else {
                        "阶段执行".to_string()
                    },
                    prompt_template,
                    auto_approve: t.auto_approve,
                    verify_cmd: verify,
                    assigned_tool: t.assigned_tool.clone(),
                    employee_id: t.employee_id.clone(),
                    checklist: vec!["完成本阶段产出并记录关键决策".to_string()],
                    anti_patterns: step_anti,
                }
            })
            .collect()
    } else {
        vec![
            CustomPlaybookStep {
                title: "步骤 1：梳理背景与目标边界".to_string(),
                role: "信息整合".to_string(),
                prompt_template:
                    "围绕「{topic}」检索相关资料与群聊约定，明确范围与输入约束，写入 RESULT.md。"
                        .to_string(),
                auto_approve: true,
                verify_cmd: None,
                assigned_tool: None,
                employee_id: None,
                checklist: vec!["输出目标边界与关键假设".to_string()],
                anti_patterns: Vec::new(),
            },
            CustomPlaybookStep {
                title: "步骤 2：执行交付与复核沉淀".to_string(),
                role: "交付复核".to_string(),
                prompt_template:
                    "按前置方案完成「{topic}」核心产出，逐项核对验收清单并将结论沉淀至知识库。"
                        .to_string(),
                auto_approve: false,
                verify_cmd: None,
                assigned_tool: None,
                employee_id: None,
                checklist: vec!["完成交付物并通过逐项验收".to_string()],
                anti_patterns: Vec::new(),
            },
        ]
    };

    let mut draft = SopDistillDraft {
        name,
        description: format!("由{}反向提炼的可复用 SOP 草案", evidence.evidence_summary),
        tags: if evidence.tags.is_empty() {
            vec!["SOP".to_string()]
        } else {
            evidence.tags.clone()
        },
        input_vars: vec![PlaybookInputVar {
            key: "topic".to_string(),
            label: "任务主题".to_string(),
            default_value: None,
            required: true,
        }],
        steps,
        checklist,
        anti_patterns,
        source_kind: evidence.source_kind.clone(),
        source_refs: evidence.source_refs.clone(),
        evidence_summary: evidence.evidence_summary.clone(),
        mode: "heuristic_fallback".to_string(),
        tokens_used: 0,
    };
    redact_draft(&mut draft);
    draft
}

/// 基于已采集的证据调用云端大模型（未配置时走启发式兜底）生成 SOP 草案
pub async fn distill_from_evidence(
    workspace_root: &Path,
    req: &SopDistillRequest,
    evidence: &CollectedEvidence,
) -> Result<SopDistillDraft, String> {
    let cfg = cloud_llm::load_config(workspace_root);
    if !cfg.is_chat_ready() {
        return Ok(build_heuristic_draft(req, evidence));
    }

    let hint_line = req
        .hint_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|h| format!("\n用户建议名称：{h}"))
        .unwrap_or_default();
    let user_prompt = format!(
        "请将以下历史执行证据反向提炼为结构化 SOP JSON。{}\n- 包含反例库：{}\n- 保留验收命令：{}\n\n=== 证据上下文 ===\n{}",
        hint_line, req.include_anti_patterns, req.include_verify_cmd, evidence.prompt_context
    );

    let chat = cloud_llm::chat_json_with_tier(
        &cfg,
        cloud_llm::ModelTier::Fast,
        DISTILL_SYSTEM_PROMPT,
        &user_prompt,
    )
    .await?;
    parse_llm_draft_json(&chat.value, req, evidence, chat.total_tokens)
}

// ------------------------------------------------------------------ 受控提案（5 道安全护栏）

fn validate_var_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 40 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn validate_draft(draft: &SopDistillDraft) -> Result<(), String> {
    if draft.name.trim().is_empty() {
        return Err("SOP 名称不能为空".to_string());
    }
    if draft.name.chars().count() > 80 {
        return Err("SOP 名称不能超过 80 个字符".to_string());
    }
    if draft.steps.is_empty() || draft.steps.len() > MAX_SOP_STEPS {
        return Err(format!("SOP 步骤数必须在 1~{MAX_SOP_STEPS} 之间"));
    }
    if draft.steps.iter().any(|s| s.title.trim().is_empty()) {
        return Err("每个 SOP 步骤都必须包含非空标题".to_string());
    }
    if draft.input_vars.len() > MAX_SOP_INPUT_VARS {
        return Err(format!("输入变量数量不能超过 {MAX_SOP_INPUT_VARS} 个"));
    }
    for var in &draft.input_vars {
        if !validate_var_key(var.key.trim()) {
            return Err(format!(
                "输入变量 key「{}」非法（仅允许字母、数字与下划线）",
                var.key
            ));
        }
    }
    if draft.source_refs.is_empty() {
        return Err("提案必须提供可溯源的 source_refs（任务 ID、批次 ID 或群聊 ID）".to_string());
    }
    Ok(())
}

fn authorize_proposer(
    conn: &Connection,
    employee_id: Option<&str>,
    handle: Option<&str>,
) -> Result<Option<db::DigitalEmployee>, String> {
    let emp = if let Some(id) = employee_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(db::get_employee(conn, id)?.ok_or_else(|| format!("未找到提案数字员工 ID: {id}"))?)
    } else if let Some(h) = handle.map(str::trim).filter(|s| !s.is_empty()) {
        Some(
            db::get_employee_by_handle(conn, h)?
                .ok_or_else(|| format!("未找到提案数字员工 @{h}"))?,
        )
    } else {
        None
    };

    if let Some(ref e) = emp {
        if !e.enabled {
            return Err(format!("权限拒绝：数字员工「{}」已停用", e.name));
        }
        if e.permission_level == "readonly" {
            return Err(format!(
                "权限拒绝：数字员工「{}」为只读权限（readonly），禁止提交 SOP 提案",
                e.name
            ));
        }
        if !crate::mcp::client::matches_tool_whitelist("propose_playbook_sop", &e.allowed_mcp_tools)
        {
            return Err(format!(
                "权限拒绝：数字员工「{}」的 MCP 白名单未授权 propose_playbook_sop",
                e.name
            ));
        }
    }
    Ok(emp)
}

fn count_recent_sop_proposals(conn: &Connection) -> Result<i64, String> {
    let since_24h = (Local::now() - Duration::hours(24))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    conn.query_row(
        "SELECT COUNT(1) FROM proactive_insights
         WHERE kind = 'playbook_sop_proposal' AND created_at >= ?1",
        params![since_24h],
        |row| row.get(0),
    )
    .map_err(|e| format!("检查 SOP 提案频控失败: {e}"))
}

fn compute_proposal_fingerprint(draft: &SopDistillDraft) -> String {
    let mut refs: Vec<String> = draft
        .source_refs
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    refs.sort();
    refs.dedup();
    let kind = if draft.source_kind.trim().is_empty() {
        "mcp_proposal"
    } else {
        draft.source_kind.trim()
    };
    format!("sop_proposal:{kind}:{}", refs.join(","))
}

/// 受控提交 SOP 提案至参谋收件箱（绝不直接写入 custom_playbooks，必须经人工采纳）
pub fn propose_playbook_sop(
    conn: &Connection,
    mut req: ProposeSopRequest,
) -> Result<ProposeSopResult, String> {
    let proposer = authorize_proposer(
        conn,
        req.proposer_employee_id.as_deref(),
        req.proposer_handle.as_deref(),
    )?;

    req.rationale = redact_sensitive_text(req.rationale.trim());
    if req.rationale.is_empty() {
        return Err("请填写提案理由（rationale）".to_string());
    }
    redact_draft(&mut req.draft);
    validate_draft(&req.draft)?;

    let recent_count = count_recent_sop_proposals(conn)?;
    if recent_count >= MAX_DAILY_SOP_PROPOSALS {
        return Err(format!(
            "24 小时内 SOP 提案已达上限（{MAX_DAILY_SOP_PROPOSALS} 条），请先在参谋收件箱处理既有提案"
        ));
    }

    let fingerprint = compute_proposal_fingerprint(&req.draft);
    let severity = match req.severity.as_deref().map(str::trim) {
        Some("warn") => "warn",
        Some("high") => "high",
        _ => "info",
    };

    let mut evidence: Vec<InsightEvidence> = req
        .draft
        .source_refs
        .iter()
        .take(6)
        .map(|ref_id| InsightEvidence {
            kind: req.draft.source_kind.clone(),
            label: format!("来源 {}", clip_chars(ref_id, 24)),
            target_id: ref_id.clone(),
        })
        .collect();
    if let Some(ref emp) = proposer {
        evidence.push(InsightEvidence {
            kind: "employee".to_string(),
            label: format!("提案员工：{} (@{})", emp.name, emp.handle),
            target_id: emp.id.clone(),
        });
    }

    let action_payload = json!({
        "name": req.draft.name,
        "description": req.draft.description,
        "tags": req.draft.tags,
        "steps": req.draft.steps,
        "inputVars": req.draft.input_vars,
        "checklist": req.draft.checklist,
        "antiPatterns": req.draft.anti_patterns,
        "sourceKind": "mcp_proposal",
        "sourceRefs": req.draft.source_refs,
    });

    let insight_id = uuid::Uuid::new_v4().to_string();
    let title = format!("沉淀可复用 SOP：{}", req.draft.name);
    let insight = ProactiveInsight {
        id: insight_id.clone(),
        kind: "playbook_sop_proposal".to_string(),
        severity: severity.to_string(),
        title,
        rationale: req.rationale,
        evidence,
        action_type: "create_playbook".to_string(),
        action_payload,
        fingerprint: fingerprint.clone(),
        status: "new".to_string(),
        user_feedback: None,
        created_at: db::now_string(),
        resolved_at: None,
    };

    let created = db::upsert_insight_with_cooldown(conn, &insight, 14)?;
    if !created {
        return Ok(ProposeSopResult {
            accepted: false,
            deduplicated: true,
            insight_id: None,
            fingerprint,
            message: "同一来源的 SOP 提案仍在 14 天去重冷却期内，已跳过重复提交".to_string(),
        });
    }

    Ok(ProposeSopResult {
        accepted: true,
        deduplicated: false,
        insight_id: Some(insight_id),
        fingerprint,
        message: "SOP 提案已提交至参谋收件箱，等待人工审核采纳后生效".to_string(),
    })
}

/// 按多变量映射替换模板中的 `{key}` 占位符（同时兼容 `{topic}`）
pub fn render_template_vars(
    template: &str,
    topic: &str,
    variables: Option<&HashMap<String, String>>,
) -> String {
    let mut out = template.replace("{topic}", topic);
    if let Some(vars) = variables {
        for (k, v) in vars {
            let key = k.trim();
            if !key.is_empty() {
                out = out.replace(&format!("{{{key}}}"), v.trim());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_draft(source_ref: &str) -> SopDistillDraft {
        SopDistillDraft {
            name: "财务对账标准流程".to_string(),
            description: "自动化核对对账单并输出差异报告".to_string(),
            tags: vec!["财务".to_string()],
            input_vars: vec![PlaybookInputVar {
                key: "topic".to_string(),
                label: "账期主题".to_string(),
                default_value: None,
                required: true,
            }],
            steps: vec![CustomPlaybookStep {
                title: "核对账单明细".to_string(),
                role: "对账分析".to_string(),
                prompt_template: "围绕「{topic}」核对账单".to_string(),
                auto_approve: false,
                verify_cmd: Some("cargo test".to_string()),
                assigned_tool: None,
                employee_id: None,
                checklist: vec!["差异率 <= 0.01%".to_string()],
                anti_patterns: vec!["禁止使用 float 累加金额".to_string()],
            }],
            checklist: vec!["生成 RESULT.md".to_string()],
            anti_patterns: vec!["禁止跳过尾差核验".to_string()],
            source_kind: "task".to_string(),
            source_refs: vec![source_ref.to_string()],
            evidence_summary: "单任务测试".to_string(),
            mode: "heuristic_fallback".to_string(),
            tokens_used: 0,
        }
    }

    #[test]
    fn redacts_common_secret_tokens_and_bearer_headers() {
        let raw = "api_key=sk-1234567890abcdef token=ghp_abcdefghij123456\nAuthorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload";
        let cleaned = redact_sensitive_text(raw);
        assert!(!cleaned.contains("sk-1234567890abcdef"));
        assert!(!cleaned.contains("ghp_abcdefghij123456"));
        assert!(!cleaned.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(cleaned.contains("[REDACTED]"));
    }

    #[test]
    fn collect_evidence_and_heuristic_distill_from_task_and_pipeline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        crate::config::ensure_layout(root).unwrap();
        let conn = db::init(&root.join("data").join("distill.db")).unwrap();

        let mut t1 = Task::new(
            "定位对账尾差".into(),
            "检查 Decimal 舍入逻辑，避免使用 sk-secret1234567890".into(),
            Some("claude_cli".into()),
            true,
            vec![],
        );
        t1.status = "done".into();
        t1.review_note = Some("首次漏掉了跨月税率边界".into());
        db::insert_task(&conn, &t1).unwrap();

        let mut t2 = Task::new(
            "修复并补充单测".into(),
            "按前置方案修复并跑通单测".into(),
            Some("codex_cli".into()),
            true,
            vec![],
        );
        t2.depends_on = vec![t1.id.clone()];
        t2.verify_cmd = Some("cargo test".into());
        t2.status = "done".into();
        db::insert_task(&conn, &t2).unwrap();

        // 1. 单任务证据采集 + 脱敏
        let ev1 = collect_source_evidence(
            &conn,
            root,
            &DistillSource::Task {
                task_id: t1.id.clone(),
            },
        )
        .unwrap();
        assert_eq!(ev1.source_kind, "task");
        assert!(!ev1.prompt_context.contains("sk-secret1234567890"));
        assert!(ev1.prompt_context.contains("[REDACTED]"));

        // 2. 流水线批次（通过 root_task_id 自动回溯 depends_on 链）
        let req = SopDistillRequest {
            source: DistillSource::PipelineBatch {
                task_ids: vec![],
                root_task_id: Some(t2.id.clone()),
            },
            hint_name: Some("对账尾差修复 SOP".to_string()),
            include_anti_patterns: true,
            include_verify_cmd: true,
        };
        let ev2 = collect_source_evidence(&conn, root, &req.source).unwrap();
        assert_eq!(ev2.tasks.len(), 2);
        let draft = build_heuristic_draft(&req, &ev2);
        assert_eq!(draft.name, "对账尾差修复 SOP");
        assert_eq!(draft.steps.len(), 2);
        assert_eq!(draft.steps[1].verify_cmd.as_deref(), Some("cargo test"));
        assert!(draft
            .anti_patterns
            .iter()
            .any(|a| a.contains("跨月税率边界")));
    }

    #[test]
    fn propose_playbook_sop_enforces_guardrails_cooldown_and_quota() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("propose.db")).unwrap();
        let emps = db::seed_default_employees(&conn, true).unwrap();
        let archivist = emps.iter().find(|e| e.handle == "资料官").unwrap();

        // 只读员工禁止提案
        let ro_emp = db::insert_employee(
            &conn,
            &db::EmployeeInput {
                name: "只读观察员".into(),
                handle: "observer".into(),
                role: Some("观察员".into()),
                profile: None,
                avatar_color: None,
                bio: None,
                persona_prompt: None,
                skills: None,
                runtime_mode: Some("cloud_llm".into()),
                tool_key: None,
                default_work_dir: None,
                default_verify_cmd: None,
                permission_level: Some("readonly".into()),
                allowed_mcp_tools: Some(vec!["*".into()]),
                enabled: Some(true),
            },
        )
        .unwrap();
        let err_ro = propose_playbook_sop(
            &conn,
            ProposeSopRequest {
                draft: sample_draft("task-ro"),
                rationale: "尝试越权提案".into(),
                severity: None,
                proposer_employee_id: Some(ro_emp.id),
                proposer_handle: None,
            },
        )
        .unwrap_err();
        assert!(err_ro.contains("readonly"));

        // 正常提交（@资料官） -> 进入 proactive_insights，绝不直接写入 custom_playbooks
        let res1 = propose_playbook_sop(
            &conn,
            ProposeSopRequest {
                draft: sample_draft("task-001"),
                rationale: "近期高频重复执行，建议沉淀".into(),
                severity: Some("info".into()),
                proposer_employee_id: Some(archivist.id.clone()),
                proposer_handle: None,
            },
        )
        .unwrap();
        assert!(res1.accepted);
        assert!(!res1.deduplicated);
        assert!(res1.insight_id.is_some());
        assert!(db::list_custom_playbooks(&conn).unwrap().is_empty());

        // 同指纹再次提交被 14 天冷却期去重
        let res_dup = propose_playbook_sop(
            &conn,
            ProposeSopRequest {
                draft: sample_draft("task-001"),
                rationale: "重复提交".into(),
                severity: None,
                proposer_employee_id: Some(archivist.id.clone()),
                proposer_handle: None,
            },
        )
        .unwrap();
        assert!(!res_dup.accepted);
        assert!(res_dup.deduplicated);

        // 验证 24h 频控上限（已提交 1 条，再提交 4 条后第 6 条应被拦截）
        for i in 2..=MAX_DAILY_SOP_PROPOSALS {
            let r = propose_playbook_sop(
                &conn,
                ProposeSopRequest {
                    draft: sample_draft(&format!("task-00{i}")),
                    rationale: "批量沉淀".into(),
                    severity: None,
                    proposer_employee_id: None,
                    proposer_handle: None,
                },
            )
            .unwrap();
            assert!(r.accepted);
        }
        let err_quota = propose_playbook_sop(
            &conn,
            ProposeSopRequest {
                draft: sample_draft("task-overflow"),
                rationale: "超额提案".into(),
                severity: None,
                proposer_employee_id: None,
                proposer_handle: None,
            },
        )
        .unwrap_err();
        assert!(err_quota.contains("上限"));
    }

    #[test]
    fn parse_llm_draft_json_normalizes_and_redacts() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("parse.db")).unwrap();
        let t = Task::new("发布脚本".into(), "发布到生产".into(), None, false, vec![]);
        db::insert_task(&conn, &t).unwrap();
        let ev = collect_source_evidence(
            &conn,
            dir.path(),
            &DistillSource::Task {
                task_id: t.id.clone(),
            },
        )
        .unwrap();
        let req = SopDistillRequest {
            source: DistillSource::Task { task_id: t.id },
            hint_name: None,
            include_anti_patterns: true,
            include_verify_cmd: true,
        };
        let raw_json = json!({
            "name": "版本发布 SOP",
            "description": "使用 sk-leak1234567890 发布",
            "tags": ["发布"],
            "inputVars": [{ "key": "version", "label": "版本号", "required": true }],
            "steps": [{
                "title": "打标签",
                "role": "发布",
                "promptTemplate": "发布 {version}",
                "verifyCmd": "cargo test",
                "checklist": ["标签已推送"],
                "antiPatterns": ["不要跳过 changelog"]
            }],
            "checklist": ["CI 全绿"],
            "antiPatterns": ["不要在未同步文档时发版"]
        });
        let draft = parse_llm_draft_json(&raw_json, &req, &ev, 320).unwrap();
        assert_eq!(draft.mode, "cloud_llm");
        assert_eq!(draft.tokens_used, 320);
        assert!(draft.description.contains("[REDACTED]"));
        assert!(!draft.description.contains("sk-leak1234567890"));
        assert_eq!(draft.steps[0].checklist, vec!["标签已推送"]);
    }
}
