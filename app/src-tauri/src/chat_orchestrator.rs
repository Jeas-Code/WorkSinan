use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::cloud_llm;
use crate::config::{self, ConfigBundle, ToolDef};
use crate::db::{self, ChatGroup, ChatMessage, ChatToolCallLog, DigitalEmployee};
use crate::mcp::{self, McpShared};
use crate::runner::{self, EventSink, RunningProc};
use crate::AppSink;

const RUNNING_KEY_PREFIX: &str = "chat:";
const MAX_RECALLED_DOCS: usize = 3;

pub fn chat_run_dir(workspace_root: &Path, group_id: &str, message_id: &str) -> PathBuf {
    workspace_root
        .join("outputs")
        .join("chat")
        .join(group_id)
        .join(message_id)
}

pub fn read_chat_message_log(workspace_root: &Path, group_id: &str, message_id: &str) -> String {
    let path = chat_run_dir(workspace_root, group_id, message_id).join("run.log");
    match fs::read(&path) {
        Ok(bytes) => {
            let start = bytes.len().saturating_sub(200_000);
            String::from_utf8_lossy(&bytes[start..]).to_string()
        }
        Err(_) => String::new(),
    }
}

/// 从消息文本中按出现顺序解析被 `@` 的数字员工（去重，忽略大小写）。
/// 支持 `@all` / `@全体` / `@全体成员` 展开为当前群组内全部已启用的数字员工。
pub fn parse_mentions(content: &str, members: &[DigitalEmployee]) -> Vec<DigitalEmployee> {
    let enabled_members: Vec<&DigitalEmployee> = members.iter().filter(|m| m.enabled).collect();
    if enabled_members.is_empty() {
        return Vec::new();
    }

    let mut matched: Vec<DigitalEmployee> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let chars: Vec<char> = content.chars().collect();
    let mut idx = 0usize;

    while idx < chars.len() {
        if chars[idx] != '@' {
            idx += 1;
            continue;
        }
        if idx > 0 && chars[idx - 1].is_ascii_alphanumeric() {
            idx += 1;
            continue;
        }
        let start = idx + 1;
        let mut end = start;
        while end < chars.len() {
            let c = chars[end];
            if c.is_whitespace()
                || matches!(
                    c,
                    '@' | ','
                        | '，'
                        | '。'
                        | '；'
                        | ';'
                        | '：'
                        | ':'
                        | '!'
                        | '！'
                        | '?'
                        | '？'
                        | '('
                        | ')'
                        | '（'
                        | '）'
                        | '['
                        | ']'
                        | '/'
                        | '\\'
                )
            {
                break;
            }
            end += 1;
        }
        if end > start {
            let token: String = chars[start..end].iter().collect();
            let token_lower = token.to_lowercase();
            if matches!(token_lower.as_str(), "all" | "全体" | "全体成员") {
                for emp in &enabled_members {
                    if seen_ids.insert(emp.id.clone()) {
                        matched.push((*emp).clone());
                    }
                }
            } else if let Some(emp) = enabled_members.iter().find(|e| {
                e.handle.to_lowercase() == token_lower || e.name.to_lowercase() == token_lower
            }) {
                if seen_ids.insert(emp.id.clone()) {
                    matched.push((*emp).clone());
                }
            } else {
                let mut prefix_hits: Vec<&&DigitalEmployee> = enabled_members
                    .iter()
                    .filter(|e| {
                        let h = e.handle.to_lowercase();
                        !h.is_empty() && token_lower.starts_with(&h)
                    })
                    .collect();
                prefix_hits.sort_by_key(|a| std::cmp::Reverse(a.handle.chars().count()));
                if let Some(emp) = prefix_hits.first() {
                    if seen_ids.insert(emp.id.clone()) {
                        matched.push((**emp).clone());
                    }
                }
            }
        }
        idx = end.max(idx + 1);
    }

    matched
}

/// 从文本中提取真实存在于数据库中的 WorkSinan 任务 UUID
pub(crate) fn extract_existing_task_ids(text: &str, conn: &Connection) -> Vec<String> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let bytes = text.as_bytes();
    if bytes.len() < 36 {
        return found;
    }
    for i in 0..=bytes.len() - 36 {
        let slice = &bytes[i..i + 36];
        if slice[8] != b'-' || slice[13] != b'-' || slice[18] != b'-' || slice[23] != b'-' {
            continue;
        }
        if !slice
            .iter()
            .enumerate()
            .all(|(pos, b)| matches!(pos, 8 | 13 | 18 | 23) || b.is_ascii_hexdigit())
        {
            continue;
        }
        if let Ok(candidate) = std::str::from_utf8(slice) {
            let lower = candidate.to_ascii_lowercase();
            if seen.insert(lower.clone()) && db::get_task(conn, &lower).ok().flatten().is_some() {
                found.push(lower);
            }
        }
    }
    found
}

fn sender_display_name(
    msg: &ChatMessage,
    employees_by_id: &HashMap<String, DigitalEmployee>,
) -> String {
    match msg.sender_type.as_str() {
        "user" => "用户".to_string(),
        "system" => "系统".to_string(),
        _ => employees_by_id
            .get(&msg.sender_id)
            .map(|e| format!("{}（@{} · {}）", e.name, e.handle, e.role))
            .unwrap_or_else(|| format!("数字员工({})", msg.sender_id)),
    }
}

/// 构造群聊执行的 `CHAT_CONTEXT.md`（纯 FTS5 召回快捷入口）
#[allow(clippy::too_many_arguments)]
pub fn build_chat_context_md(
    conn: &Connection,
    workspace_root: &Path,
    mcp_endpoint: &str,
    group: &ChatGroup,
    employee: &DigitalEmployee,
    user_message: &ChatMessage,
    history: &[ChatMessage],
    employees_by_id: &HashMap<String, DigitalEmployee>,
    effective_work_dir: Option<&str>,
    auto_context_limit: usize,
) -> String {
    build_chat_context_md_with_embedding(
        conn,
        workspace_root,
        mcp_endpoint,
        group,
        employee,
        user_message,
        history,
        employees_by_id,
        effective_work_dir,
        auto_context_limit,
        None,
    )
}

/// 构造群聊执行的 `CHAT_CONTEXT.md`，支持注入查询向量以启用「FTS5 + 语义向量」混合召回
#[allow(clippy::too_many_arguments)]
pub fn build_chat_context_md_with_embedding(
    conn: &Connection,
    workspace_root: &Path,
    mcp_endpoint: &str,
    group: &ChatGroup,
    employee: &DigitalEmployee,
    user_message: &ChatMessage,
    history: &[ChatMessage],
    employees_by_id: &HashMap<String, DigitalEmployee>,
    effective_work_dir: Option<&str>,
    auto_context_limit: usize,
    query_embedding: Option<(&str, &[f32])>,
) -> String {
    build_chat_context_md_for_hop(
        conn,
        workspace_root,
        mcp_endpoint,
        group,
        employee,
        user_message,
        history,
        employees_by_id,
        effective_work_dir,
        auto_context_limit,
        query_embedding,
        0,
    )
}

/// 构造群聊执行的 `CHAT_CONTEXT.md`；当 `a2a_hop >= 1`（A2A 跨员工接力）时自动切换为增量交接模式，
/// 跳过重复的静态记忆/个人画像/自动召回长文并压缩历史窗口，大幅节省多跳协作 Token。
#[allow(clippy::too_many_arguments)]
pub fn build_chat_context_md_for_hop(
    conn: &Connection,
    workspace_root: &Path,
    mcp_endpoint: &str,
    group: &ChatGroup,
    employee: &DigitalEmployee,
    user_message: &ChatMessage,
    history: &[ChatMessage],
    employees_by_id: &HashMap<String, DigitalEmployee>,
    effective_work_dir: Option<&str>,
    auto_context_limit: usize,
    query_embedding: Option<(&str, &[f32])>,
    a2a_hop: usize,
) -> String {
    let scoped = db::chat_topics::partitioned(conn);
    let topic = db::chat_topics::source(conn, &group.id, user_message.topic_id.as_deref())
        .ok()
        .flatten();
    let history: Vec<_> = history
        .iter()
        .filter(|m| m.group_id == group.id && m.topic_id == user_message.topic_id)
        .cloned()
        .collect();
    let history = history.as_slice();
    let is_handoff = a2a_hop > 0;
    let mut out = String::new();
    out.push_str("# WorkSinan 群聊任务上下文\n\n");
    out.push_str("## 群组信息\n\n");
    out.push_str(&format!("- 群组名称: {}\n", group.name));
    if !group.description.trim().is_empty() {
        out.push_str(&format!("- 群组说明: {}\n", group.description.trim()));
    }
    if let Some(dir) = effective_work_dir {
        out.push_str(&format!("- 工作目录: {dir}\n"));
    }
    if scoped {
        if let Some(t) = topic.as_ref() {
            out.push_str(&format!(
                "- 所属项目：{}，话题：{}。仅可使用本话题已授权资料。\n",
                t.project_name, t.name
            ));
        } else {
            out.push_str("- 公共讨论，禁止访问或推断其他项目资料。\n");
        }
    } else {
        out.push_str(&format!("- MCP 端点: {mcp_endpoint}\n"));
    }
    if is_handoff {
        out.push_str(&format!(
            "- 协同接力模式: A2A 第 {a2a_hop} 跳增量交接（已精简历史与静态背景，如需查阅更多文档或历史记录请按需调用 MCP 工具）\n"
        ));
    }

    out.push_str(&runner::format_employee_context_section(employee));

    if !is_handoff && !scoped {
        if let Some(dir) = effective_work_dir {
            let mem = crate::memory::read_project_memory(workspace_root, dir);
            if !mem.is_empty() {
                out.push_str("\n## 项目长期记忆（MEMORY.md）\n\n");
                out.push_str(&mem);
                out.push('\n');
            }
        }

        let profile = crate::memory::read_user_profile_for_context(workspace_root);
        if !profile.is_empty() {
            out.push_str("\n## 个人工作画像与偏好\n\n");
            out.push_str(&profile);
            out.push('\n');
        }
    }

    let (history_slice, msg_char_cap): (&[ChatMessage], usize) = if is_handoff {
        let start = history.len().saturating_sub(4);
        (&history[start..], 800)
    } else {
        (history, 2000)
    };
    out.push_str("\n## 最近群聊记录\n\n");
    if history_slice.is_empty() {
        out.push_str("（暂无历史对话）\n");
    } else {
        for item in history_slice {
            let speaker = sender_display_name(item, employees_by_id);
            out.push_str(&format!("### {} [{}]\n\n", speaker, item.created_at));
            let clipped: String = item.content.chars().take(msg_char_cap).collect();
            out.push_str(clipped.trim());
            if item.content.chars().count() > msg_char_cap {
                out.push_str("\n…（历史消息已截断）");
            }
            if !item.attachments.is_empty() {
                let names: Vec<&str> = item.attachments.iter().map(|a| a.name.as_str()).collect();
                out.push_str(&format!("\n\n> 附件: {}\n", names.join("、")));
            }
            if !item.linked_task_ids.is_empty() {
                out.push_str(&format!(
                    "\n\n> 关联任务 ID: {}\n",
                    item.linked_task_ids.join(", ")
                ));
            }
            out.push('\n');
        }
    }

    out.push_str("\n## 当前消息\n\n");
    if user_message.content.trim().is_empty() {
        out.push_str("（用户仅发送了附件，请结合下方附件内容处理）\n");
    } else {
        out.push_str(user_message.content.trim());
        out.push('\n');
    }

    if !user_message.attachments.is_empty() {
        out.push_str("\n## 本次消息附件\n\n");
        for att in &user_message.attachments {
            let abs = crate::attachments::absolute_path(workspace_root, att);
            out.push_str(&format!(
                "- **{}**（类型：`{}`，大小：{} 字节，本地路径：`{}`）\n",
                att.name,
                att.kind,
                att.size,
                abs.display()
            ));
        }
        let att_cap = if is_handoff { 4_000 } else { 12_000 };
        for att in &user_message.attachments {
            let abs = crate::attachments::absolute_path(workspace_root, att);
            if let Some(extracted) = crate::import::extract_attachment_text(&abs, &att.kind) {
                let trimmed = extracted.trim();
                if !trimmed.is_empty() {
                    let clipped: String = trimmed.chars().take(att_cap).collect();
                    out.push_str(&format!("\n### 附件正文：{}\n\n{}", att.name, clipped));
                    if trimmed.chars().count() > att_cap {
                        out.push_str("\n\n…（附件正文已截断，完整内容请直接读取本地路径）");
                    }
                    out.push('\n');
                }
            }
        }
    }

    let limit = if is_handoff || scoped {
        0
    } else {
        auto_context_limit.min(MAX_RECALLED_DOCS)
    };
    if limit > 0 {
        let opts = db::DocumentSearchOptions {
            limit: Some(limit),
            ..Default::default()
        };
        let search_res = if let Some((model, qvec)) = query_embedding {
            db::hybrid_search_documents_with_options(
                conn,
                user_message.content.trim(),
                Some(qvec),
                model,
                &opts,
            )
        } else {
            db::search_documents_with_options(conn, user_message.content.trim(), &opts)
        };
        if let Ok(hits) = search_res {
            if !hits.is_empty() {
                out.push_str("\n## 相关知识库 / 会议文档\n\n");
                for hit in hits {
                    out.push_str(&format!("### {}（{}）\n\n", hit.title, hit.rel_path));
                    let Ok(body) = crate::knowledge::context(conn, workspace_root, &hit.id) else {
                        continue;
                    };
                    let clipped: String = body.chars().take(3000).collect();
                    out.push_str(clipped.trim());
                    if body.chars().count() > 3000 {
                        out.push_str(&format!("\n\n…（正文已截断，完整路径：{}）", hit.rel_path));
                    }
                    out.push_str("\n\n---\n\n");
                }
            }
        }
    }
    if !is_handoff && !scoped {
        let mut mem_terms: Vec<String> = Vec::new();
        if !group.name.trim().is_empty() {
            mem_terms.push(group.name.trim().to_string());
        }
        if !employee.role.trim().is_empty() {
            mem_terms.push(employee.role.trim().to_string());
        }
        for tok in user_message
            .content
            .split(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        ',' | '.'
                            | '!'
                            | '?'
                            | ';'
                            | ':'
                            | '('
                            | ')'
                            | '['
                            | ']'
                            | '，'
                            | '。'
                            | '！'
                            | '？'
                            | '；'
                            | '：'
                            | '、'
                            | '（'
                            | '）'
                    )
            })
            .map(str::trim)
            .filter(|t| t.chars().count() >= 2)
            .take(6)
        {
            mem_terms.push(tok.to_string());
        }
        let recalled = db::recall_relevant_memories_with_embedding(
            conn,
            effective_work_dir,
            &mem_terms,
            query_embedding,
            3,
        );
        if !recalled.is_empty() {
            let hit_ids: Vec<String> = recalled.iter().map(|m| m.id.clone()).collect();
            db::bump_memory_hits(conn, &hit_ids);
            out.push_str("\n## 历史沉淀经验与避坑约束（司南自动召回）\n\n");
            for item in recalled {
                out.push_str(&format!("- [{}] {}\n", item.category, item.content.trim()));
            }
            out.push('\n');
        }
    }

    let permitted_tools: Vec<String> =
        mcp::openai_tool_definitions(&employee.permission_level, &employee.allowed_mcp_tools)
            .into_iter()
            .filter_map(|v| {
                v.pointer("/function/name")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .filter(|name| {
                !scoped
                    || (employee.runtime_mode == "cloud_llm"
                        && scoped_tool(name, topic.as_ref().and_then(|t| t.goal_id.as_deref())))
            })
            .collect();
    let perm_rule = match employee.permission_level.as_str() {
        "readonly" => "仅允许只读检索与分析，禁止修改本地代码仓库、写入文档或创建/派发任务。",
        "workspace" => {
            "仅允许在 WorkSinan 工作区（知识库/会议/任务）内读写，禁止越权修改本地项目源码。"
        }
        _ => "允许在绑定的本地项目目录内执行开发、测试、Git 操作及调用全部已授权 MCP 工具。",
    };
    out.push_str("\n## 权限边界与已授权 MCP 工具\n\n");
    out.push_str(&format!(
        "- 权限级别：`{}`（{perm_rule}）\n",
        employee.permission_level
    ));
    out.push_str(&format!(
        "- 当前归属标识：`employee_id = {}`，`source_group_id = {}`（调用 `create_subtask` 时可透传）\n",
        employee.id, group.id
    ));
    if permitted_tools.is_empty() {
        out.push_str("- 已授权 MCP 工具：无\n");
    } else {
        let listed = permitted_tools
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("- 已授权 MCP 工具：{listed}\n"));
    }

    let peers: Vec<&DigitalEmployee> = group
        .member_ids
        .iter()
        .filter_map(|id| employees_by_id.get(id))
        .filter(|e| e.enabled)
        .collect();
    if !peers.is_empty() {
        out.push_str("\n## 同群协作成员\n\n");
        for peer in &peers {
            let self_tag = if peer.id == employee.id {
                "（你自己）"
            } else {
                ""
            };
            out.push_str(&format!(
                "- **{}** (`@{}`) — {}{}\n",
                peer.name, peer.handle, peer.role, self_tag
            ));
        }
    }

    let active_goals: Vec<db::Goal> = db::list_goals(conn, Some(&group.id))
        .unwrap_or_default()
        .into_iter()
        .filter(|g| {
            g.status == "active"
                && (!scoped || topic.as_ref().and_then(|t| t.goal_id.as_ref()) == Some(&g.id))
        })
        .collect();
    if !active_goals.is_empty() {
        out.push_str("\n## 当前长期目标（Goal）\n\n");
        for g in active_goals.iter().take(3) {
            out.push_str(&format!("### {}（ID: `{}`）\n\n", g.title, g.id));
            if !g.description.trim().is_empty() {
                out.push_str(&format!("- 目标说明：{}\n", g.description.trim()));
            }
            if !g.success_criteria.trim().is_empty() {
                out.push_str(&format!("- 验收标准：{}\n", g.success_criteria.trim()));
            }
            out.push_str(&format!(
                "- 规划阶段：`{}` | 巡检频率：`{}` `{}` | {}\n",
                g.planning_phase,
                g.schedule_kind,
                g.schedule_value,
                g.budget_summary()
            ));
            let milestones = db::list_goal_milestones(conn, &g.id).unwrap_or_default();
            if !milestones.is_empty() {
                out.push_str("\n#### 目标里程碑\n\n");
                for m in &milestones {
                    let verify = m
                        .verify_cmd
                        .as_deref()
                        .map(|c| format!(" | verify: `{c}`"))
                        .unwrap_or_default();
                    out.push_str(&format!(
                        "- [{}] M{}. {} (ID: `{}`){}\n",
                        m.status, m.seq, m.title, m.id, verify
                    ));
                }
            }
            let baselines = db::list_completed_milestone_baselines(conn, &g.id).unwrap_or_default();
            if !baselines.is_empty() {
                out.push_str("\n#### 已验收权威基线产物\n\n");
                for (ms, art) in baselines.iter().take(6) {
                    let sum = if art.summary.trim().is_empty() {
                        String::new()
                    } else {
                        format!(
                            "：{}",
                            art.summary.trim().chars().take(160).collect::<String>()
                        )
                    };
                    out.push_str(&format!(
                        "- M{}. {} / **{}** (`{}`){}\n",
                        ms.seq, ms.title, art.title, art.path, sum
                    ));
                }
            }
            let goal_facts = db::list_canonical_facts_for_goal(
                conn,
                Some(&g.id),
                g.work_dir.as_deref(),
                None,
                Some("active"),
                8,
            )
            .unwrap_or_default();
            if !goal_facts.is_empty() {
                out.push_str("\n#### 目标已核验规范事实（L1）\n\n");
                for f in &goal_facts {
                    out.push_str(&format!(
                        "- `{}` = **{}** (v{})\n",
                        f.subject_key, f.fact_value, f.version
                    ));
                }
            }
            if !g.current_state.trim().is_empty() {
                let clipped: String = g.current_state.chars().take(4000).collect();
                out.push_str(&format!(
                    "\n#### 当前最新进展与阻塞\n\n{}\n",
                    clipped.trim()
                ));
                if g.current_state.chars().count() > 4000 {
                    out.push_str("\n…（目标状态已截断）\n");
                }
            }
            out.push('\n');
        }
    }

    if peers.len() >= 2 || !active_goals.is_empty() {
        out.push_str("\n## 团队自主协作协议\n\n");
        out.push_str(
            "- **跨角色接力**：只有当你确实需要同群同事核实信息、评审改动或接手下一步工作时，才在回复中直接 `@对方handle` 并明确写出具体问题或交付物；严禁无意义寒暄或重复 `@` 自己。\n",
        );
        out.push_str(
            "- **静默巡检**：若本次为定期站会/巡检且经检查无新增进展、无风险、也无需打扰同事，请直接回复 `[[SILENT]]`。\n",
        );
        out.push_str(
            "- **更新长期目标状态**：若你是本次站会负责人或完成了阶段性推进，可在回复末尾附带 `[[GOAL_STATE]]` ... `[[/GOAL_STATE]]` 区块（简明列出已完成、进行中、待确认/阻塞、下一步），系统会自动同步到长期目标看板。\n",
        );
        out.push_str(
            "- **升级人类决策**：遇到需要用户拍板、授权或外部依赖卡死时，在回复中标记 `[[NEED_HUMAN]]` 或 `@用户` 并写清需要确认的选项，系统会主动弹窗提醒用户。\n",
        );
    }
    out
}

fn resolve_cli_tool(
    conn: &Connection,
    bundle: &ConfigBundle,
    employee: &DigitalEmployee,
) -> Result<(String, ToolDef), String> {
    if let Some(ref key) = employee.tool_key {
        if let Some(tool) = bundle.tools.tools.get(key) {
            if tool.mode == "cli" {
                let check = db::evaluate_quota(conn, key, tool)?;
                if check.level != "exceeded" {
                    return Ok((key.clone(), tool.clone()));
                }
                for fb_key in &tool.fallback_tools {
                    if let Some(fb_tool) = bundle.tools.tools.get(fb_key) {
                        if fb_tool.mode == "cli"
                            && db::evaluate_quota(conn, fb_key, fb_tool)
                                .map(|q| q.level != "exceeded")
                                .unwrap_or(false)
                        {
                            return Ok((fb_key.clone(), fb_tool.clone()));
                        }
                    }
                }
                return Err(format!(
                    "数字员工「{}」绑定的工具 {} 额度已超限且无可用降级工具",
                    employee.name, tool.name
                ));
            }
        }
    }
    for key in config::ordered_tool_keys(&bundle.tools.tools) {
        if let Some(tool) = bundle.tools.tools.get(&key) {
            if tool.mode == "cli"
                && db::evaluate_quota(conn, &key, tool)
                    .map(|q| q.level != "exceeded")
                    .unwrap_or(false)
            {
                return Ok((key, tool.clone()));
            }
        }
    }
    Err("当前没有可用的 CLI 模式 AI 工具，请先检查 tools.yaml 配置与额度".to_string())
}

/// 收集主 CLI 工具运行期异常时的备用 CLI 工具列表：
/// 优先使用该工具配置的 `fallback_tools`，再补充 `tools.yaml` 中其余可用且未超额的 CLI 工具（最多 2 个）。
fn fallback_cli_tools(
    conn: &Connection,
    bundle: &ConfigBundle,
    primary_tool: &ToolDef,
    tried: &HashSet<String>,
) -> Vec<(String, ToolDef)> {
    let mut out: Vec<(String, ToolDef)> = Vec::new();
    let mut seen: HashSet<String> = tried.clone();
    let candidate_keys: Vec<String> = primary_tool
        .fallback_tools
        .iter()
        .cloned()
        .chain(config::ordered_tool_keys(&bundle.tools.tools))
        .collect();
    for key in candidate_keys {
        if !seen.insert(key.clone()) {
            continue;
        }
        let Some(tool) = bundle.tools.tools.get(&key) else {
            continue;
        };
        if tool.mode != "cli" {
            continue;
        }
        if db::evaluate_quota(conn, &key, tool)
            .map(|q| q.level != "exceeded")
            .unwrap_or(false)
        {
            out.push((key, tool.clone()));
            if out.len() >= 2 {
                break;
            }
        }
    }
    out
}

pub(crate) fn extract_cli_reply_opt(
    reply_path: &Path,
    raw_stdout_lines: &[String],
) -> Option<String> {
    if let Ok(text) = fs::read_to_string(reply_path) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let mut final_result: Option<String> = None;
    let mut json_chunks: Vec<String> = Vec::new();
    let mut stream_deltas = String::new();
    let mut plain_lines: Vec<String> = Vec::new();
    for line in raw_stdout_lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                // 跳过 CLI 返回的结构化错误事件，避免被当作正常回复展示并导致报错信息重复
                let is_claude_error = v.get("is_error").and_then(Value::as_bool) == Some(true)
                    || v.get("is_api_error_message").and_then(Value::as_bool) == Some(true);
                let is_agy_error = v.get("event").and_then(Value::as_str) == Some("result")
                    && v.get("status").and_then(Value::as_str).is_some_and(|s| {
                        s.eq_ignore_ascii_case("error") || s.eq_ignore_ascii_case("failed")
                    });
                if is_claude_error || is_agy_error {
                    continue;
                }
                if let Some(text) = v.pointer("/result").and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        final_result = Some(text.trim().to_string());
                    }
                } else if let Some(text) = v.pointer("/response").and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        final_result = Some(text.trim().to_string());
                    }
                } else if let Some(text) = v.pointer("/item/text").and_then(Value::as_str) {
                    let is_reasoning =
                        v.pointer("/item/type").and_then(Value::as_str) == Some("reasoning");
                    if !is_reasoning && !text.trim().is_empty() {
                        json_chunks.push(text.trim().to_string());
                    }
                } else if let Some(delta) =
                    v.pointer("/step_update/text_delta").and_then(Value::as_str)
                {
                    stream_deltas.push_str(delta);
                } else if let Some(arr) = v.pointer("/message/content").and_then(Value::as_array) {
                    for part in arr {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            if !t.trim().is_empty() {
                                json_chunks.push(t.trim().to_string());
                            }
                        }
                    }
                }
                continue;
            }
        }
        plain_lines.push(line.clone());
    }
    if let Some(result) = final_result {
        return Some(result);
    }
    if !json_chunks.is_empty() {
        return Some(json_chunks.join("\n\n"));
    }
    let trimmed_deltas = stream_deltas.trim();
    if !trimmed_deltas.is_empty() {
        return Some(trimmed_deltas.to_string());
    }
    let joined = plain_lines.join("\n").trim().to_string();
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

/// 过滤 CLI 在非交互管道模式下必然输出的良性提示行（如 Codex 的 stdin 提示），
/// 避免其掩盖真正的 JSON 错误信息或污染实时状态栏。
pub(crate) fn is_benign_cli_stderr_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case("Reading additional input from stdin...")
}

/// 判断一行 stdout JSON 是否代表本轮 CLI 执行已到达协议终态。
/// Codex CLI 在接入 stdio MCP 服务或实验特性时，偶发输出 `turn.completed` / `turn.failed` 后
/// 子进程未及时退出，识别终态事件可避免调用方无限干等。
pub(crate) fn is_cli_terminal_json_line(raw_line: &str) -> bool {
    let trimmed = raw_line.trim();
    if !trimmed.starts_with('{') {
        return false;
    }
    let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
        return false;
    };
    if let Some(ev_type) = v.get("type").and_then(Value::as_str) {
        return matches!(ev_type, "turn.completed" | "turn.failed" | "result");
    }
    if let Some(ev) = v.get("event").and_then(Value::as_str) {
        return ev == "result";
    }
    false
}

/// 从 CLI 的 JSON 事件流（stdout）中提取结构化错误信息。
/// 优先返回致命错误（`turn.failed`、顶层 `error`、`is_error: true`、`status: ERROR/FAILED`），
/// 仅在无致命错误时回退到 `item.type == "error"` 提示。
pub(crate) fn extract_cli_error_opt(raw_stdout_lines: &[String]) -> Option<String> {
    let mut fatal_error: Option<String> = None;
    let mut item_error: Option<String> = None;
    for line in raw_stdout_lines {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(ev_type) = v.get("type").and_then(Value::as_str) {
            match ev_type {
                "turn.failed" | "error" => {
                    if let Some(msg) = v
                        .pointer("/error/message")
                        .or_else(|| v.get("message"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        fatal_error = Some(msg.to_string());
                    }
                }
                "result" if v.get("is_error").and_then(Value::as_bool) == Some(true) => {
                    if let Some(msg) = v
                        .get("result")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        fatal_error = Some(msg.to_string());
                    } else if let Some(arr) = v.get("errors").and_then(Value::as_array) {
                        let joined: Vec<&str> = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect();
                        if !joined.is_empty() {
                            fatal_error = Some(joined.join("\n"));
                        }
                    }
                }
                "item.completed"
                    if v.pointer("/item/type").and_then(Value::as_str) == Some("error") =>
                {
                    if let Some(msg) = v
                        .pointer("/item/message")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        item_error = Some(msg.to_string());
                    }
                }
                _ => {}
            }
        } else if v.get("event").and_then(Value::as_str) == Some("result") {
            let status = v.get("status").and_then(Value::as_str).unwrap_or("");
            if status.eq_ignore_ascii_case("error") || status.eq_ignore_ascii_case("failed") {
                if let Some(msg) = [
                    v.pointer("/error/message"),
                    v.get("error"),
                    v.get("message"),
                    v.get("response"),
                ]
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .find(|s| !s.is_empty())
                {
                    fatal_error = Some(msg.to_string());
                }
            }
        }
    }
    fatal_error.or(item_error)
}

#[allow(dead_code)]
fn extract_cli_reply(reply_path: &Path, raw_stdout_lines: &[String]) -> String {
    extract_cli_reply_opt(reply_path, raw_stdout_lines)
        .unwrap_or_else(|| "（执行完成，未输出正文内容，可查看运行日志。）".to_string())
}

fn finalize_cli_chat_reply(
    reply_path: &Path,
    stdout_lines: &[String],
    stderr_lines: &[String],
    exit_code: i32,
) -> (String, &'static str) {
    if let Some(reply_text) = extract_cli_reply_opt(reply_path, stdout_lines) {
        if exit_code == 0 {
            return (reply_text, "done");
        }
        return (
            format!("{reply_text}\n\n> CLI 退出码异常（{exit_code}），可查看运行日志排查。"),
            "failed",
        );
    }

    let json_err = extract_cli_error_opt(stdout_lines);
    let non_empty_stderr: Vec<&str> = stderr_lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !is_benign_cli_stderr_line(l))
        .collect();
    let tail_start = non_empty_stderr.len().saturating_sub(6);
    let mut combined_parts: Vec<String> = Vec::new();
    if let Some(err) = json_err {
        combined_parts.push(err);
    }
    if !non_empty_stderr.is_empty() {
        combined_parts.push(non_empty_stderr[tail_start..].join("\n"));
    }
    let raw_excerpt = combined_parts.join("\n");
    let stderr_excerpt = if raw_excerpt.chars().count() > 800 {
        let head: String = raw_excerpt.chars().take(800).collect();
        format!("{head}…")
    } else {
        raw_excerpt
    };

    if !stderr_excerpt.is_empty() {
        let model_hint = match runner::classify_cli_runtime_failure(stdout_lines, stderr_lines) {
            Some(runner::CliRuntimeFailure::ModelNotFound { failed_model }) => {
                let model_label = failed_model
                    .as_deref()
                    .map(|m| format!("（`{m}`）"))
                    .unwrap_or_default();
                format!(
                    "\n> 排查建议：当前 CLI 选用的模型{model_label}不存在或无访问权限，请检查本机 `~/.claude/settings.json`（或 CC Switch 当前供应商配置），或在「系统设置 → tools.yaml」中显式指定可用 `--model`。"
                )
            }
            _ => String::new(),
        };
        let footer = if exit_code == 0 {
            "> 执行未产生正文输出（常见原因：无头模式工具/MCP 权限受限），请检查工具配置或查看运行日志排查。"
                .to_string()
        } else {
            format!("> CLI 退出码异常（{exit_code}），请查看运行日志排查。")
        };
        return (
            format!(
                "执行未输出正文内容，CLI 错误输出：\n\n```text\n{stderr_excerpt}\n```\n\n{footer}{model_hint}"
            ),
            "failed",
        );
    }

    if exit_code == 0 {
        (
            "（执行完成，未输出正文内容，可查看运行日志。）".to_string(),
            "done",
        )
    } else {
        (
            format!(
                "（执行完成，未输出正文内容，可查看运行日志。）\n\n> CLI 退出码异常（{exit_code}），可查看运行日志排查。"
            ),
            "failed",
        )
    }
}

pub const DEFAULT_A2A_MAX_HOPS: usize = 2;
const MAX_A2A_FANOUT_PER_HOP: usize = 3;

#[derive(Debug, Clone)]
pub struct A2aPolicy {
    pub goal_id: Option<String>,
    pub max_hops: usize,
}

impl Default for A2aPolicy {
    fn default() -> Self {
        Self {
            goal_id: None,
            max_hops: DEFAULT_A2A_MAX_HOPS,
        }
    }
}

pub fn is_silent_reply(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return true;
    }
    let upper = trimmed.to_ascii_uppercase();
    upper.contains("[[SILENT]]") || upper.contains("[[NO_ACTION]]")
}

pub fn extract_goal_state_update(content: &str) -> Option<String> {
    const START: &str = "[[GOAL_STATE]]";
    const END: &str = "[[/GOAL_STATE]]";
    let s = content.find(START)?;
    let after = &content[s + START.len()..];
    let e = after.find(END)?;
    let body = after[..e].trim();
    if body.is_empty() {
        None
    } else {
        Some(body.to_string())
    }
}

pub fn strip_goal_state_block(content: &str) -> String {
    const START: &str = "[[GOAL_STATE]]";
    const END: &str = "[[/GOAL_STATE]]";
    let Some(s) = content.find(START) else {
        return content.to_string();
    };
    let after = &content[s + START.len()..];
    let Some(e) = after.find(END) else {
        return content.to_string();
    };
    let before = content[..s].trim_end();
    let rest = after[e + END.len()..].trim_start();
    match (before.is_empty(), rest.is_empty()) {
        (true, true) => String::new(),
        (true, false) => rest.to_string(),
        (false, true) => before.to_string(),
        (false, false) => format!("{before}\n\n{rest}"),
    }
}

pub fn needs_human_attention(content: &str) -> bool {
    let upper = content.to_ascii_uppercase();
    if upper.contains("[[NEED_HUMAN]]") {
        return true;
    }
    for token in ["@用户", "@老板", "@human", "@HUMAN", "@Human"] {
        let mut start = 0;
        while let Some(pos) = content[start..].find(token) {
            let abs = start + pos;
            let prev_ok = content[..abs]
                .chars()
                .next_back()
                .map(|c| !c.is_ascii_alphanumeric())
                .unwrap_or(true);
            if prev_ok {
                return true;
            }
            start = abs + token.len();
        }
    }
    false
}

pub fn extract_a2a_handoff_targets(
    content: &str,
    sender_id: &str,
    members: &[DigitalEmployee],
    visited_edges: &HashSet<(String, String)>,
) -> Vec<DigitalEmployee> {
    if is_silent_reply(content) {
        return Vec::new();
    }
    let mentioned = parse_mentions(content, members);
    let mut out = Vec::new();
    for emp in mentioned {
        if !emp.enabled || emp.id == sender_id {
            continue;
        }
        if visited_edges.contains(&(sender_id.to_string(), emp.id.clone())) {
            continue;
        }
        out.push(emp);
        if out.len() >= MAX_A2A_FANOUT_PER_HOP {
            break;
        }
    }
    out
}

pub struct RelayContext {
    pub app: AppHandle,
    pub db: Arc<Mutex<Connection>>,
    pub cfg: Arc<RwLock<ConfigBundle>>,
    pub running: Arc<Mutex<HashMap<String, RunningProc>>>,
    pub group: ChatGroup,
    pub user_message: ChatMessage,
    pub targets: Vec<DigitalEmployee>,
    pub a2a: Option<A2aPolicy>,
}

static WORK_DIR_LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    OnceLock::new();
static RELAY_CANCELS: OnceLock<Mutex<HashMap<String, Arc<RelayCancel>>>> = OnceLock::new();

struct RelayCancel {
    group_id: String,
    tx: tokio::sync::watch::Sender<bool>,
}

impl RelayCancel {
    fn new(group_id: &str) -> Self {
        let (tx, _) = tokio::sync::watch::channel(false);
        Self {
            group_id: group_id.to_string(),
            tx,
        }
    }

    fn cancel(&self) {
        self.tx.send_replace(true);
    }

    fn is_cancelled(&self) -> bool {
        *self.tx.borrow()
    }

    async fn wait(&self) {
        let mut rx = self.tx.subscribe();
        let _ = rx.wait_for(|&v| v).await;
    }
}

struct RelayCancelGuard {
    user_message_id: String,
    handle: Arc<RelayCancel>,
}

impl Drop for RelayCancelGuard {
    fn drop(&mut self) {
        if let Some(registry) = RELAY_CANCELS.get() {
            if let Ok(mut map) = registry.lock() {
                if map
                    .get(&self.user_message_id)
                    .is_some_and(|cur| Arc::ptr_eq(cur, &self.handle))
                {
                    map.remove(&self.user_message_id);
                }
            }
        }
    }
}

fn register_relay_cancel(group_id: &str, user_message_id: &str) -> Arc<RelayCancel> {
    let registry = RELAY_CANCELS.get_or_init(|| Mutex::new(HashMap::new()));
    let handle = Arc::new(RelayCancel::new(group_id));
    if let Ok(mut map) = registry.lock() {
        if let Some(prev) = map.insert(user_message_id.to_string(), handle.clone()) {
            prev.cancel();
        }
    }
    handle
}

/// 取消某条用户消息关联的群聊接力协程（含排队等待群锁与多员工接力间隙）。
pub fn cancel_user_message_relay(user_message_id: &str) {
    if let Some(registry) = RELAY_CANCELS.get() {
        if let Ok(map) = registry.lock() {
            if let Some(handle) = map.get(user_message_id) {
                handle.cancel();
            }
        }
    }
}

/// 取消指定群组内全部正在执行或排队等待的接力协程（清空群聊 / 删除群组前调用）。
pub fn cancel_group_relays(group_id: &str) {
    if let Some(registry) = RELAY_CANCELS.get() {
        if let Ok(map) = registry.lock() {
            for handle in map.values() {
                if handle.group_id == group_id {
                    handle.cancel();
                }
            }
        }
    }
}

/// 计算当前员工执行所需的本地目录互斥锁键：
/// - 仅当以 CLI 模式运行、具备 `full_local` 写权限且绑定了有效本地工作目录时，
///   才按规范化目录路径加互斥锁，防止并发修改同一 Git 仓库导致锁冲突或文件踩踏；
/// - `cloud_llm` 员工（底层 `dispatch_task` 已有目录互斥与并发控制）、只读/工作区员工
///   以及未绑定目录的员工均返回 `None`，允许同群多条 @ 指令直接并行执行。
pub(crate) fn relay_serial_lock_key(
    group: &ChatGroup,
    employee: &DigitalEmployee,
) -> Option<String> {
    if employee.runtime_mode == "cloud_llm" || employee.permission_level != "full_local" {
        return None;
    }
    let dir = group
        .default_work_dir
        .as_deref()
        .or(employee.default_work_dir.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(format!("workdir:{}", runner::normalize_work_dir_key(dir)))
}

/// 获取指定工作目录键的串行执行锁。
fn work_dir_serial_lock(lock_key: &str) -> Arc<tokio::sync::Mutex<()>> {
    let locks = WORK_DIR_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut map) = locks.lock() else {
        return Arc::new(tokio::sync::Mutex::new(()));
    };
    map.entry(lock_key.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// 判断 `dispatch_task` 的失败是否属于可自动排程重试的资源占用冲突（同目录写锁或并发上限）。
pub(crate) fn is_retryable_dispatch_conflict(err_text: &str) -> bool {
    err_text.contains("正被其他运行中任务") || err_text.contains("并发已达上限")
}

/// 检查当前全局运行槽位是否允许派发指定工作目录的任务（同时校验并发上限与跨群/全局同目录互斥）。
pub(crate) fn can_dispatch_work_dir_now(
    running: &HashMap<String, RunningProc>,
    max_concurrency: usize,
    work_dir: Option<&str>,
) -> bool {
    if runner::active_task_count(running) >= max_concurrency.max(1) {
        return false;
    }
    if let Some(wd) = work_dir.map(str::trim).filter(|s| !s.is_empty()) {
        if runner::work_dir_busy_by(running, wd, None).is_some() {
            return false;
        }
    }
    true
}

fn emit_system_notice(ctx: &RelayContext, content: String, linked_task_ids: Vec<String>) {
    let now = db::now_string();
    let msg = ChatMessage {
        topic_id: ctx.user_message.topic_id.clone(),
        id: uuid::Uuid::new_v4().to_string(),
        group_id: ctx.group.id.clone(),
        sender_type: "system".to_string(),
        sender_id: "system".to_string(),
        content,
        mentions: Vec::new(),
        reply_to_id: Some(ctx.user_message.id.clone()),
        linked_task_ids,
        tool_calls_log: Vec::new(),
        attachments: Vec::new(),
        status: "done".to_string(),
        created_at: now.clone(),
        updated_at: now,
    };
    if let Ok(conn) = ctx.db.lock() {
        if db::insert_chat_message(&conn, &msg).is_ok() {
            let _ = ctx.app.emit("chat-message-created", &msg);
        }
    }
}

const RELAY_UPSTREAM_WAIT_MAX_SECS: u64 = 300;

/// 在多员工接力场景中，若上游员工仍有正在后台执行的关联任务，
/// 等待其全部进入终态后再唤醒下游员工，防止下游抢跑。
/// 返回 `Ok(())` 表示可继续接力；`Err(reason)` 表示上游任务失败、超时或被手动中止。
async fn wait_upstream_tasks_for_relay(
    ctx: &RelayContext,
    task_ids: &[String],
    relay_cancel: &RelayCancel,
) -> Result<(), String> {
    if task_ids.is_empty() {
        return Ok(());
    }
    let mut waited = 0u64;
    loop {
        if relay_cancel.is_cancelled() {
            return Err("已被手动中止".to_string());
        }
        let mut active_ids = Vec::new();
        let mut failed_titles = Vec::new();
        if let Ok(conn) = ctx.db.lock() {
            for tid in task_ids {
                if let Ok(Some(task)) = db::get_task(&conn, tid) {
                    match task.status.as_str() {
                        "running" | "todo" | "waiting_review" => active_ids.push(tid.clone()),
                        "failed" => failed_titles.push(task.title),
                        _ => {}
                    }
                }
            }
        }
        if !failed_titles.is_empty() {
            return Err(format!(
                "上游关联任务执行失败（{}）",
                failed_titles.join("、")
            ));
        }
        if active_ids.is_empty() {
            return Ok(());
        }
        if waited >= RELAY_UPSTREAM_WAIT_MAX_SECS {
            return Err(format!(
                "上游后台任务执行超过 {} 秒尚未结束",
                RELAY_UPSTREAM_WAIT_MAX_SECS
            ));
        }
        tokio::select! {
            _ = relay_cancel.wait() => return Err("已被手动中止".to_string()),
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
        waited += 2;
    }
}

struct RelayTurn {
    employee: DigitalEmployee,
    hop: usize,
    trigger_msg: ChatMessage,
}

// Ordinary chat only inherits the historical daily-goal behavior. A new
// goal's approved budget belongs to its explicit relays and bound tasks.
fn implicit_chat_goal(goals: &[db::Goal]) -> Option<String> {
    let mut active = goals.iter().filter(|g| g.status == "active");
    let only = active.next()?;
    (only.total_token_budget.is_none() && active.next().is_none()).then(|| only.id.clone())
}

fn check_goal_relay(goal: &db::Goal, today: &str) -> Result<(), String> {
    if goal.status != "active" || goal.planning_phase == "completed" {
        return Err("目标已暂停或结束".into());
    }
    if goal.planning_phase == "awaiting_approval" {
        return Err("长期目标正在等待用户审批执行计划".into());
    }
    if goal.turn_limit_reached(today) {
        return Err("今日自主协作轮次预算已用完".into());
    }
    if db::is_goal_token_budget_exceeded(goal, today) {
        return Err(goal.budget_notice().into());
    }
    Ok(())
}

fn admit_goal_relay(conn: &Connection, gid: &str) -> Result<(), String> {
    let today = db::today_date_string();
    let g = crate::goal_engine::policy::active(conn, gid)?;
    check_goal_relay(&g, &today)?;
    if !db::consume_goal_turn_budget(conn, gid, &today)? {
        return Err("今日自主协作轮次已用完，暂停后续接力".into());
    }
    Ok(())
}

/// 异步启动群聊数字员工执行（可控并行 + 同目录写互斥 + 多员工串行接力 + A2A 自主 @ 协同 + 防死循环护栏）
pub fn spawn_group_relay(mut ctx: RelayContext) {
    {
        let Ok(c) = ctx.db.lock() else { return };
        if db::chat_topics::partitioned(&c) {
            let Ok(source) =
                db::chat_topics::source(&c, &ctx.group.id, ctx.user_message.topic_id.as_deref())
            else {
                return;
            };
            ctx.group.default_work_dir = source.and_then(|t| t.work_dir);
            for emp in &mut ctx.targets {
                emp.default_work_dir = None;
            }
        }
    }
    let relay_cancel = register_relay_cancel(&ctx.group.id, &ctx.user_message.id);
    tauri::async_runtime::spawn(async move {
        let _cancel_guard = RelayCancelGuard {
            user_message_id: ctx.user_message.id.clone(),
            handle: relay_cancel.clone(),
        };

        let policy = ctx.a2a.clone().unwrap_or_default();
        let (group_members, fallback_goal_id) = match ctx.db.lock() {
            Ok(conn) => {
                let all = db::list_employees(&conn, true).unwrap_or_default();
                let member_set: HashSet<&str> =
                    ctx.group.member_ids.iter().map(String::as_str).collect();
                let members: Vec<DigitalEmployee> = all
                    .into_iter()
                    .filter(|e| {
                        (policy.goal_id.is_some() && member_set.is_empty())
                            || member_set.contains(e.id.as_str())
                    })
                    .collect();
                let single_active_goal = if db::chat_topics::partitioned(&conn) {
                    db::chat_topics::source(
                        &conn,
                        &ctx.group.id,
                        ctx.user_message.topic_id.as_deref(),
                    )
                    .ok()
                    .flatten()
                    .and_then(|t| t.goal_id)
                } else if policy.goal_id.is_none() {
                    db::list_goals(&conn, Some(&ctx.group.id))
                        .ok()
                        .and_then(|goals| implicit_chat_goal(&goals))
                } else {
                    None
                };
                let mut members = members;
                if db::chat_topics::partitioned(&conn) {
                    for emp in &mut members {
                        emp.default_work_dir = None;
                    }
                }
                (members, single_active_goal)
            }
            Err(_) => (Vec::new(), None),
        };
        let state_goal_id = policy.goal_id.clone().or(fallback_goal_id);

        let mut queue: VecDeque<RelayTurn> = ctx
            .targets
            .iter()
            .cloned()
            .map(|employee| RelayTurn {
                employee,
                hop: 0,
                trigger_msg: ctx.user_message.clone(),
            })
            .collect();
        let mut visited_edges: HashSet<(String, String)> = HashSet::new();

        while let Some(turn) = queue.pop_front() {
            if relay_cancel.is_cancelled() {
                break;
            }

            let employee = &turn.employee;
            // 仅在 full_local CLI 操作同一本地工作目录时按目录粒度串行排队，其余场景直接并行
            let dir_lock_arc =
                relay_serial_lock_key(&ctx.group, employee).map(|key| work_dir_serial_lock(&key));
            let _dir_guard = if let Some(ref lock) = dir_lock_arc {
                match lock.try_lock() {
                    Ok(guard) => Some(guard),
                    Err(_) => {
                        let _ = ctx.app.emit(
                            "chat-message-queued",
                            json!({
                                "groupId": ctx.group.id,
                                "messageId": ctx.user_message.id,
                                "queued": true
                            }),
                        );
                        let acquired = tokio::select! {
                            _ = relay_cancel.wait() => None,
                            guard = lock.lock() => Some(guard),
                        };
                        let _ = ctx.app.emit(
                            "chat-message-queued",
                            json!({
                                "groupId": ctx.group.id,
                                "messageId": ctx.user_message.id,
                                "queued": false
                            }),
                        );
                        match acquired {
                            Some(guard) => Some(guard),
                            None => return,
                        }
                    }
                }
            } else {
                None
            };

            if relay_cancel.is_cancelled() {
                break;
            }

            // Approval and usage can change while this turn waits for the directory.
            if let Some(ref gid) = policy.goal_id {
                let admission = ctx
                    .db
                    .lock()
                    .map_err(|_| "数据库不可用".to_string())
                    .and_then(|conn| admit_goal_relay(&conn, gid));
                let _ = ctx.app.emit("goals-changed", json!({ "goalId": gid }));
                if let Err(reason) = admission {
                    emit_system_notice(&ctx, reason, Vec::new());
                    break;
                }
            }

            let reply_id = uuid::Uuid::new_v4().to_string();
            let now = db::now_string();
            let placeholder = ChatMessage {
                topic_id: ctx.user_message.topic_id.clone(),
                id: reply_id.clone(),
                group_id: ctx.group.id.clone(),
                sender_type: "employee".to_string(),
                sender_id: employee.id.clone(),
                content: String::new(),
                mentions: Vec::new(),
                reply_to_id: Some(turn.trigger_msg.id.clone()),
                linked_task_ids: Vec::new(),
                tool_calls_log: Vec::new(),
                attachments: Vec::new(),
                status: "running".to_string(),
                created_at: now.clone(),
                updated_at: now,
            };
            if let Ok(conn) = ctx.db.lock() {
                if db::insert_chat_message(&conn, &placeholder).is_err() {
                    break;
                }
            } else {
                break;
            }
            let _ = ctx.app.emit("chat-message-created", &placeholder);

            let outcome = if employee.runtime_mode == "cloud_llm" {
                run_cloud_llm_reply(
                    &ctx,
                    employee,
                    &turn.trigger_msg,
                    &reply_id,
                    turn.hop,
                    state_goal_id.as_deref(),
                    &relay_cancel,
                )
                .await
            } else {
                run_cli_agent_reply(
                    &ctx,
                    employee,
                    &turn.trigger_msg,
                    &reply_id,
                    turn.hop,
                    state_goal_id.as_deref(),
                    &relay_cancel,
                )
                .await
            };
            drop(_dir_guard);

            if relay_cancel.is_cancelled() {
                break;
            }

            let (final_status, linked_ids, finished_msg, silent) = match outcome {
                Ok((raw_content, linked_task_ids, tool_logs, status)) => {
                    let mut display_content = raw_content.clone();
                    let mut is_silent = false;
                    if status == "done" {
                        if let Some(state_md) = extract_goal_state_update(&raw_content) {
                            if let Some(ref gid) = state_goal_id {
                                if let Ok(conn) = ctx.db.lock() {
                                    if db::update_goal_state(&conn, gid, &state_md).is_ok() {
                                        let _ =
                                            ctx.app.emit("goals-changed", json!({ "goalId": gid }));
                                    }
                                }
                            }
                            let stripped = strip_goal_state_block(&raw_content);
                            display_content = if stripped.trim().is_empty() {
                                state_md
                            } else {
                                stripped
                            };
                        }
                        if is_silent_reply(&display_content) {
                            is_silent = true;
                            display_content =
                                "（已完成巡检，当前无新增阻塞或待办，保持静默。）".to_string();
                        }
                    }
                    let saved = if let Ok(conn) = ctx.db.lock() {
                        if let Ok(Some(updated)) = db::update_chat_message(
                            &conn,
                            &reply_id,
                            &display_content,
                            &status,
                            &linked_task_ids,
                            &tool_logs,
                        ) {
                            let _ = ctx.app.emit("chat-message-updated", &updated);
                            Some(updated)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if status == "done" && !is_silent && needs_human_attention(&display_content) {
                        if let (Some(gid), Ok(conn)) = (&state_goal_id, ctx.db.lock()) {
                            let _ =
                                crate::goal_engine::policy::decision(&conn, gid, &display_content);
                        }
                        let sink = AppSink {
                            app: ctx.app.clone(),
                        };
                        sink.notify(
                            &format!("群聊「{}」需要你确认", ctx.group.name),
                            &format!("{} 请求你介入决策或确认关键信息", employee.name),
                        );
                    }
                    (status, linked_task_ids, saved, is_silent)
                }
                Err(err) => {
                    let err_content = format!("执行失败：{err}");
                    if let Ok(conn) = ctx.db.lock() {
                        if let Ok(Some(updated)) = db::update_chat_message(
                            &conn,
                            &reply_id,
                            &err_content,
                            "failed",
                            &[],
                            &[],
                        ) {
                            let _ = ctx.app.emit("chat-message-updated", &updated);
                        }
                    }
                    ("failed".to_string(), Vec::new(), None, false)
                }
            };

            if final_status == "cancelled" {
                break;
            }

            // 若当前回复成功、非静默且未超最大接力跳数，解析其中的 @同事 并追加到协同队列
            if final_status == "done" && !silent && turn.hop < policy.max_hops {
                if let Some(ref msg) = finished_msg {
                    let next_targets = extract_a2a_handoff_targets(
                        &msg.content,
                        &employee.id,
                        &group_members,
                        &visited_edges,
                    );
                    for next_emp in next_targets {
                        visited_edges.insert((employee.id.clone(), next_emp.id.clone()));
                        queue.push_back(RelayTurn {
                            employee: next_emp,
                            hop: turn.hop + 1,
                            trigger_msg: msg.clone(),
                        });
                    }
                }
            }

            // Only acknowledge after the final successful hand-off persisted.
            if final_status == "done"
                && finished_msg.is_some()
                && queue.is_empty()
                && ctx.user_message.sender_id == "goal_event_wakeup"
            {
                if let Ok(conn) = ctx.db.lock() {
                    let _=conn.execute("UPDATE goal_events SET handled=1,handled_at=?1 WHERE lease_message=?2 AND handled=0",rusqlite::params![db::now_string(),ctx.user_message.id]);
                }
            }
            if queue.is_empty() {
                continue;
            }

            let skipped_names: Vec<String> = queue
                .iter()
                .map(|t| format!("{}（@{}）", t.employee.name, t.employee.handle))
                .collect();

            if final_status == "failed" {
                emit_system_notice(
                    &ctx,
                    format!(
                        "由于 {} 执行失败，已自动暂停后续接力（未触发：{}）。",
                        employee.name,
                        skipped_names.join("、")
                    ),
                    linked_ids,
                );
                break;
            }

            if let Err(reason) =
                wait_upstream_tasks_for_relay(&ctx, &linked_ids, &relay_cancel).await
            {
                if !relay_cancel.is_cancelled() {
                    emit_system_notice(
                        &ctx,
                        format!(
                            "{reason}，已暂停后续接力（未触发：{}）。",
                            skipped_names.join("、")
                        ),
                        linked_ids,
                    );
                }
                break;
            }
        }
    });
}

/// 触发一次长期目标的定时站会 / 巡检心跳，唤醒负责人并启动 A2A 协同接力
pub fn trigger_goal_heartbeat(
    app: &AppHandle,
    db: &Arc<Mutex<Connection>>,
    cfg: &Arc<RwLock<ConfigBundle>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    goal_id: &str,
    manual: bool,
) -> Result<ChatMessage, String> {
    let now = db::now_string();
    let today = db::today_date_string();
    let (group, targets, kickoff_msg, max_hops) = {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        let goal =
            db::get_goal(&conn, goal_id)?.ok_or_else(|| format!("未找到长期目标: {goal_id}"))?;
        crate::goal_engine::policy::active(&conn, goal_id)?;
        let next_at = db::compute_next_run(&goal.schedule_kind, &goal.schedule_value)?;

        // 无论后续是否因预算耗尽跳过，定时触发时都必须推进下次心跳时间，防止调度器每分钟空转
        if !manual {
            db::mark_goal_heartbeat(&conn, &goal.id, &now, &next_at)?;
        }

        // Check before posting a kickoff or resetting a manual heartbeat.
        check_goal_relay(&goal, &today)?;

        let group = db::get_chat_group(&conn, &goal.group_id)?
            .ok_or_else(|| format!("长期目标绑定的群组不存在: {}", goal.group_id))?;
        let all_emps = db::list_employees(&conn, true)?;
        let member_set: HashSet<&str> = group.member_ids.iter().map(String::as_str).collect();
        let members: Vec<DigitalEmployee> = all_emps
            .into_iter()
            .filter(|e| member_set.is_empty() || member_set.contains(e.id.as_str()))
            .collect();
        if members.is_empty() {
            return Err("目标所属群组暂无已启用的数字员工".to_string());
        }

        let eff_work_dir = goal
            .work_dir
            .as_deref()
            .or(group.default_work_dir.as_deref());
        let milestones = db::list_goal_milestones(&conn, &goal.id).unwrap_or_default();
        let stage_owner_id = milestones
            .iter()
            .find(|m| m.status == "blocked")
            .or_else(|| milestones.iter().find(|m| m.status == "in_progress"))
            .and_then(|m| m.owner_employee_id.as_deref());
        let owner = stage_owner_id
            .and_then(|sid| members.iter().find(|e| e.id == sid))
            .or_else(|| members.iter().find(|e| e.id == goal.owner_employee_id))
            .cloned()
            .unwrap_or_else(|| members[0].clone());
        let milestones_md = if milestones.is_empty() {
            "（尚未拆解阶段里程碑，可调用 `upsert_goal_milestones` 建立里程碑清单）".to_string()
        } else {
            milestones
                .iter()
                .map(|m| {
                    let verify = m
                        .verify_cmd
                        .as_deref()
                        .map(|c| format!(" | verify: `{c}`"))
                        .unwrap_or_default();
                    format!(
                        "- [{}] M{}. {} (ID: `{}`){}",
                        m.status, m.seq, m.title, m.id, verify
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let recent_tasks_md = {
            let goal_tasks = db::list_tasks_by_goal(&conn, &goal.id, 30).unwrap_or_default();
            if !goal_tasks.is_empty() {
                goal_tasks
                    .iter()
                    .map(|t| {
                        let ms = t
                            .milestone_id
                            .as_deref()
                            .map(|mid| format!(" [M:{}]", short_id(mid)))
                            .unwrap_or_default();
                        format!("- [{}] {}{} (ID: `{}`)", t.status, t.title, ms, t.id)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                let page = db::search_tasks(&conn, None, None, eff_work_dir, 8, 0).ok();
                match page {
                    Some(p) if !p.items.is_empty() => p
                        .items
                        .iter()
                        .map(|t| format!("- [{}] {} (ID: `{}`)", t.status, t.title, t.id))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => "（暂无关联后台任务）".to_string(),
                }
            }
        };

        let state_preview = if goal.current_state.trim().is_empty() {
            "（尚未记录基线进展，请本次站会梳理现状并输出 `[[GOAL_STATE]]` 区块）".to_string()
        } else {
            let clipped: String = goal.current_state.chars().take(2000).collect();
            clipped
        };

        let mode_label = if manual {
            "手动发起站会"
        } else {
            "每日自动巡检"
        };
        let phase_guidance = match goal.planning_phase.as_str() {
            "planning" => "请执行以下规划动作（先规划后执行，等待人工审批）。先核对资料、权限和成功标准，说明未知条件、预计用量、阶段负责人和独立审核人。没有可靠口径或权限时调用 request_goal_decision。\n1. 调研代码库、文档与现有上下文，设计清晰的阶段里程碑（每个里程碑包含验收标准与可选自动验收命令 `verify_cmd`）；\n2. 调用 `upsert_goal_milestones` 写入里程碑清单，并将 `planning_phase` 同步更新为 `awaiting_approval`；\n3. 在未获人工批准前，暂不派发重度写入或高风险后台任务；请在回复中用 `[[NEED_HUMAN]]` 简要呈现计划摘要，等待用户在目标看板点击「批准计划」；\n4. 在回复末尾用 `[[GOAL_STATE]]...[[/GOAL_STATE]]` 更新目标状态。",
            "verifying" => "请执行以下整体验收动作：\n1. 全部阶段里程碑已完成，请调用 `get_goal_board` 对照目标总验收标准核验最终交付物与测试结果；\n2. 若发现遗漏请补充任务或里程碑；若全部达标，输出完整交付总结并标记 `[[NEED_HUMAN]]` 请用户在目标看板确认整体验收完成；\n3. 在回复末尾用 `[[GOAL_STATE]]...[[/GOAL_STATE]]` 更新验收结论。",
            _ => "请执行以下动作：\n1. 可先调用 `get_goal_board` 核查目标看板；若尚未拆解阶段里程碑，调用 `upsert_goal_milestones` 建立或更新里程碑；\n2. 检查已生成的阶段工作单，不得重复派工。出现新证据时可以用 upsert_goal_milestones 的 revision_reason 说明原因，只调整尚未开工阶段的顺序或授权负责人。仅在有新证据或缺项时调用 `create_subtask` 并绑定 `goal_id` / `milestone_id`，必要时直接 `dispatch_task` 或 `@对方handle` 移交同事；\n3. 在回复末尾用 `[[GOAL_STATE]]...[[/GOAL_STATE]]` 更新目标最新状态；\n4. 若一切正常且无新动作，直接回复 `[[SILENT]]`。",
        };
        let content = format!(
            "📌 **长期目标{mode_label}：{title}**（ID: `{gid}` | 阶段：`{phase}`）\n\n@{handle} 请作为本次站会牵头人，结合当前进展、里程碑与关联任务状态开展巡检：\n\n**目标说明**\n{desc}\n\n**阶段里程碑**\n{milestones_md}\n\n**当前状态看板**\n{state_preview}\n\n**关联后台任务**\n{recent_tasks_md}\n\n{phase_guidance}",
            title = goal.title,
            gid = goal.id,
            phase = goal.planning_phase,
            handle = owner.handle,
            desc = if goal.description.trim().is_empty() {
                "（无补充说明）"
            } else {
                goal.description.trim()
            },
        );

        let kickoff = ChatMessage {
            topic_id: db::chat_topics::for_goal(&conn, &goal)?,
            id: uuid::Uuid::new_v4().to_string(),
            group_id: group.id.clone(),
            sender_type: "system".to_string(),
            sender_id: "goal_heartbeat".to_string(),
            content,
            mentions: vec![owner.id.clone()],
            reply_to_id: None,
            linked_task_ids: Vec::new(),
            tool_calls_log: Vec::new(),
            attachments: Vec::new(),
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        db::insert_chat_message(&conn, &kickoff)?;
        if manual {
            let _ = db::mark_goal_heartbeat(&conn, &goal.id, &now, &next_at);
        }
        (
            group,
            vec![owner],
            kickoff,
            goal.max_hops.clamp(0, 8) as usize,
        )
    };

    let _ = app.emit("chat-message-created", &kickoff_msg);
    let _ = app.emit("goals-changed", json!({ "goalId": goal_id }));

    spawn_group_relay(RelayContext {
        app: app.clone(),
        db: db.clone(),
        cfg: cfg.clone(),
        running: running.clone(),
        group,
        user_message: kickoff_msg.clone(),
        targets,
        a2a: Some(A2aPolicy {
            goal_id: Some(goal_id.to_string()),
            max_hops,
        }),
    });

    Ok(kickoff_msg)
}

fn routine_handoff_pending(
    conn: &Connection,
    goal: &db::Goal,
    events: &[db::GoalEvent],
) -> Result<bool, String> {
    if goal.total_token_budget.is_none()
        || goal.planning_phase != "executing"
        || !events.iter().all(|e| {
            matches!(
                e.event_type.as_str(),
                "milestone_verified" | "task_done" | "milestone_review_requested"
            )
        })
    {
        return Ok(false);
    }
    conn.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE goal_id=?1 AND auto_run=1 AND status IN ('todo','running'))",[&goal.id],|r|r.get(0)).map_err(|e|e.to_string())
}

pub const GOAL_EVENT_WAKEUP_COOLDOWN_SECS: i64 = 60;

/// 由 `goal_events` 触发的长期目标事件驱动即时唤醒（带 60s 冷却防风暴 + 预算硬熔断）
pub fn trigger_goal_event_wakeup(
    app: &AppHandle,
    db: &Arc<Mutex<Connection>>,
    cfg: &Arc<RwLock<ConfigBundle>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    goal_id: &str,
) -> Result<Option<ChatMessage>, String> {
    let now = db::now_string();
    let today = db::today_date_string();
    let (group, targets, kickoff_msg, max_hops) = {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        let Some(goal) = db::get_goal(&conn, goal_id)? else {
            return Ok(None);
        };
        if goal.status != "active" || goal.planning_phase == "awaiting_approval" {
            return Ok(None);
        }
        let pending_events = db::list_unhandled_goal_events(&conn, Some(&goal.id), 20)?;
        if pending_events.is_empty() {
            return Ok(None);
        }
        // A normal handoff is already scheduled locally. Keep events for
        // the next check without racing the queued task with a second model call.
        if routine_handoff_pending(&conn, &goal, &pending_events)? {
            return Ok(None);
        }
        if db::is_goal_event_wakeup_cooling_down(
            goal.last_event_wakeup_at.as_deref(),
            &now,
            GOAL_EVENT_WAKEUP_COOLDOWN_SECS,
        ) {
            return Ok(None);
        }

        let event_ids: Vec<String> = pending_events.iter().map(|e| e.id.clone()).collect();
        if goal.turn_limit_reached(&today) {
            return Err("今日自主协作轮次预算已用完，跳过事件唤醒".to_string());
        }
        if db::is_goal_token_budget_exceeded(&goal, &today) {
            return Err(goal.budget_notice().into());
        }

        let group = db::get_chat_group(&conn, &goal.group_id)?
            .ok_or_else(|| format!("长期目标绑定的群组不存在: {}", goal.group_id))?;
        let all_emps = db::list_employees(&conn, true)?;
        let member_set: HashSet<&str> = group.member_ids.iter().map(String::as_str).collect();
        let members: Vec<DigitalEmployee> = all_emps
            .into_iter()
            .filter(|e| member_set.is_empty() || member_set.contains(e.id.as_str()))
            .collect();
        if members.is_empty() {
            return Err("目标所属群组暂无已启用的数字员工".to_string());
        }
        let milestones = db::list_goal_milestones(&conn, &goal.id).unwrap_or_default();
        let stage_owner_id = milestones
            .iter()
            .find(|m| m.status == "blocked")
            .or_else(|| milestones.iter().find(|m| m.status == "in_progress"))
            .and_then(|m| m.owner_employee_id.as_deref());
        let owner = stage_owner_id
            .and_then(|sid| members.iter().find(|e| e.id == sid))
            .or_else(|| members.iter().find(|e| e.id == goal.owner_employee_id))
            .cloned()
            .unwrap_or_else(|| members[0].clone());

        let milestones_md = if milestones.is_empty() {
            "（暂无里程碑）".to_string()
        } else {
            milestones
                .iter()
                .map(|m| {
                    let blocked = m
                        .blocked_reason
                        .as_deref()
                        .map(|r| format!(" | 阻塞: {}", clip_single_line(r, 80)))
                        .unwrap_or_default();
                    format!(
                        "- [{}] M{}. {} (ID: `{}`){}",
                        m.status, m.seq, m.title, m.id, blocked
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let goal_tasks = db::list_tasks_by_goal(&conn, &goal.id, 30).unwrap_or_default();
        let recent_tasks_md = if goal_tasks.is_empty() {
            "（暂无绑定任务）".to_string()
        } else {
            goal_tasks
                .iter()
                .map(|t| {
                    let ms = t
                        .milestone_id
                        .as_deref()
                        .map(|mid| format!(" [M:{}]", short_id(mid)))
                        .unwrap_or_default();
                    format!("- [{}] {}{} (ID: `{}`)", t.status, t.title, ms, t.id)
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let events_md = pending_events
            .iter()
            .map(|ev| {
                let task_tag = ev
                    .source_task_id
                    .as_deref()
                    .map(|tid| format!(" [任务 {}]", short_id(tid)))
                    .unwrap_or_default();
                let detail = serde_json::from_str::<Value>(&ev.payload_json)
                    .ok()
                    .and_then(|v| {
                        v.get("title")
                            .or_else(|| v.get("detail"))
                            .or_else(|| v.get("reason"))
                            .or_else(|| v.get("question"))
                            .and_then(Value::as_str)
                            .map(|s| format!("：{}", clip_single_line(s, 100)))
                    })
                    .unwrap_or_default();
                format!("- `{}`{}{}", ev.event_type, task_tag, detail)
            })
            .collect::<Vec<_>>()
            .join("\n");
        let needs_human_escalation = pending_events.iter().any(|ev| {
            ev.event_type == "goal_stalled"
                && serde_json::from_str::<Value>(&ev.payload_json)
                    .ok()
                    .and_then(|v| v.get("escalateHuman").and_then(Value::as_bool))
                    .unwrap_or(false)
        });
        let escalation_note = if needs_human_escalation {
            "\n\n⚠️ **连续停滞升级提醒**：该长期目标已连续超过停滞阈值且仍无有效推进。请立即排查阻塞点；若确实缺少外部信息、权限或需人工拍板，请务必在回复中标记 `[[NEED_HUMAN]]` 并清晰列出需用户决策的具体事项。"
        } else {
            ""
        };

        let content = format!(
            "⚡ **长期目标事件驱动唤醒：{title}**（ID: `{gid}` | 阶段：`{phase}`）\n\n@{handle} 目标关联任务或里程碑状态发生变更，请及时推进下一步：\n\n**最新事件**\n{events_md}\n\n**阶段里程碑**\n{milestones_md}\n\n**关联后台任务**\n{recent_tasks_md}\n\n请根据事件采取行动：\n1. 若前置任务已完成且下一任务尚未派发，可调用 `create_subtask` / `dispatch_task` 或 `@同事` 推进；\n2. 若任务失败、里程碑验收未通过或触发人工澄清/返工上限，请分析根因并决定修复、拆分或标记 `[[NEED_HUMAN]]`；\n3. 回复末尾请用 `[[GOAL_STATE]]...[[/GOAL_STATE]]` 刷新目标最新进展；如无需立即动作请回复 `[[SILENT]]`。{escalation_note}",
            title = goal.title,
            gid = goal.id,
            phase = goal.planning_phase,
            handle = owner.handle,
        );

        let kickoff = ChatMessage {
            topic_id: db::chat_topics::for_goal(&conn, &goal)?,
            id: uuid::Uuid::new_v4().to_string(),
            group_id: group.id.clone(),
            sender_type: "system".to_string(),
            sender_id: "goal_event_wakeup".to_string(),
            content,
            mentions: vec![owner.id.clone()],
            reply_to_id: None,
            linked_task_ids: Vec::new(),
            tool_calls_log: Vec::new(),
            attachments: Vec::new(),
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        db::insert_chat_message(&tx, &kickoff)?;
        db::mark_goal_event_wakeup(&tx, &goal.id, &kickoff.created_at)?;
        for id in event_ids {
            tx.execute("UPDATE goal_events SET lease_message=?1,lease_until=datetime('now','localtime','+30 minutes') WHERE id=?2 AND handled=0",rusqlite::params![kickoff.id,id]).map_err(|e|e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        (
            group,
            vec![owner],
            kickoff,
            goal.max_hops.clamp(0, 8) as usize,
        )
    };

    let _ = app.emit("chat-message-created", &kickoff_msg);
    let _ = app.emit("goals-changed", json!({ "goalId": goal_id }));

    spawn_group_relay(RelayContext {
        app: app.clone(),
        db: db.clone(),
        cfg: cfg.clone(),
        running: running.clone(),
        group,
        user_message: kickoff_msg.clone(),
        targets,
        a2a: Some(A2aPolicy {
            goal_id: Some(goal_id.to_string()),
            max_hops,
        }),
    });

    Ok(Some(kickoff_msg))
}

/// 用户退回修改长期目标执行计划时，在群聊中向牵头人发送修订反馈并触发一轮重新规划
pub fn trigger_goal_plan_revision(
    app: &AppHandle,
    db: &Arc<Mutex<Connection>>,
    cfg: &Arc<RwLock<ConfigBundle>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    goal_id: &str,
    feedback: &str,
) -> Result<ChatMessage, String> {
    let now = db::now_string();
    let trimmed_feedback = feedback.trim();
    let (group, targets, kickoff_msg, max_hops) = {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        let goal =
            db::get_goal(&conn, goal_id)?.ok_or_else(|| format!("未找到长期目标: {goal_id}"))?;
        let group = db::get_chat_group(&conn, &goal.group_id)?
            .ok_or_else(|| format!("长期目标绑定的群组不存在: {}", goal.group_id))?;
        let all_emps = db::list_employees(&conn, true)?;
        let member_set: HashSet<&str> = group.member_ids.iter().map(String::as_str).collect();
        let members: Vec<DigitalEmployee> = all_emps
            .into_iter()
            .filter(|e| member_set.is_empty() || member_set.contains(e.id.as_str()))
            .collect();
        if members.is_empty() {
            return Err("目标所属群组暂无已启用的数字员工".to_string());
        }
        let owner = members
            .iter()
            .find(|e| e.id == goal.owner_employee_id)
            .cloned()
            .unwrap_or_else(|| members[0].clone());

        let content = format!(
            "📝 **长期目标计划修订请求：{title}**（ID: `{gid}`）\n\n@{handle} 用户对当前里程碑计划提出了修改意见，请据此调整规划并重新提交审批：\n\n> {fb}\n\n请调用 `upsert_goal_milestones` 更新里程碑清单并将 `planning_phase` 设为 `awaiting_approval`，同时在回复末尾用 `[[GOAL_STATE]]...[[/GOAL_STATE]]` 刷新进展摘要。",
            title = goal.title,
            gid = goal.id,
            handle = owner.handle,
            fb = if trimmed_feedback.is_empty() {
                "请细化里程碑拆分与验收标准"
            } else {
                trimmed_feedback
            },
        );
        let kickoff = ChatMessage {
            topic_id: db::chat_topics::for_goal(&conn, &goal)?,
            id: uuid::Uuid::new_v4().to_string(),
            group_id: group.id.clone(),
            sender_type: "system".to_string(),
            sender_id: "goal_plan_revision".to_string(),
            content,
            mentions: vec![owner.id.clone()],
            reply_to_id: None,
            linked_task_ids: Vec::new(),
            tool_calls_log: Vec::new(),
            attachments: Vec::new(),
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        db::insert_chat_message(&conn, &kickoff)?;
        (
            group,
            vec![owner],
            kickoff,
            goal.max_hops.clamp(0, 8) as usize,
        )
    };

    let _ = app.emit("chat-message-created", &kickoff_msg);
    let _ = app.emit("goals-changed", json!({ "goalId": goal_id }));

    spawn_group_relay(RelayContext {
        app: app.clone(),
        db: db.clone(),
        cfg: cfg.clone(),
        running: running.clone(),
        group,
        user_message: kickoff_msg.clone(),
        targets,
        a2a: Some(A2aPolicy {
            goal_id: Some(goal_id.to_string()),
            max_hops,
        }),
    });

    Ok(kickoff_msg)
}

const CLOUD_TOOL_MAX_ROUNDS: usize = 8;
const CLOUD_TOOL_RESULT_MAX_CHARS: usize = 16_000;
const CLOUD_TASK_WAIT_MAX_SECS: u64 = 180;
const CLOUD_OLD_TOOL_COMPACT_CHARS: usize = 1000;

/// 压缩历史轮次中体积过大的 `role: "tool"` 返回结果，
/// 仅保留最近 `keep_tail` 条消息的完整内容，显著降低多轮对话的 Token 膨胀。
pub(crate) fn compact_old_tool_messages(messages: &mut [Value], keep_tail: usize) {
    if messages.len() <= keep_tail + 2 {
        return;
    }
    let cutoff = messages.len().saturating_sub(keep_tail);
    for msg in messages.iter_mut().take(cutoff).skip(2) {
        let is_tool = msg.get("role").and_then(Value::as_str) == Some("tool");
        if !is_tool {
            continue;
        }
        let Some(content) = msg.get("content").and_then(Value::as_str) else {
            continue;
        };
        if content.chars().count() <= CLOUD_OLD_TOOL_COMPACT_CHARS {
            continue;
        }
        let head: String = content.chars().take(480).collect();
        let compact = format!(
            "{head}\n…（历史工具输出已压缩，原长 {} 字符）",
            content.chars().count()
        );
        if let Some(obj) = msg.as_object_mut() {
            obj.insert("content".to_string(), json!(compact));
        }
    }
}

fn task_status_label(status: &str) -> &'static str {
    match status {
        "todo" => "待执行",
        "running" => "执行中",
        "waiting_review" => "待审核",
        "done" => "已完成",
        "failed" => "执行失败",
        "closed" => "已关闭",
        _ => "未知状态",
    }
}

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn clip_single_line(text: &str, max_chars: usize) -> String {
    let single = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let count = single.chars().count();
    if count <= max_chars {
        single
    } else {
        let head: String = single.chars().take(max_chars).collect();
        format!("{head}…")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChatProgressChunk {
    pub line: String,
    pub phase: &'static str,
    pub kind: &'static str,
    pub status: &'static str,
    pub step_id: Option<String>,
    pub detail: Option<String>,
    pub progress: Option<u8>,
}

fn emit_progress_chunk(app: &AppHandle, group_id: &str, reply_id: &str, chunk: &ChatProgressChunk) {
    let mut payload = json!({
        "groupId": group_id,
        "messageId": reply_id,
        "line": chunk.line,
        "phase": chunk.phase,
        "kind": chunk.kind,
        "status": chunk.status,
    });
    if let Some(obj) = payload.as_object_mut() {
        if let Some(ref sid) = chunk.step_id {
            obj.insert("stepId".to_string(), json!(sid));
        }
        if let Some(detail) = chunk.detail.as_deref().filter(|s| !s.trim().is_empty()) {
            obj.insert("detail".to_string(), json!(detail));
        }
        if let Some(pct) = chunk.progress {
            obj.insert("progress".to_string(), json!(pct.min(100)));
        }
    }
    let _ = app.emit("chat-message-chunk", payload);
}

/// 清理终端命令中的 Shell 外壳包装（如 Windows PowerShell / cmd / bash -lc），提炼可读的中文意图与精简命令
pub(crate) fn simplify_shell_command(raw: &str) -> (String, String) {
    let mut cmd = raw.trim().to_string();
    // 去掉首尾包裹引号
    if cmd.len() >= 2
        && ((cmd.starts_with('"') && cmd.ends_with('"'))
            || (cmd.starts_with('\'') && cmd.ends_with('\'')))
    {
        cmd = cmd[1..cmd.len() - 1].to_string();
    }
    cmd = cmd.replace("\\\"", "\"").replace("\\\\", "\\");

    let lower = cmd.to_ascii_lowercase();
    for marker in [
        " -command ",
        " -c ",
        " -lc ",
        " /c ",
        " /k ",
        " -encodedcommand ",
    ] {
        if let Some(idx) = lower.find(marker) {
            let inner = cmd[idx + marker.len()..].trim();
            let unwrapped = inner.trim_matches(|c| c == '\'' || c == '"').trim();
            if !unwrapped.is_empty() {
                cmd = unwrapped.to_string();
                break;
            }
        }
    }

    let clean_detail = clip_single_line(&cmd, 140);
    let lower_clean = clean_detail.to_ascii_lowercase();

    let intent = if lower_clean.contains("chat_context.md") {
        "读取群聊上下文".to_string()
    } else if lower_clean.contains("reply.md") {
        "写入最终回复文件".to_string()
    } else if lower_clean.contains("memory.md") {
        "读取或更新项目记忆".to_string()
    } else if lower_clean.contains("curl ")
        || lower_clean.contains("invoke-restmethod")
        || lower_clean.contains("invoke-webrequest")
        || lower_clean.contains("wget ")
        || lower_clean.contains("wttr.in")
        || lower_clean.contains("http://")
        || lower_clean.contains("https://")
    {
        "发起网络请求获取信息".to_string()
    } else if lower_clean.starts_with("git ") || lower_clean.contains(" git ") {
        "执行 Git 仓库操作".to_string()
    } else if lower_clean.contains("cargo test")
        || lower_clean.contains("npm test")
        || lower_clean.contains("vitest")
        || lower_clean.contains("pytest")
        || lower_clean.contains("jest")
    {
        "运行自动化测试".to_string()
    } else if lower_clean.contains("cargo build")
        || lower_clean.contains("cargo check")
        || lower_clean.contains("npm run build")
        || lower_clean.contains("tsc")
        || lower_clean.contains("vite build")
    {
        "执行编译与类型检查".to_string()
    } else if lower_clean.starts_with("get-content")
        || lower_clean.starts_with("cat ")
        || lower_clean.starts_with("head ")
        || lower_clean.starts_with("tail ")
        || lower_clean.starts_with("sed ")
    {
        "读取本地文件内容".to_string()
    } else if lower_clean.starts_with("get-childitem")
        || lower_clean.starts_with("ls ")
        || lower_clean == "ls"
        || lower_clean.starts_with("dir ")
        || lower_clean.starts_with("rg ")
        || lower_clean.starts_with("grep ")
        || lower_clean.starts_with("find ")
    {
        "检索目录与文件内容".to_string()
    } else {
        format!("执行命令：{}", clip_single_line(&clean_detail, 46))
    };

    (intent, clean_detail)
}

/// 将 Cloud LLM 发起的 MCP 工具调用格式化为易读的中文进度描述（隐藏原始 JSON 参数）
pub(crate) fn friendly_mcp_tool_call(tool_name: &str, args: &Value) -> (String, Option<String>) {
    match tool_name {
        "search_workspace_docs" => {
            let q = args
                .get("query")
                .and_then(Value::as_str)
                .map(|s| clip_single_line(s, 30))
                .unwrap_or_default();
            if q.is_empty() {
                ("检索工作区知识库文档".to_string(), None)
            } else {
                (format!("检索知识库：「{q}」"), None)
            }
        }
        "list_workspace_docs" => ("列出工作区知识库文档".to_string(), None),
        "read_workspace_doc" => {
            let target = args
                .get("rel_path")
                .or_else(|| args.get("doc_id"))
                .and_then(Value::as_str)
                .map(|s| clip_single_line(s, 40));
            ("读取知识库文档".to_string(), target)
        }
        "write_workspace_doc" => {
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(|s| clip_single_line(s, 32))
                .unwrap_or_default();
            if title.is_empty() {
                ("写入知识库文档".to_string(), None)
            } else {
                (format!("写入文档：「{title}」"), None)
            }
        }
        "create_subtask" => {
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(|s| clip_single_line(s, 36))
                .unwrap_or_default();
            let wd = args
                .get("work_dir")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!("工作目录：{s}"));
            if title.is_empty() {
                ("创建子任务".to_string(), wd)
            } else {
                (format!("创建子任务：「{title}」"), wd)
            }
        }
        "dispatch_task" => {
            let tid = args
                .get("task_id")
                .and_then(Value::as_str)
                .map(short_id)
                .unwrap_or_default();
            let tool = args
                .get("tool_key")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());
            let title = if tid.is_empty() {
                "派发后台任务执行".to_string()
            } else {
                format!("派发任务 ({tid}) 执行")
            };
            (title, tool.map(|t| format!("执行工具：{t}")))
        }
        "get_task_result" => {
            let tid = args
                .get("task_id")
                .and_then(Value::as_str)
                .map(short_id)
                .unwrap_or_default();
            if tid.is_empty() {
                ("获取任务执行结果".to_string(), None)
            } else {
                (format!("读取任务 ({tid}) 执行结果"), None)
            }
        }
        "list_tasks" | "list_pending_tasks" => ("查询任务列表".to_string(), None),
        "import_workspace_docs" => ("批量导入文档至知识库".to_string(), None),
        "post_task_review_note" => ("提交任务代码审查意见".to_string(), None),
        "reject_and_requeue_task" => {
            let tid = args
                .get("task_id")
                .and_then(Value::as_str)
                .map(short_id)
                .unwrap_or_default();
            let auto = args
                .get("auto_dispatch")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let title = if tid.is_empty() {
                "打回任务并安排返工".to_string()
            } else {
                format!("打回任务 ({tid}) 并安排返工")
            };
            (
                title,
                Some(if auto {
                    "自动派发修复".to_string()
                } else {
                    "入队等待调度".to_string()
                }),
            )
        }
        "update_project_memory" => ("更新项目长期记忆（MEMORY.md）".to_string(), None),
        "get_goal_board" => ("读取长期目标结构化看板".to_string(), None),
        "upsert_goal_milestones" => {
            let count = args
                .get("milestones")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            let detail = if count > 0 {
                Some(format!("共 {count} 个里程碑"))
            } else {
                None
            };
            ("更新长期目标里程碑".to_string(), detail)
        }
        "resolve_milestone_review" => {
            let approved = args
                .get("approved")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            (
                "提交里程碑语义验收结论".to_string(),
                Some(if approved {
                    "验收通过".to_string()
                } else {
                    "驳回返工".to_string()
                }),
            )
        }
        "compile_goal_report" => ("汇编长期目标最终交付报告".to_string(), None),
        "get_app_appearance" => ("读取当前应用外观主题设置".to_string(), None),
        "update_app_appearance" => {
            let skin = args
                .get("skin")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let clear_bg = args
                .get("clear_wallpaper")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let detail = match (skin, clear_bg) {
                (Some(s), true) => Some(format!("皮肤：{s} · 清除背景图")),
                (Some(s), false) => Some(format!("皮肤：{s}")),
                (None, true) => Some("清除自定义背景图".to_string()),
                (None, false) => None,
            };
            ("更新 WorkSinan 外观主题".to_string(), detail)
        }
        _ => (format!("调用工具：{tool_name}"), None),
    }
}

/// 将 CLI（Codex / Claude Code / Antigravity / 纯文本）的实时 stdout/stderr 行解析为人类可读的结构化进度事件。
/// 返回 `None` 表示属于无需在气泡中刷屏的噪声行（但完整内容仍写入 `run.log`）。
pub(crate) fn format_cli_stream_chunk(
    raw_line: &str,
    is_stderr: bool,
) -> Option<ChatProgressChunk> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() {
        return None;
    }

    if !is_stderr && trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            // 1. Codex CLI (`--json`) 事件流
            if let Some(ev_type) = v.get("type").and_then(Value::as_str) {
                match ev_type {
                    "thread.started" => {
                        return Some(ChatProgressChunk {
                            line: "已建立会话环境，准备读取上下文".to_string(),
                            phase: "init",
                            kind: "status",
                            status: "done",
                            step_id: Some("codex:thread".to_string()),
                            detail: None,
                            progress: Some(15),
                        });
                    }
                    "turn.started" => {
                        return Some(ChatProgressChunk {
                            line: "正在理解需求并规划执行步骤…".to_string(),
                            phase: "thinking",
                            kind: "thinking",
                            status: "running",
                            step_id: Some("codex:turn".to_string()),
                            detail: None,
                            progress: Some(25),
                        });
                    }
                    "turn.completed" => {
                        return Some(ChatProgressChunk {
                            line: "执行步骤已完成，正在整理最终回复…".to_string(),
                            phase: "finishing",
                            kind: "status",
                            status: "done",
                            step_id: Some("codex:turn".to_string()),
                            detail: None,
                            progress: Some(92),
                        });
                    }
                    "turn.failed" | "error" => {
                        let msg = v
                            .pointer("/error/message")
                            .or_else(|| v.get("message"))
                            .and_then(Value::as_str)
                            .map(|s| clip_single_line(s, 90))
                            .unwrap_or_else(|| "执行过程发生错误".to_string());
                        return Some(ChatProgressChunk {
                            line: format!("执行异常：{msg}"),
                            phase: "executing",
                            kind: "error",
                            status: "error",
                            step_id: Some("codex:error".to_string()),
                            detail: None,
                            progress: None,
                        });
                    }
                    "item.started" | "item.updated" | "item.completed" => {
                        let item = v.get("item")?;
                        let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                        let item_id = item
                            .get("id")
                            .and_then(Value::as_str)
                            .map(|id| format!("codex:{id}"));
                        let is_completed = ev_type == "item.completed";
                        match item_type {
                            "agent_message" => {
                                let text = item
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .map(|s| clip_single_line(s, 96))
                                    .unwrap_or_default();
                                if text.is_empty() {
                                    return None;
                                }
                                return Some(ChatProgressChunk {
                                    line: text,
                                    phase: "thinking",
                                    kind: "message",
                                    status: if is_completed { "done" } else { "running" },
                                    step_id: item_id,
                                    detail: None,
                                    progress: None,
                                });
                            }
                            "reasoning" => {
                                let text = item
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .map(|s| clip_single_line(s, 86))
                                    .unwrap_or_default();
                                let label = if text.is_empty() {
                                    "正在深度推理分析…".to_string()
                                } else {
                                    text
                                };
                                return Some(ChatProgressChunk {
                                    line: label,
                                    phase: "thinking",
                                    kind: "thinking",
                                    status: if is_completed { "done" } else { "running" },
                                    step_id: item_id,
                                    detail: None,
                                    progress: None,
                                });
                            }
                            "command_execution" => {
                                let raw_cmd =
                                    item.get("command").and_then(Value::as_str).unwrap_or("");
                                let (intent, clean_detail) = simplify_shell_command(raw_cmd);
                                let exit_code = item.get("exit_code").and_then(Value::as_i64);
                                let failed =
                                    is_completed && exit_code.is_some_and(|code| code != 0);
                                let status = if !is_completed {
                                    "running"
                                } else if failed {
                                    "error"
                                } else {
                                    "done"
                                };
                                let line = if !is_completed {
                                    format!("正在{intent}…")
                                } else if failed {
                                    format!("{intent}失败（退出码 {}）", exit_code.unwrap_or(-1))
                                } else {
                                    format!("已完成：{intent}")
                                };
                                return Some(ChatProgressChunk {
                                    line,
                                    phase: "executing",
                                    kind: "command",
                                    status,
                                    step_id: item_id,
                                    detail: if clean_detail.is_empty() {
                                        None
                                    } else {
                                        Some(clean_detail)
                                    },
                                    progress: None,
                                });
                            }
                            "mcp_tool_call" => {
                                let tool = item
                                    .get("tool")
                                    .or_else(|| item.get("name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("MCP 工具");
                                let failed = is_completed
                                    && item.get("status").and_then(Value::as_str) == Some("failed");
                                let status = if !is_completed {
                                    "running"
                                } else if failed {
                                    "error"
                                } else {
                                    "done"
                                };
                                let line = if !is_completed {
                                    format!("正在调用工具：{tool}…")
                                } else if failed {
                                    format!("工具调用失败：{tool}")
                                } else {
                                    format!("已完成工具调用：{tool}")
                                };
                                return Some(ChatProgressChunk {
                                    line,
                                    phase: "executing",
                                    kind: "tool",
                                    status,
                                    step_id: item_id,
                                    detail: None,
                                    progress: None,
                                });
                            }
                            "web_search" => {
                                let q = item
                                    .get("query")
                                    .and_then(Value::as_str)
                                    .map(|s| clip_single_line(s, 48))
                                    .unwrap_or_default();
                                let line = if q.is_empty() {
                                    if is_completed {
                                        "已完成联网检索".to_string()
                                    } else {
                                        "正在联网检索信息…".to_string()
                                    }
                                } else if is_completed {
                                    format!("已完成联网检索：「{q}」")
                                } else {
                                    format!("正在联网检索：「{q}」")
                                };
                                return Some(ChatProgressChunk {
                                    line,
                                    phase: "executing",
                                    kind: "search",
                                    status: if is_completed { "done" } else { "running" },
                                    step_id: item_id,
                                    detail: None,
                                    progress: None,
                                });
                            }
                            "file_change" => {
                                let count = item
                                    .get("changes")
                                    .and_then(Value::as_array)
                                    .map(|arr| arr.len())
                                    .unwrap_or(0);
                                let line = if count > 0 {
                                    format!("已更新 {count} 个本地文件")
                                } else if is_completed {
                                    "已完成本地文件修改".to_string()
                                } else {
                                    "正在修改本地文件…".to_string()
                                };
                                return Some(ChatProgressChunk {
                                    line,
                                    phase: "executing",
                                    kind: "file",
                                    status: if is_completed { "done" } else { "running" },
                                    step_id: item_id,
                                    detail: None,
                                    progress: None,
                                });
                            }
                            "todo_list" => {
                                return Some(ChatProgressChunk {
                                    line: "已更新任务执行计划".to_string(),
                                    phase: "thinking",
                                    kind: "status",
                                    status: "done",
                                    step_id: item_id,
                                    detail: None,
                                    progress: None,
                                });
                            }
                            _ => return None,
                        }
                    }
                    // 2. Claude Code (`--output-format stream-json`) 事件流
                    "system" => {
                        if v.get("subtype").and_then(Value::as_str) == Some("init") {
                            return Some(ChatProgressChunk {
                                line: "已初始化运行环境".to_string(),
                                phase: "init",
                                kind: "status",
                                status: "done",
                                step_id: Some("claude:init".to_string()),
                                detail: None,
                                progress: Some(15),
                            });
                        }
                        return None;
                    }
                    "assistant" => {
                        if let Some(parts) = v.pointer("/message/content").and_then(Value::as_array)
                        {
                            for part in parts {
                                let ptype = part.get("type").and_then(Value::as_str).unwrap_or("");
                                match ptype {
                                    "tool_use" => {
                                        let name = part
                                            .get("name")
                                            .and_then(Value::as_str)
                                            .unwrap_or("工具");
                                        let tid = part
                                            .get("id")
                                            .and_then(Value::as_str)
                                            .map(|id| format!("claude:{id}"));
                                        let detail = part
                                            .pointer("/input/command")
                                            .or_else(|| part.pointer("/input/file_path"))
                                            .or_else(|| part.pointer("/input/pattern"))
                                            .or_else(|| part.pointer("/input/query"))
                                            .and_then(Value::as_str)
                                            .map(|s| clip_single_line(s, 100));
                                        return Some(ChatProgressChunk {
                                            line: format!("正在调用工具：{name}…"),
                                            phase: "executing",
                                            kind: if name.eq_ignore_ascii_case("bash") {
                                                "command"
                                            } else {
                                                "tool"
                                            },
                                            status: "running",
                                            step_id: tid,
                                            detail,
                                            progress: None,
                                        });
                                    }
                                    "thinking" => {
                                        let text = part
                                            .get("thinking")
                                            .and_then(Value::as_str)
                                            .map(|s| clip_single_line(s, 84))
                                            .unwrap_or_else(|| "正在分析思考…".to_string());
                                        return Some(ChatProgressChunk {
                                            line: text,
                                            phase: "thinking",
                                            kind: "thinking",
                                            status: "done",
                                            step_id: None,
                                            detail: None,
                                            progress: None,
                                        });
                                    }
                                    "text" => {
                                        let text = part
                                            .get("text")
                                            .and_then(Value::as_str)
                                            .map(|s| clip_single_line(s, 96))
                                            .unwrap_or_default();
                                        if !text.is_empty() {
                                            return Some(ChatProgressChunk {
                                                line: text,
                                                phase: "finishing",
                                                kind: "message",
                                                status: "done",
                                                step_id: None,
                                                detail: None,
                                                progress: None,
                                            });
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        return None;
                    }
                    "user" => {
                        if let Some(parts) = v.pointer("/message/content").and_then(Value::as_array)
                        {
                            for part in parts {
                                if part.get("type").and_then(Value::as_str) == Some("tool_result") {
                                    let is_err = part
                                        .get("is_error")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false);
                                    let tid = part
                                        .get("tool_use_id")
                                        .and_then(Value::as_str)
                                        .map(|id| format!("claude:{id}"));
                                    return Some(ChatProgressChunk {
                                        line: if is_err {
                                            "工具执行返回异常".to_string()
                                        } else {
                                            "工具执行完成".to_string()
                                        },
                                        phase: "executing",
                                        kind: "tool",
                                        status: if is_err { "error" } else { "done" },
                                        step_id: tid,
                                        detail: None,
                                        progress: None,
                                    });
                                }
                            }
                        }
                        return None;
                    }
                    "result" => {
                        if v.get("is_error").and_then(Value::as_bool) == Some(true) {
                            let msg = v
                                .get("result")
                                .and_then(Value::as_str)
                                .map(|s| clip_single_line(s, 90))
                                .unwrap_or_else(|| "执行过程发生错误".to_string());
                            return Some(ChatProgressChunk {
                                line: format!("执行异常：{msg}"),
                                phase: "executing",
                                kind: "error",
                                status: "error",
                                step_id: Some("claude:result".to_string()),
                                detail: None,
                                progress: None,
                            });
                        }
                        return Some(ChatProgressChunk {
                            line: "执行完成，正在整理最终回复…".to_string(),
                            phase: "finishing",
                            kind: "status",
                            status: "done",
                            step_id: Some("claude:result".to_string()),
                            detail: None,
                            progress: Some(94),
                        });
                    }
                    _ => return None,
                }
            }

            // 3. Antigravity (`agy` stream-json) 事件流
            if let Some(ev) = v.get("event").and_then(Value::as_str) {
                match ev {
                    "step_update" => {
                        if v.pointer("/step_update/text_delta")
                            .and_then(Value::as_str)
                            .is_some()
                        {
                            return Some(ChatProgressChunk {
                                line: "正在生成回复内容…".to_string(),
                                phase: "finishing",
                                kind: "message",
                                status: "running",
                                step_id: Some("agy:stream".to_string()),
                                detail: None,
                                progress: Some(85),
                            });
                        }
                        if let Some(tool_name) = v
                            .pointer("/step_update/tool_name")
                            .or_else(|| v.pointer("/step_update/tool"))
                            .and_then(Value::as_str)
                        {
                            return Some(ChatProgressChunk {
                                line: format!("正在调用工具：{tool_name}…"),
                                phase: "executing",
                                kind: "tool",
                                status: "running",
                                step_id: Some(format!("agy:tool:{tool_name}")),
                                detail: None,
                                progress: None,
                            });
                        }
                        return None;
                    }
                    "result" => {
                        return Some(ChatProgressChunk {
                            line: "执行完成，正在整理最终回复…".to_string(),
                            phase: "finishing",
                            kind: "status",
                            status: "done",
                            step_id: Some("agy:stream".to_string()),
                            detail: None,
                            progress: Some(94),
                        });
                    }
                    _ => return None,
                }
            }

            // 未识别的 JSON 结构直接忽略，避免把原始 JSON 暴露到群聊界面
            return None;
        }
    }

    // 4. 普通文本或 stderr 输出
    let cleaned = clip_single_line(trimmed, 100);
    if cleaned.is_empty() {
        return None;
    }
    if is_stderr {
        let lower = cleaned.to_ascii_lowercase();
        let is_err = lower.contains("error") || lower.contains("failed") || lower.contains("panic");
        return Some(ChatProgressChunk {
            line: cleaned,
            phase: "executing",
            kind: if is_err { "error" } else { "status" },
            status: if is_err { "error" } else { "done" },
            step_id: None,
            detail: None,
            progress: None,
        });
    }

    Some(ChatProgressChunk {
        line: cleaned,
        phase: "executing",
        kind: "status",
        status: "done",
        step_id: None,
        detail: None,
        progress: None,
    })
}

/// 将原始 MCP 工具输出提炼为人类可读的简短中文摘要，避免原始 JSON 直接展示在群聊气泡中
pub(crate) fn summarize_tool_call_output(
    tool_name: &str,
    raw_output: &str,
    is_err: bool,
) -> String {
    if is_err {
        let msg = clip_single_line(raw_output, 72);
        return if msg.is_empty() {
            "执行失败".to_string()
        } else {
            format!("失败：{msg}")
        };
    }

    if let Ok(v) = serde_json::from_str::<Value>(raw_output) {
        match tool_name {
            "search_workspace_docs" => {
                let total = v.get("total").and_then(Value::as_u64).unwrap_or(0);
                let query = v.get("query").and_then(Value::as_str).unwrap_or("");
                if total == 0 {
                    return if query.is_empty() {
                        "未命中相关文档".to_string()
                    } else {
                        format!("检索「{}」未命中文档", clip_single_line(query, 24))
                    };
                }
                return format!("检索命中 {total} 篇文档");
            }
            "list_workspace_docs" => {
                let total = v.get("total").and_then(Value::as_u64).unwrap_or(0);
                return format!("共列出 {total} 篇文档");
            }
            "list_pending_tasks" => {
                let count = v.as_array().map(|a| a.len()).unwrap_or(0);
                return format!("待处理任务 {count} 条");
            }
            "list_tasks" => {
                let total = v.get("total").and_then(Value::as_u64).unwrap_or(0);
                return format!("匹配任务 {total} 条");
            }
            "create_subtask" => {
                let tid = v.get("taskId").and_then(Value::as_str).unwrap_or("");
                let title = v.get("title").and_then(Value::as_str).unwrap_or("");
                if !title.is_empty() && !tid.is_empty() {
                    return format!(
                        "已建单「{}」({})",
                        clip_single_line(title, 26),
                        short_id(tid)
                    );
                }
                if !tid.is_empty() {
                    return format!("已创建任务 ({})", short_id(tid));
                }
            }
            "dispatch_task" => {
                let status = v.get("status").and_then(Value::as_str).unwrap_or("running");
                let tool_key = v
                    .get("toolKey")
                    .or_else(|| v.get("assignedTool"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let label = task_status_label(status);
                if !tool_key.is_empty() {
                    return format!("已派发 {tool_key} · {label}");
                }
                return format!("已派发 · {label}");
            }
            "get_task_result" => {
                let status = v.get("status").and_then(Value::as_str).unwrap_or("");
                let tool_key = v.get("assignedTool").and_then(Value::as_str).unwrap_or("");
                let artifact_cnt = v
                    .get("artifacts")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .unwrap_or(0);
                let label = task_status_label(status);
                let mut parts = vec![format!("状态：{label}")];
                if !tool_key.is_empty() {
                    parts.push(tool_key.to_string());
                }
                if artifact_cnt > 0 {
                    parts.push(format!("产物 {artifact_cnt} 份"));
                }
                return parts.join(" · ");
            }
            "write_workspace_doc" => {
                let title = v.get("title").and_then(Value::as_str).unwrap_or("");
                if !title.is_empty() {
                    return format!("已写入文档「{}」", clip_single_line(title, 28));
                }
            }
            "import_workspace_docs" => {
                let imported = v.get("importedCount").and_then(Value::as_u64).unwrap_or(0);
                let skipped = v.get("skippedCount").and_then(Value::as_u64).unwrap_or(0);
                return format!("导入 {imported} 篇，跳过 {skipped} 项");
            }
            "post_task_review_note" => {
                let escalated = v
                    .get("escalatedToHuman")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if escalated {
                    let count = v.get("reworkCount").and_then(Value::as_i64).unwrap_or(0);
                    let max = v.get("maxReworks").and_then(Value::as_i64).unwrap_or(0);
                    return format!("已达返工上限 ({count}/{max})，升级人工复核");
                }
                let decision = v.get("decision").and_then(Value::as_str).unwrap_or("");
                let desc = match decision {
                    "approve" => "审查通过",
                    "reject" => {
                        let count = v.get("reworkCount").and_then(Value::as_i64).unwrap_or(0);
                        let max = v.get("maxReworks").and_then(Value::as_i64).unwrap_or(0);
                        if max > 0 {
                            return format!("第 {count}/{max} 次打回返工");
                        }
                        "审查打回"
                    }
                    _ => "已写审查备注",
                };
                return desc.to_string();
            }
            "reject_and_requeue_task" => {
                let escalated = v
                    .get("escalatedToHuman")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let count = v.get("reworkCount").and_then(Value::as_i64).unwrap_or(0);
                let max = v.get("maxReworks").and_then(Value::as_i64).unwrap_or(0);
                if escalated {
                    return format!("已达返工上限 ({count}/{max})，升级人工复核");
                }
                let dispatched = v
                    .get("dispatched")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let suffix = if dispatched {
                    "已立即派发修复"
                } else {
                    "已入队等待返工"
                };
                return format!("第 {count}/{max} 次打回返工（{suffix}）");
            }
            "update_project_memory" => {
                return "已更新项目长期记忆".to_string();
            }
            "get_goal_board" => {
                let ms_total = v
                    .pointer("/milestoneSummary/total")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let ms_done = v
                    .pointer("/milestoneSummary/completed")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let task_total = v
                    .pointer("/taskSummary/total")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                return format!("里程碑 {ms_done}/{ms_total} · 绑定任务 {task_total} 条");
            }
            "upsert_goal_milestones" => {
                let total = v.get("total").and_then(Value::as_u64).unwrap_or(0);
                return format!("已更新 {total} 个目标里程碑");
            }
            "resolve_milestone_review" => {
                let approved = v.get("approved").and_then(Value::as_bool).unwrap_or(false);
                let title = v.get("title").and_then(Value::as_str).unwrap_or("里程碑");
                return if approved {
                    format!("已通过「{title}」语义验收并冻结基线")
                } else {
                    format!("已驳回「{title}」并通知阶段负责人返工")
                };
            }
            "compile_goal_report" => {
                let path = v
                    .get("reportPath")
                    .and_then(Value::as_str)
                    .unwrap_or("FINAL_REPORT.md");
                return format!("已生成最终交付报告：{path}");
            }
            "get_app_appearance" => {
                let skin = v.get("skinName").and_then(Value::as_str).unwrap_or("");
                let has_wp = v
                    .pointer("/appearance/hasWallpaper")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let wp_label = if has_wp {
                    "有背景图"
                } else {
                    "无背景图"
                };
                if !skin.is_empty() {
                    return format!("当前主题：{skin}（{wp_label}）");
                }
                return "已读取当前外观配置".to_string();
            }
            "update_app_appearance" => {
                let skin = v.get("skinName").and_then(Value::as_str).unwrap_or("");
                let cleared = v
                    .get("clearWallpaper")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !skin.is_empty() && cleared {
                    return format!("已切换至「{skin}」并清除背景图");
                }
                if !skin.is_empty() {
                    return format!("已切换主题为「{skin}」");
                }
                if cleared {
                    return "已清除自定义背景图".to_string();
                }
                return "已更新外观主题".to_string();
            }
            _ => {}
        }
    }

    let fallback = clip_single_line(raw_output, 60);
    if fallback.is_empty() {
        "执行成功".to_string()
    } else {
        fallback
    }
}

/// 当云端模型未能生成最终文本时，基于关联任务的真实状态、RESULT.md 与日志构建结构化兜底回复
pub(crate) fn build_cloud_fallback_reply(
    conn: &Connection,
    workspace_root: &Path,
    discovered_task_ids: &[String],
    tool_logs: &[ChatToolCallLog],
) -> String {
    let mut sections: Vec<String> = Vec::new();

    if !discovered_task_ids.is_empty() {
        let mut task_blocks = Vec::new();
        for tid in discovered_task_ids {
            let Ok(Some(task)) = db::get_task(conn, tid) else {
                continue;
            };
            let status_zh = task_status_label(&task.status);
            let tool_part = task
                .assigned_tool
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|t| format!(" · 工具 `{t}`"))
                .unwrap_or_default();
            let mut block = format!(
                "### 任务「{}」（`{}`）\n- 当前状态：**{}**（进度 {}%）{}",
                task.title,
                short_id(&task.id),
                status_zh,
                task.progress,
                tool_part
            );

            if let Ok(result_md) = runner::read_artifact(workspace_root, &task, "RESULT.md") {
                let trimmed = result_md.trim();
                if !trimmed.is_empty() {
                    let excerpt: String = trimmed.chars().take(1200).collect();
                    block.push_str(&format!("\n\n**执行结果摘要：**\n\n{excerpt}"));
                }
            } else {
                let log = runner::read_task_log(workspace_root, &task);
                let tail: Vec<&str> = log
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .rev()
                    .take(8)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                if !tail.is_empty() {
                    block.push_str(&format!(
                        "\n\n**最近运行日志：**\n```text\n{}\n```",
                        tail.join("\n")
                    ));
                }
            }

            if task.status == "running" {
                block.push_str("\n\n> 该任务仍在后台执行中，可点击下方关联任务前往「任务工作台」查看实时日志与最终产物。");
            }
            task_blocks.push(block);
        }
        if !task_blocks.is_empty() {
            sections.push(task_blocks.join("\n\n"));
        }
    }

    if sections.is_empty() {
        let steps: Vec<String> = tool_logs
            .iter()
            .map(|log| format!("- `{}`：{}", log.tool, log.summary))
            .collect();
        if steps.is_empty() {
            return "本次执行已完成，但未产生正文输出，请查看运行日志。".to_string();
        }
        sections.push(format!("已执行以下操作：\n{}", steps.join("\n")));
    }

    sections.join("\n\n")
}

/// 温和等待单个异步派发的本地任务完成（最多 `CLOUD_TASK_WAIT_MAX_SECS` 秒，支持即时手动中止）。
/// 返回 `Ok(true)` 表示任务已进入终态（非 running/todo）；`Ok(false)` 表示超时仍在运行；`Err(())` 表示用户手动中止。
#[allow(clippy::too_many_arguments)]
async fn wait_single_task_completion(
    app: AppHandle,
    db: Arc<Mutex<Connection>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    group_id: String,
    reply_id: String,
    running_key: String,
    cancel: Arc<tokio::sync::watch::Sender<bool>>,
    relay_cancel: Arc<RelayCancel>,
    log_path: PathBuf,
    task_id: String,
) -> Result<bool, ()> {
    let started = Instant::now();
    let short = short_id(&task_id);
    for elapsed in 1..=CLOUD_TASK_WAIT_MAX_SECS {
        if runner::is_aborted(&running, &running_key) || relay_cancel.is_cancelled() {
            return Err(());
        }

        let task_snapshot = db
            .lock()
            .ok()
            .and_then(|conn| db::get_task(&conn, &task_id).ok().flatten());
        let is_still_active = task_snapshot
            .as_ref()
            .map(|t| matches!(t.status.as_str(), "running" | "todo"))
            .unwrap_or(false);
        if !is_still_active {
            let done_line = format!(
                "后台任务 {short} 执行已结束（耗时 {}s），正在整理结果…",
                started.elapsed().as_secs()
            );
            runner::append_log(&log_path, &done_line);
            emit_progress_chunk(
                &app,
                &group_id,
                &reply_id,
                &ChatProgressChunk {
                    line: done_line,
                    phase: "finishing",
                    kind: "task",
                    status: "done",
                    step_id: Some(format!("task:{task_id}")),
                    detail: None,
                    progress: Some(88),
                },
            );
            return Ok(true);
        }

        if elapsed == 1 || elapsed.is_multiple_of(3) {
            let (status_zh, progress, title) = task_snapshot
                .as_ref()
                .map(|t| {
                    (
                        task_status_label(&t.status),
                        t.progress,
                        clip_single_line(&t.title, 32),
                    )
                })
                .unwrap_or(("执行中", 0, String::new()));
            let line = if title.is_empty() {
                format!(
                    "后台任务 {short} {status_zh} · {progress}%（{}s）",
                    started.elapsed().as_secs()
                )
            } else {
                format!(
                    "后台任务「{title}」{status_zh} · {progress}%（{}s）",
                    started.elapsed().as_secs()
                )
            };
            runner::append_log(&log_path, &line);
            let mapped_pct = (35u16 + (progress.clamp(0, 100) as u16) * 50 / 100).min(88) as u8;
            emit_progress_chunk(
                &app,
                &group_id,
                &reply_id,
                &ChatProgressChunk {
                    line,
                    phase: "executing",
                    kind: "task",
                    status: "running",
                    step_id: Some(format!("task:{task_id}")),
                    detail: Some(format!("任务 ID：{short} · 当前进度 {progress}%")),
                    progress: Some(mapped_pct),
                },
            );
        }

        tokio::select! {
            _ = runner::wait_cancel(&cancel) => return Err(()),
            _ = relay_cancel.wait() => return Err(()),
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }

    let is_still_active = db
        .lock()
        .ok()
        .and_then(|conn| db::get_task(&conn, &task_id).ok().flatten())
        .map(|t| matches!(t.status.as_str(), "running" | "todo"))
        .unwrap_or(false);
    Ok(!is_still_active)
}

/// 并发等待同一轮内派发的多个后台任务完成，并返回与输入严格对应的完成状态（支持任一中止信号立即全量退出）。
#[allow(clippy::too_many_arguments)]
async fn wait_tasks_concurrently(
    ctx: &RelayContext,
    reply_id: &str,
    running_key: &str,
    cancel: &Arc<tokio::sync::watch::Sender<bool>>,
    relay_cancel: &Arc<RelayCancel>,
    log_path: &Path,
    pending: Vec<(usize, String)>,
) -> Result<Vec<(usize, String, bool)>, ()> {
    if pending.is_empty() {
        return Ok(Vec::new());
    }
    let mut join_set = tokio::task::JoinSet::new();
    for (entry_idx, tid) in pending {
        let app = ctx.app.clone();
        let db = ctx.db.clone();
        let running = ctx.running.clone();
        let group_id = ctx.group.id.clone();
        let reply_id = reply_id.to_string();
        let running_key = running_key.to_string();
        let cancel = cancel.clone();
        let relay_cancel = relay_cancel.clone();
        let log_path = log_path.to_path_buf();
        join_set.spawn(async move {
            let done = wait_single_task_completion(
                app,
                db,
                running,
                group_id,
                reply_id,
                running_key,
                cancel,
                relay_cancel,
                log_path,
                tid.clone(),
            )
            .await;
            (entry_idx, tid, done)
        });
    }

    let mut outcomes = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok((entry_idx, tid, Ok(done))) => outcomes.push((entry_idx, tid, done)),
            Ok((_, _, Err(()))) | Err(_) => {
                join_set.abort_all();
                return Err(());
            }
        }
    }
    outcomes.sort_by_key(|(entry_idx, _, _)| *entry_idx);
    Ok(outcomes)
}

/// 等待跨群或外部任务释放工作目录互斥锁或并发位（最多持续至 `deadline`，支持即时中止）。
/// 返回 `Ok(true)` 表示至少有一个延后任务已具备派发条件；`Ok(false)` 表示等待超时；`Err(())` 表示已中止。
#[allow(clippy::too_many_arguments)]
async fn wait_for_dispatch_slot(
    ctx: &RelayContext,
    reply_id: &str,
    running_key: &str,
    cancel: &Arc<tokio::sync::watch::Sender<bool>>,
    relay_cancel: &Arc<RelayCancel>,
    log_path: &Path,
    max_concurrency: usize,
    deferred_work_dirs: &[Option<String>],
    deadline: Instant,
) -> Result<bool, ()> {
    let started = Instant::now();
    let mut tick: u64 = 0;
    loop {
        if runner::is_aborted(&ctx.running, running_key) || relay_cancel.is_cancelled() {
            return Err(());
        }
        let slot_ready = ctx
            .running
            .lock()
            .map(|map| {
                deferred_work_dirs
                    .iter()
                    .any(|wd| can_dispatch_work_dir_now(&map, max_concurrency, wd.as_deref()))
            })
            .unwrap_or(false);
        if slot_ready {
            if tick > 0 {
                let ready_line = format!(
                    "目录或并发槽位已释放（等待 {}s），正在自动补发任务…",
                    started.elapsed().as_secs()
                );
                runner::append_log(log_path, &ready_line);
                emit_progress_chunk(
                    &ctx.app,
                    &ctx.group.id,
                    reply_id,
                    &ChatProgressChunk {
                        line: ready_line,
                        phase: "executing",
                        kind: "status",
                        status: "done",
                        step_id: Some("cloud:slot-wait".to_string()),
                        detail: None,
                        progress: None,
                    },
                );
            }
            return Ok(true);
        }
        if Instant::now() >= deadline {
            let timeout_line =
                "等待其他任务释放目录或并发位超时，将向模型反馈当前冲突状态。".to_string();
            runner::append_log(log_path, &timeout_line);
            emit_progress_chunk(
                &ctx.app,
                &ctx.group.id,
                reply_id,
                &ChatProgressChunk {
                    line: timeout_line,
                    phase: "waiting",
                    kind: "error",
                    status: "error",
                    step_id: Some("cloud:slot-wait".to_string()),
                    detail: None,
                    progress: None,
                },
            );
            return Ok(false);
        }
        if tick.is_multiple_of(5) {
            let wait_line = format!(
                "工作目录或并发槽位正被其他任务占用，排队等待释放（已等待 {}s）…",
                started.elapsed().as_secs()
            );
            runner::append_log(log_path, &wait_line);
            emit_progress_chunk(
                &ctx.app,
                &ctx.group.id,
                reply_id,
                &ChatProgressChunk {
                    line: wait_line,
                    phase: "waiting",
                    kind: "status",
                    status: "running",
                    step_id: Some("cloud:slot-wait".to_string()),
                    detail: None,
                    progress: None,
                },
            );
        }
        tick += 1;
        tokio::select! {
            _ = runner::wait_cancel(cancel) => return Err(()),
            _ = relay_cancel.wait() => return Err(()),
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}

struct RunningSlotGuard {
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    key: String,
}

impl Drop for RunningSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.running.lock() {
            map.remove(&self.key);
        }
    }
}

fn scoped_tool(name: &str, goal: Option<&str>) -> bool {
    mcp::scope::is_document(name)
        || matches!(name, "create_subtask" | "get_task_result" | "dispatch_task")
        || (goal.is_some() && matches!(name, "get_goal_board" | "request_goal_decision"))
}

fn visible_task(c: &Connection, msg: &ChatMessage, id: &str) -> bool {
    if !db::chat_topics::partitioned(c) {
        return true;
    }
    db::get_task(c, id).ok().flatten().is_some_and(|t| {
        t.source_group_id.as_ref() == Some(&msg.group_id)
            && t.topic_id == msg.topic_id
            && t.project_id
                == db::chat_topics::source(c, &msg.group_id, msg.topic_id.as_deref())
                    .ok()
                    .flatten()
                    .map(|topic| topic.project_id)
    })
}

async fn run_cloud_llm_reply(
    ctx: &RelayContext,
    employee: &DigitalEmployee,
    trigger_msg: &ChatMessage,
    reply_id: &str,
    a2a_hop: usize,
    active_goal_id: Option<&str>,
    relay_cancel: &Arc<RelayCancel>,
) -> Result<(String, Vec<String>, Vec<ChatToolCallLog>, String), String> {
    // 必须在任何异步调用前登记占位，防止在 try_embed_query 等窗口期点中止时查不到记录
    let running_key = format!("{RUNNING_KEY_PREFIX}{reply_id}");
    let proc_entry = RunningProc::new(0, "cloud_llm".to_string(), runner::RunKind::Mcp);
    let cancel = proc_entry.cancel.clone();
    if let Ok(mut map) = ctx.running.lock() {
        map.insert(running_key.clone(), proc_entry);
    }
    let _slot_guard = RunningSlotGuard {
        running: ctx.running.clone(),
        key: running_key.clone(),
    };
    let is_cancelled =
        || runner::is_aborted(&ctx.running, &running_key) || relay_cancel.is_cancelled();

    let bundle = ctx
        .cfg
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();
    let llm_cfg = cloud_llm::load_config(&bundle.workspace_root);
    let host = config::sanitize_mcp_host(&bundle.tools.mcp_server.host);
    let mcp_url = format!("http://{}:{}/mcp", host, bundle.tools.mcp_server.port);

    let out_dir = chat_run_dir(&bundle.workspace_root, &ctx.group.id, reply_id);
    let _ = fs::create_dir_all(&out_dir);
    let log_path = out_dir.join("run.log");

    if is_cancelled() {
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            Vec::new(),
            "cancelled".to_string(),
        ));
    }

    let scoped = ctx
        .db
        .lock()
        .map(|c| db::chat_topics::partitioned(&c))
        .unwrap_or(true);
    let query_embedding = if !scoped
        && a2a_hop == 0
        && bundle.tools.scheduler.auto_context_limit > 0
    {
        tokio::select! {
            _ = runner::wait_cancel(&cancel) => None,
            _ = relay_cancel.wait() => None,
            res = crate::advisor::try_embed_query(&bundle.workspace_root, trigger_msg.content.trim()) => res,
        }
    } else {
        None
    };
    if is_cancelled() {
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            Vec::new(),
            "cancelled".to_string(),
        ));
    }

    let (context_md, system_prompt, project) = {
        let conn = ctx.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let history_limit = ctx.group.context_message_limit.clamp(1, 100);
        db::chat_topics::source(&conn, &ctx.group.id, trigger_msg.topic_id.as_deref())?;
        let history = db::list_topic_messages(
            &conn,
            &ctx.group.id,
            trigger_msg.topic_id.as_deref(),
            history_limit,
        )?;
        let clean_history: Vec<ChatMessage> =
            history.into_iter().filter(|m| m.id != reply_id).collect();
        let all_emps = db::list_employees(&conn, false)?;
        let map: HashMap<String, DigitalEmployee> =
            all_emps.into_iter().map(|e| (e.id.clone(), e)).collect();
        let eff_dir = ctx
            .group
            .default_work_dir
            .as_deref()
            .or(employee.default_work_dir.as_deref());
        let md = build_chat_context_md_for_hop(
            &conn,
            &bundle.workspace_root,
            &mcp_url,
            &ctx.group,
            employee,
            trigger_msg,
            &clean_history,
            &map,
            eff_dir,
            bundle.tools.scheduler.auto_context_limit,
            query_embedding
                .as_ref()
                .map(|(m, v)| (m.as_str(), v.as_slice())),
            a2a_hop,
        );
        let base_persona = if employee.persona_prompt.trim().is_empty() {
            format!("{} ({})", employee.name, employee.role)
        } else {
            employee.persona_prompt.clone()
        };
        let sys = format!(
            "{base_persona}\n\n你已具备 WorkSinan 工具调用能力。请遵守以下执行与回复规范：\n\
             1. 需要操作本地代码/仓库/终端或执行工程任务时，先调用 `create_subtask`（填写准确 `work_dir` 与清晰任务描述），再调用 `dispatch_task` 派发执行；系统会自动短暂等待短任务跑完并返回结果。\n\
             2. 当用户在一条消息里布置了多个相互独立的任务时，可以在同一轮批量调用多个 `create_subtask`，并在下一轮同时调用多个 `dispatch_task`；系统会自动并行执行无目录冲突的任务、对同目录任务自动安全排程，并严格按调用顺序返回结果。\n\
             3. 严禁对同一个正在运行中的任务重复调用 `dispatch_task`，也不要反复空转轮询 `get_task_result`。\n\
             4. 最终回复必须直接呈现真实执行结果，且若包含多个任务，请严格按照用户布置任务的先后顺序逐项编号汇总：\n\
                - 若任务已完成（`done` / `waiting_review`）：明确给出执行结论、关键输出（如 `resultMarkdown`、拉取的提交/分支状态、修改文件、测试结果等）及任务 ID。\n\
                - 若任务失败（`failed`）：直接说明失败原因（基于 `recentLog` 或错误信息）和排查建议。\n\
                - 若任务仍在后台运行（`running`）：明确告知任务已成功派发、当前进度、执行工具与任务 ID，并提示可到任务工作台查看实时进展。"
        );
        let project =
            db::chat_topics::source(&conn, &ctx.group.id, trigger_msg.topic_id.as_deref())?
                .map(|t| t.project_id);
        (md, sys, project)
    };

    let mut openai_tools =
        mcp::openai_tool_definitions(&employee.permission_level, &employee.allowed_mcp_tools);
    if scoped {
        openai_tools.retain(|def| {
            def.pointer("/function/name")
                .and_then(Value::as_str)
                .is_some_and(|name| scoped_tool(name, active_goal_id))
        });
    }
    let mcp_shared = Arc::new(McpShared {
        db: ctx.db.clone(),
        cfg: ctx.cfg.clone(),
        running: ctx.running.clone(),
        sink: Arc::new(AppSink {
            app: ctx.app.clone(),
        }),
    });

    runner::append_log(
        &log_path,
        &format!(
            "========== {} | Cloud LLM: {} | 员工: {} (@{}) | 可用工具: {} 个 ==========",
            db::now_string(),
            llm_cfg.model,
            employee.name,
            employee.handle,
            openai_tools.len()
        ),
    );

    let mut image_urls: Vec<String> = Vec::new();
    for att in trigger_msg
        .attachments
        .iter()
        .filter(|a| a.kind == "image")
        .take(6)
    {
        if let Ok(data_url) = crate::attachments::read_attachment(&bundle.workspace_root, att) {
            if data_url.starts_with("data:image/") {
                image_urls.push(data_url);
            }
        }
    }
    let has_multimodal_images = !image_urls.is_empty();
    let user_msg_json = if has_multimodal_images {
        let mut parts = vec![json!({ "type": "text", "text": context_md })];
        for url in image_urls {
            parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
        }
        json!({ "role": "user", "content": parts })
    } else {
        json!({ "role": "user", "content": context_md })
    };

    let mut messages = vec![
        json!({ "role": "system", "content": system_prompt }),
        user_msg_json,
    ];
    let mut total_input_tokens: i64 = 0;
    let mut total_output_tokens: i64 = 0;
    let mut total_tokens: i64 = 0;
    let mut llm_requests: i64 = 0;
    let mut tool_logs: Vec<ChatToolCallLog> = Vec::new();
    let mut discovered_task_ids: Vec<String> = Vec::new();
    let mut waited_task_ids: HashSet<String> = HashSet::new();
    let mut final_reply = String::new();
    let mut cancelled = false;

    for round in 1..=CLOUD_TOOL_MAX_ROUNDS {
        if is_cancelled() {
            cancelled = true;
            break;
        }

        let status_line = if round == 1 {
            format!("正在分析需求并规划执行步骤（{}）…", llm_cfg.model)
        } else {
            format!("第 {round} 轮思考：正在汇总工具结果…")
        };
        runner::append_log(&log_path, &status_line);
        emit_progress_chunk(
            &ctx.app,
            &ctx.group.id,
            reply_id,
            &ChatProgressChunk {
                line: status_line,
                phase: if round == 1 { "thinking" } else { "finishing" },
                kind: "thinking",
                status: "running",
                step_id: Some(format!("cloud:round:{round}")),
                detail: None,
                progress: Some(if round == 1 {
                    22
                } else {
                    (45 + round * 8).min(86) as u8
                }),
            },
        );

        if round > 1 {
            compact_old_tool_messages(&mut messages, 4);
        }

        let step_result = tokio::select! {
            _ = runner::wait_cancel(&cancel) => {
                cancelled = true;
                break;
            }
            _ = relay_cancel.wait() => {
                cancelled = true;
                break;
            }
            res = cloud_llm::chat_step_with_tools(&llm_cfg, &messages, &openai_tools) => res,
        };
        if is_cancelled() {
            cancelled = true;
            break;
        }
        let step = match step_result {
            Ok(step) => step,
            Err(err)
                if round == 1
                    && has_multimodal_images
                    && (err.contains("HTTP 400") || err.contains("HTTP 422")) =>
            {
                let note =
                    "[Cloud LLM] 当前云端模型不支持图片多模态输入，已自动降级为纯文本上下文重试…";
                runner::append_log(&log_path, note);
                let _ = ctx.app.emit(
                    "chat-message-chunk",
                    json!({ "groupId": ctx.group.id, "messageId": reply_id, "line": note }),
                );
                messages[1] = json!({
                    "role": "user",
                    "content": format!("{context_md}\n\n> 注：当前云端模型不支持直接识图，图片附件已保存为本地路径。")
                });
                let retry_res = tokio::select! {
                    _ = runner::wait_cancel(&cancel) => {
                        cancelled = true;
                        break;
                    }
                    _ = relay_cancel.wait() => {
                        cancelled = true;
                        break;
                    }
                    res = cloud_llm::chat_step_with_tools(&llm_cfg, &messages, &openai_tools) => res,
                };
                if is_cancelled() {
                    cancelled = true;
                    break;
                }
                retry_res?
            }
            Err(err) => return Err(err),
        };
        total_input_tokens += step.input_tokens;
        total_output_tokens += step.output_tokens;
        total_tokens += step.total_tokens;
        llm_requests += 1;

        if is_cancelled() {
            cancelled = true;
            break;
        }
        if step.tool_calls.is_empty() {
            final_reply = step.content;
            break;
        }

        messages.push(step.assistant_message);

        struct RoundToolEntry {
            id: String,
            name: String,
            raw_output: String,
            is_err: bool,
        }

        // 阶段 1：立即执行本轮所有工具调用（dispatch_task 不在此处阻塞，便于多任务并发启动）
        let mut round_entries: Vec<RoundToolEntry> = Vec::with_capacity(step.tool_calls.len());
        let mut pending_waits: Vec<(usize, String)> = Vec::new();
        let mut deferred_dispatches: Vec<(usize, Value, Option<String>)> = Vec::new();

        for tc in step.tool_calls {
            if is_cancelled() {
                cancelled = true;
                break;
            }
            let mut args: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
            if !openai_tools.iter().any(|def| {
                def.pointer("/function/name").and_then(Value::as_str) == Some(tc.name.as_str())
            }) {
                return Err("该工具不在当前员工与话题的授权范围内".into());
            }
            if scoped {
                let c = ctx.db.lock().map_err(|_| "数据库不可用".to_string())?;
                db::chat_topics::source(&c, &ctx.group.id, trigger_msg.topic_id.as_deref())?;
                if matches!(tc.name.as_str(), "dispatch_task" | "get_task_result")
                    && !args["task_id"]
                        .as_str()
                        .is_some_and(|id| visible_task(&c, trigger_msg, id))
                {
                    return Err("不可访问当前话题以外的任务".into());
                }
                if tc.name == "create_subtask" {
                    let obj = args.as_object_mut().ok_or("建单参数格式错误")?;
                    for key in [
                        "goal_id",
                        "milestone_id",
                        "work_dir",
                        "project_id",
                        "employee_id",
                        "verify_cmd",
                        "assigned_tool",
                        "auto_approve",
                        "auto_run",
                    ] {
                        obj.remove(key);
                    }
                    if obj
                        .get("depends_on")
                        .and_then(Value::as_array)
                        .is_some_and(|ids| {
                            ids.iter().any(|id| {
                                !id.as_str()
                                    .is_some_and(|tid| visible_task(&c, trigger_msg, tid))
                            })
                        })
                    {
                        return Err("无法引用其他话题的前置任务".into());
                    }
                }
            }
            if let (Some(gid), Some(obj)) = (active_goal_id, args.as_object_mut()) {
                if matches!(
                    tc.name.as_str(),
                    "create_subtask"
                        | "get_goal_board"
                        | "upsert_goal_milestones"
                        | "submit_fact_candidate"
                        | "list_canonical_facts"
                        | "list_conflict_tickets"
                        | "request_goal_decision"
                        | "submit_goal_evidence"
                        | "record_metric_observation"
                ) {
                    obj.insert("goal_id".to_string(), json!(gid));
                }
            }
            if tc.name == "create_subtask" {
                if let Some(obj) = args.as_object_mut() {
                    obj.entry("employee_id".to_string())
                        .or_insert_with(|| json!(employee.id));
                    obj.insert("source_group_id".to_string(), json!(ctx.group.id));
                    obj.insert("source_message_id".to_string(), json!(reply_id));
                    if let Some(gid) = active_goal_id {
                        let missing_ms = obj
                            .get("milestone_id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or_default()
                            .is_empty();
                        if missing_ms {
                            if let Ok(conn) = ctx.db.lock() {
                                if let Ok(ms_list) = db::list_goal_milestones(&conn, gid) {
                                    if let Some(active_ms) = ms_list
                                        .iter()
                                        .find(|m| m.status == "in_progress")
                                        .or_else(|| ms_list.iter().find(|m| m.status == "pending"))
                                    {
                                        obj.insert("milestone_id".to_string(), json!(active_ms.id));
                                    }
                                }
                            }
                        }
                    }
                }
            } else if matches!(
                tc.name.as_str(),
                "post_task_review_note" | "reject_and_requeue_task" | "resolve_milestone_review"
            ) {
                if let Some(obj) = args.as_object_mut() {
                    obj.entry("reviewer_employee_id".to_string())
                        .or_insert_with(|| json!(employee.id));
                    obj.entry("reviewer".to_string())
                        .or_insert_with(|| json!(employee.name));
                }
            }
            let call_line = format!("[工具调用] {}({})", tc.name, tc.arguments);
            runner::append_log(&log_path, &call_line);
            let (friendly_title, friendly_detail) = friendly_mcp_tool_call(&tc.name, &args);
            emit_progress_chunk(
                &ctx.app,
                &ctx.group.id,
                reply_id,
                &ChatProgressChunk {
                    line: format!("正在{friendly_title}…"),
                    phase: "executing",
                    kind: "tool",
                    status: "running",
                    step_id: Some(format!("cloud:tc:{}", tc.id)),
                    detail: friendly_detail,
                    progress: None,
                },
            );

            let (mut raw_output, is_err) = tokio::select! {
                _ = runner::wait_cancel(&cancel) => {
                    cancelled = true;
                    break;
                }
                _ = relay_cancel.wait() => {
                    cancelled = true;
                    break;
                }
                res = mcp::scope::execute(
                    &mcp_shared,
                    project.as_deref(),
                    &tc.name,
                    &args,
                    employee.permission_level == "readonly",
                ) => res,
            };

            if let Ok(parsed_out) = serde_json::from_str::<Value>(&raw_output) {
                if let Some(tid) = parsed_out.get("taskId").and_then(Value::as_str) {
                    if !tid.is_empty() {
                        runner::register_child_task(&ctx.running, &running_key, tid);
                        if !discovered_task_ids.iter().any(|x| x == tid) {
                            discovered_task_ids.push(tid.to_string());
                        }
                    }
                }
            }

            if is_cancelled() {
                cancelled = true;
                break;
            }

            let entry_idx = round_entries.len();
            if !is_err && matches!(tc.name.as_str(), "dispatch_task" | "get_task_result") {
                if let Ok(parsed) = serde_json::from_str::<Value>(&raw_output) {
                    let status = parsed.get("status").and_then(Value::as_str).unwrap_or("");
                    let tid = parsed
                        .get("taskId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if status == "running" && !tid.is_empty() {
                        if waited_task_ids.insert(tid.clone()) {
                            pending_waits.push((entry_idx, tid));
                        } else if let Ok(mut enriched) = serde_json::from_str::<Value>(&raw_output)
                        {
                            if let Some(obj) = enriched.as_object_mut() {
                                obj.insert(
                                    "_note".to_string(),
                                    json!("任务仍在后台持续执行中，请勿重复调用 dispatch_task 或继续轮询 get_task_result，请直接向用户汇报任务已派发、当前状态与任务 ID。"),
                                );
                                raw_output = enriched.to_string();
                            }
                        }
                    }
                }
            } else if is_err
                && tc.name == "dispatch_task"
                && is_retryable_dispatch_conflict(&raw_output)
            {
                // 同目录或并发上限冲突时暂存（含跨群/外部任务占用场景），等待资源释放后自动补发
                let task_wd = args.get("task_id").and_then(Value::as_str).and_then(|tid| {
                    ctx.db
                        .lock()
                        .ok()
                        .and_then(|conn| db::get_task(&conn, tid).ok().flatten())
                        .and_then(|t| t.work_dir)
                });
                deferred_dispatches.push((entry_idx, args, task_wd));
            }

            round_entries.push(RoundToolEntry {
                id: tc.id,
                name: tc.name,
                raw_output,
                is_err,
            });
        }

        if cancelled || is_cancelled() {
            cancelled = true;
            break;
        }

        // 阶段 2：并发等待本轮所有运行中的后台任务完成，并支持跨群/同轮资源释放后自动补发延后的 dispatch_task
        let max_concurrency = bundle.tools.scheduler.max_concurrency.max(1);
        let slot_wait_deadline = Instant::now() + Duration::from_secs(CLOUD_TASK_WAIT_MAX_SECS);
        let max_schedule_waves = deferred_dispatches.len().saturating_add(2).min(10);
        for _wave in 0..max_schedule_waves {
            if pending_waits.is_empty() && deferred_dispatches.is_empty() {
                break;
            }

            let mut can_retry_deferred = false;
            if !pending_waits.is_empty() {
                if pending_waits.len() > 1 {
                    let parallel_line = format!(
                        "[并行编排] 正在并行执行 {} 个后台任务，完成后将按原始顺序汇总…",
                        pending_waits.len()
                    );
                    runner::append_log(&log_path, &parallel_line);
                    let _ = ctx.app.emit(
                        "chat-message-chunk",
                        json!({ "groupId": ctx.group.id, "messageId": reply_id, "line": parallel_line }),
                    );
                }

                let batch = std::mem::take(&mut pending_waits);
                let outcomes = match wait_tasks_concurrently(
                    ctx,
                    reply_id,
                    &running_key,
                    &cancel,
                    relay_cancel,
                    &log_path,
                    batch,
                )
                .await
                {
                    Ok(list) => list,
                    Err(()) => {
                        cancelled = true;
                        break;
                    }
                };

                for (entry_idx, tid, finished) in outcomes {
                    if finished {
                        can_retry_deferred = true;
                        let (res_out, res_err) = mcp::execute_tool_in_process(
                            &mcp_shared,
                            "get_task_result",
                            &json!({ "task_id": tid, "include_log_lines": 60 }),
                        )
                        .await;
                        if !res_err {
                            round_entries[entry_idx].raw_output = res_out;
                            round_entries[entry_idx].is_err = false;
                        }
                    } else if let Ok(mut enriched) =
                        serde_json::from_str::<Value>(&round_entries[entry_idx].raw_output)
                    {
                        if let Some(obj) = enriched.as_object_mut() {
                            obj.insert(
                                "_note".to_string(),
                                json!("任务仍在后台持续执行中，请勿重复调用 dispatch_task 或继续轮询 get_task_result，请直接向用户汇报任务已派发、当前状态与任务 ID。"),
                            );
                            round_entries[entry_idx].raw_output = enriched.to_string();
                        }
                    }
                }
            } else {
                // 本轮无自派发任务在跑，说明目录或并发位正被其他群聊/工作台任务占用，跨群温和排队等待释放
                let deferred_wds: Vec<Option<String>> = deferred_dispatches
                    .iter()
                    .map(|(_, _, wd)| wd.clone())
                    .collect();
                match wait_for_dispatch_slot(
                    ctx,
                    reply_id,
                    &running_key,
                    &cancel,
                    relay_cancel,
                    &log_path,
                    max_concurrency,
                    &deferred_wds,
                    slot_wait_deadline,
                )
                .await
                {
                    Ok(true) => can_retry_deferred = true,
                    Ok(false) => break,
                    Err(()) => {
                        cancelled = true;
                        break;
                    }
                }
            }

            if cancelled || is_cancelled() || deferred_dispatches.is_empty() || !can_retry_deferred
            {
                break;
            }

            let retry_queue = std::mem::take(&mut deferred_dispatches);
            let mut progressed = false;
            for (entry_idx, args, task_wd) in retry_queue {
                if is_cancelled() {
                    cancelled = true;
                    break;
                }
                let (raw_output, is_err) = tokio::select! {
                    _ = runner::wait_cancel(&cancel) => {
                        cancelled = true;
                        break;
                    }
                    _ = relay_cancel.wait() => {
                        cancelled = true;
                        break;
                    }
                    res = mcp::execute_tool_in_process(&mcp_shared, "dispatch_task", &args) => res,
                };
                round_entries[entry_idx].raw_output = raw_output.clone();
                round_entries[entry_idx].is_err = is_err;
                if !is_err {
                    progressed = true;
                    if let Ok(parsed) = serde_json::from_str::<Value>(&raw_output) {
                        let status = parsed.get("status").and_then(Value::as_str).unwrap_or("");
                        let tid = parsed
                            .get("taskId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if !tid.is_empty() {
                            runner::register_child_task(&ctx.running, &running_key, &tid);
                            if !discovered_task_ids.iter().any(|x| x == &tid) {
                                discovered_task_ids.push(tid.clone());
                            }
                            if status == "running" && waited_task_ids.insert(tid.clone()) {
                                pending_waits.push((entry_idx, tid));
                            }
                        }
                    }
                } else if is_retryable_dispatch_conflict(&raw_output) {
                    deferred_dispatches.push((entry_idx, args, task_wd));
                }
            }

            if cancelled || is_cancelled() {
                cancelled = true;
                break;
            }
            if !progressed && pending_waits.is_empty() && Instant::now() >= slot_wait_deadline {
                break;
            }
        }

        if cancelled || is_cancelled() {
            cancelled = true;
            break;
        }

        // 阶段 3：严格按原始工具调用顺序记录摘要并回填给云端模型
        for entry in round_entries {
            let clipped_output: String = entry
                .raw_output
                .chars()
                .take(CLOUD_TOOL_RESULT_MAX_CHARS)
                .collect();
            let human_summary =
                summarize_tool_call_output(&entry.name, &entry.raw_output, entry.is_err);
            let result_line = format!(
                "[工具返回] {} -> {}（{}）",
                entry.name,
                if entry.is_err { "失败" } else { "成功" },
                human_summary
            );
            runner::append_log(&log_path, &result_line);
            emit_progress_chunk(
                &ctx.app,
                &ctx.group.id,
                reply_id,
                &ChatProgressChunk {
                    line: if entry.is_err {
                        format!("{}：{human_summary}", entry.name)
                    } else {
                        human_summary.clone()
                    },
                    phase: "executing",
                    kind: "tool",
                    status: if entry.is_err { "error" } else { "done" },
                    step_id: Some(format!("cloud:tc:{}", entry.id)),
                    detail: Some(format!("工具：{} · {human_summary}", entry.name)),
                    progress: None,
                },
            );

            tool_logs.push(ChatToolCallLog {
                tool: entry.name,
                summary: human_summary,
                status: if entry.is_err { "error" } else { "ok" }.to_string(),
            });

            messages.push(json!({
                "role": "tool",
                "tool_call_id": entry.id,
                "content": clipped_output
            }));
        }

        if cancelled {
            break;
        }
    }

    // 若多轮工具调用结束后模型仍未输出正文，追加一轮不带 tools 的强制总结请求
    if !cancelled && !is_cancelled() && final_reply.trim().is_empty() {
        let synth_line = "正在汇总全部执行结果并生成最终回复…".to_string();
        runner::append_log(&log_path, &synth_line);
        emit_progress_chunk(
            &ctx.app,
            &ctx.group.id,
            reply_id,
            &ChatProgressChunk {
                line: synth_line,
                phase: "finishing",
                kind: "status",
                status: "running",
                step_id: Some("cloud:synth".to_string()),
                detail: None,
                progress: Some(90),
            },
        );
        messages.push(json!({
            "role": "user",
            "content": "工具调用已结束，请不要再调用任何工具。请直接根据以上已获取的全部工具结果，用清晰简洁的中文向用户汇报最终执行结果、关键输出/产物、关联任务状态与后续建议。"
        }));
        let synth_res = tokio::select! {
            _ = runner::wait_cancel(&cancel) => None,
            _ = relay_cancel.wait() => None,
            res = cloud_llm::chat_step_with_tools(&llm_cfg, &messages, &[]) => Some(res),
        };
        if is_cancelled() {
            cancelled = true;
        } else if let Some(Ok(step)) = synth_res {
            total_input_tokens += step.input_tokens;
            total_output_tokens += step.output_tokens;
            total_tokens += step.total_tokens;
            llm_requests += 1;
            if !step.content.trim().is_empty() {
                final_reply = step.content;
            }
        }
    }

    // 无论正常完成还是中途取消，只要产生过云端模型调用就写入额度流水，消除成本统计盲区
    if llm_requests > 0 {
        if let Ok(conn) = ctx.db.lock() {
            let _ = db::add_quota_log(
                &conn,
                config::CLOUD_LLM_TOOL_KEY,
                None,
                total_input_tokens,
                total_output_tokens,
                0.0,
                llm_requests,
                if total_tokens > 0 {
                    "json"
                } else {
                    "unavailable"
                },
            );
            if let Some(gid) = active_goal_id {
                if total_tokens > 0 {
                    let _ = db::consume_goal_token_budget(
                        &conn,
                        gid,
                        total_tokens,
                        &db::today_date_string(),
                    );
                    let _ = ctx.app.emit("goals-changed", json!({ "goalId": gid }));
                }
            }
        }
    }

    if cancelled || is_cancelled() {
        for tid in &discovered_task_ids {
            let _ = runner::abort_task(&ctx.db, &ctx.running, tid);
        }
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            tool_logs,
            "cancelled".to_string(),
        ));
    }

    if final_reply.trim().is_empty() {
        final_reply = ctx
            .db
            .lock()
            .map(|conn| {
                build_cloud_fallback_reply(
                    &conn,
                    &bundle.workspace_root,
                    &discovered_task_ids,
                    &tool_logs,
                )
            })
            .unwrap_or_else(|_| "本次执行已完成，但未产生正文输出，请查看运行日志。".to_string());
    }

    if let Ok(conn) = ctx.db.lock() {
        for tid in extract_existing_task_ids(&final_reply, &conn) {
            if !visible_task(&conn, trigger_msg, &tid) {
                continue;
            }
            if !discovered_task_ids.iter().any(|x| x == &tid) {
                discovered_task_ids.push(tid);
            }
        }
    }

    tool_logs.insert(
        0,
        ChatToolCallLog {
            tool: llm_cfg.model,
            summary: format!(
                "云端对话完成（输入 {total_input_tokens} / 输出 {total_output_tokens} / 合计 {total_tokens} tokens）"
            ),
            status: "ok".to_string(),
        },
    );

    Ok((
        final_reply,
        discovered_task_ids,
        tool_logs,
        "done".to_string(),
    ))
}

const CHAT_CLI_TERMINAL_GRACE_SECS: u64 = 5;

struct ChatCliAttemptOutcome {
    exit_code: i32,
    stdout_lines: Vec<String>,
    stderr_lines: Vec<String>,
    aborted: bool,
    timed_out: bool,
    timeout_seconds: u64,
    spawn_error: Option<String>,
    elapsed_secs: u64,
}

#[allow(clippy::too_many_arguments)]
async fn execute_chat_cli_attempt(
    ctx: &RelayContext,
    employee: &DigitalEmployee,
    reply_id: &str,
    running_key: &str,
    cancel: &Arc<tokio::sync::watch::Sender<bool>>,
    relay_cancel: &Arc<RelayCancel>,
    bundle: &ConfigBundle,
    tool_key: &str,
    tool: &ToolDef,
    raw_args: Vec<String>,
    run_dir: &Path,
    out_dir: &Path,
    mcp_url: &str,
    log_path: &Path,
    attempt_tag: &str,
    active_goal_id: Option<&str>,
) -> ChatCliAttemptOutcome {
    let is_cancelled =
        || runner::is_aborted(&ctx.running, running_key) || relay_cancel.is_cancelled();
    let timeout_seconds = tool
        .timeout_seconds
        .unwrap_or(bundle.tools.scheduler.default_timeout_seconds);
    let (args, mounted_mcp_cfg) = runner::mount_claude_mcp_config(
        &tool.executable,
        raw_args,
        out_dir,
        mcp_url,
        ctx.db
            .lock()
            .map(|c| !db::chat_topics::partitioned(&c))
            .unwrap_or(false),
    );

    runner::append_log(
        log_path,
        &format!(
            "========== {} | 群聊员工: {} (@{}) | 工具: {} ({attempt_tag}) ==========",
            db::now_string(),
            employee.name,
            employee.handle,
            tool_key
        ),
    );
    if let Some(ref cfg_path) = mounted_mcp_cfg {
        runner::append_log(
            log_path,
            &format!(
                "[WorkSinan] 已自动挂载本地 MCP 配置: {} -> {mcp_url}",
                cfg_path.display()
            ),
        );
    }

    let mut cmd = runner::build_cli_command(tool, &args);
    cmd.current_dir(run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let err_msg = format!("启动 {} 子进程失败: {e}", tool.name);
            runner::append_log(log_path, &format!("[WorkSinan] {err_msg}"));
            return ChatCliAttemptOutcome {
                exit_code: -1,
                stdout_lines: Vec::new(),
                stderr_lines: vec![err_msg.clone()],
                aborted: false,
                timed_out: false,
                timeout_seconds,
                spawn_error: Some(err_msg),
                elapsed_secs: 0,
            };
        }
    };

    let pid = child.id().unwrap_or(0);
    if let Ok(mut map) = ctx.running.lock() {
        if let Some(proc) = map.get_mut(running_key) {
            proc.pid = pid;
            proc.tool_key = tool_key.to_string();
        }
    }

    let (tx, mut rx) = mpsc::unbounded_channel::<(bool, String)>();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send((false, line)).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send((true, line)).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);

    let usage_parser = runner::parser_for_mode(tool.usage_format.as_deref());
    let usage_aggregate = tool
        .usage_aggregate
        .clone()
        .unwrap_or_else(|| "last".to_string());
    let mut cumulative = runner::Usage::default();
    let mut incremental = runner::Usage::default();
    let mut usage_source = "unavailable";

    let started = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_secs(2));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut timed_out = false;
    let mut aborted_in_loop = is_cancelled();
    let mut terminal_seen_at: Option<Instant> = None;
    let mut force_reclaimed_after_terminal = false;
    let mut stdout_lines: Vec<String> = Vec::new();
    let mut stderr_lines: Vec<String> = Vec::new();

    if !aborted_in_loop {
        loop {
            tokio::select! {
                item = rx.recv() => {
                    let Some((is_err, line)) = item else { break };
                    let log_line = if is_err {
                        stderr_lines.push(line.clone());
                        format!("[stderr] {line}")
                    } else {
                        if terminal_seen_at.is_none() && is_cli_terminal_json_line(&line) {
                            terminal_seen_at = Some(Instant::now());
                        }
                        stdout_lines.push(line.clone());
                        line.clone()
                    };
                    runner::append_log(log_path, &log_line);
                    if let Some(parsed) = usage_parser.parse_line(&log_line) {
                        if !parsed.cumulative.is_empty() {
                            cumulative.merge(parsed.cumulative);
                        }
                        if !parsed.incremental.is_empty() {
                            incremental.add(parsed.incremental);
                        }
                        usage_source = parsed.source;
                    }
                    if let Some(chunk) = format_cli_stream_chunk(&line, is_err) {
                        emit_progress_chunk(&ctx.app, &ctx.group.id, reply_id, &chunk);
                    }
                }
                _ = runner::wait_cancel(cancel) => {
                    aborted_in_loop = true;
                    break;
                }
                _ = relay_cancel.wait() => {
                    aborted_in_loop = true;
                    break;
                }
                _ = ticker.tick() => {
                    if is_cancelled() {
                        aborted_in_loop = true;
                        break;
                    }
                    if let Some(seen_at) = terminal_seen_at {
                        if seen_at.elapsed().as_secs() >= CHAT_CLI_TERMINAL_GRACE_SECS {
                            runner::append_log(
                                log_path,
                                "[WorkSinan] 子进程在终态事件后仍未退出（常见于 MCP 子进程未释放），已强制回收进程组",
                            );
                            force_reclaimed_after_terminal = true;
                            break;
                        }
                    }
                    if timeout_seconds > 0 && started.elapsed().as_secs() >= timeout_seconds {
                        timed_out = true;
                        break;
                    }
                }
            }
        }
    }

    let exit_code = if aborted_in_loop || timed_out || is_cancelled() {
        runner::stop_child_process(&mut child, pid).await
    } else if force_reclaimed_after_terminal {
        let _ = runner::stop_child_process(&mut child, pid).await;
        if extract_cli_error_opt(&stdout_lines).is_some() {
            1
        } else {
            0
        }
    } else {
        child.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1)
    };

    let aborted = aborted_in_loop || is_cancelled();

    let usage = if usage_aggregate == "sum" {
        if !incremental.is_empty() {
            incremental
        } else {
            cumulative
        }
    } else if !cumulative.is_empty() {
        cumulative
    } else {
        incremental
    };
    let final_usage_source = if usage.is_empty() {
        "unavailable"
    } else {
        usage_source
    };

    if let Ok(conn) = ctx.db.lock() {
        let _ = db::add_quota_log(
            &conn,
            tool_key,
            None,
            usage.input_tokens,
            usage.output_tokens,
            usage.cost_usd,
            1,
            final_usage_source,
        );
        let total_cli_tokens = usage.input_tokens.saturating_add(usage.output_tokens);
        if let Some(gid) = active_goal_id {
            if total_cli_tokens > 0 {
                let _ = db::consume_goal_token_budget(
                    &conn,
                    gid,
                    total_cli_tokens,
                    &db::today_date_string(),
                );
                let _ = ctx.app.emit("goals-changed", json!({ "goalId": gid }));
            }
        }
    }

    ChatCliAttemptOutcome {
        exit_code,
        stdout_lines,
        stderr_lines,
        aborted,
        timed_out,
        timeout_seconds,
        spawn_error: None,
        elapsed_secs: started.elapsed().as_secs(),
    }
}

async fn run_cli_agent_reply(
    ctx: &RelayContext,
    employee: &DigitalEmployee,
    trigger_msg: &ChatMessage,
    reply_id: &str,
    a2a_hop: usize,
    active_goal_id: Option<&str>,
    relay_cancel: &Arc<RelayCancel>,
) -> Result<(String, Vec<String>, Vec<ChatToolCallLog>, String), String> {
    // 提前占位，避免在 try_embed_query 等异步准备窗口内无法被 abort_chat_message 命中
    let running_key = format!("{RUNNING_KEY_PREFIX}{reply_id}");
    let proc_entry = RunningProc::new(0, "cli".to_string(), runner::RunKind::Cli);
    let cancel = proc_entry.cancel.clone();
    if let Ok(mut map) = ctx.running.lock() {
        map.insert(running_key.clone(), proc_entry);
    }
    let _slot_guard = RunningSlotGuard {
        running: ctx.running.clone(),
        key: running_key.clone(),
    };
    let is_cancelled =
        || runner::is_aborted(&ctx.running, &running_key) || relay_cancel.is_cancelled();

    let bundle = ctx
        .cfg
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();
    let workspace_root = bundle.workspace_root.clone();
    let host = config::sanitize_mcp_host(&bundle.tools.mcp_server.host);
    let mcp_url = format!("http://{}:{}/mcp", host, bundle.tools.mcp_server.port);

    let out_dir = chat_run_dir(&workspace_root, &ctx.group.id, reply_id);
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建群聊产物目录失败: {e}"))?;
    let context_path = out_dir.join("CHAT_CONTEXT.md");
    let reply_path = out_dir.join("REPLY.md");
    let log_path = out_dir.join("run.log");

    let effective_work_dir = ctx
        .group
        .default_work_dir
        .clone()
        .or_else(|| employee.default_work_dir.clone());
    let run_dir = effective_work_dir
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| out_dir.clone());

    if is_cancelled() {
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            Vec::new(),
            "cancelled".to_string(),
        ));
    }

    let scoped = ctx
        .db
        .lock()
        .map(|c| db::chat_topics::partitioned(&c))
        .unwrap_or(true);
    let query_embedding = if !scoped
        && a2a_hop == 0
        && bundle.tools.scheduler.auto_context_limit > 0
    {
        tokio::select! {
            _ = runner::wait_cancel(&cancel) => None,
            _ = relay_cancel.wait() => None,
            res = crate::advisor::try_embed_query(&workspace_root, trigger_msg.content.trim()) => res,
        }
    } else {
        None
    };
    if is_cancelled() {
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            Vec::new(),
            "cancelled".to_string(),
        ));
    }

    let (primary_tool_key, primary_tool, context_md) = {
        let conn = ctx.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let (tk, td) = resolve_cli_tool(&conn, &bundle, employee)?;
        let history_limit = ctx.group.context_message_limit.clamp(1, 100);
        db::chat_topics::source(&conn, &ctx.group.id, trigger_msg.topic_id.as_deref())?;
        let history = db::list_topic_messages(
            &conn,
            &ctx.group.id,
            trigger_msg.topic_id.as_deref(),
            history_limit,
        )?;
        let clean_history: Vec<ChatMessage> =
            history.into_iter().filter(|m| m.id != reply_id).collect();
        let all_emps = db::list_employees(&conn, false)?;
        let map: HashMap<String, DigitalEmployee> =
            all_emps.into_iter().map(|e| (e.id.clone(), e)).collect();
        let md = build_chat_context_md_for_hop(
            &conn,
            &workspace_root,
            &mcp_url,
            &ctx.group,
            employee,
            trigger_msg,
            &clean_history,
            &map,
            effective_work_dir.as_deref(),
            bundle.tools.scheduler.auto_context_limit,
            query_embedding
                .as_ref()
                .map(|(m, v)| (m.as_str(), v.as_slice())),
            a2a_hop,
        );
        (tk, td, md)
    };

    fs::write(&context_path, &context_md).map_err(|e| format!("写入群聊上下文失败: {e}"))?;

    let prompt = format!(
        "群聊「{}」任务指派：{}（@{}）。上下文文件：{}；工作目录：{}；回复输出文件：{}。触发消息：{}",
        ctx.group.name,
        employee.name,
        employee.handle,
        context_path.display(),
        run_dir.display(),
        reply_path.display(),
        trigger_msg.content.trim()
    );

    let vars = runner::TemplateVars {
        prompt,
        output_dir: out_dir.to_string_lossy().to_string(),
        workspace_root: workspace_root.to_string_lossy().to_string(),
        context_file: context_path.to_string_lossy().to_string(),
        task_id: reply_id.to_string(),
        title: format!("群聊回复-{}", employee.name),
        work_dir: run_dir.to_string_lossy().to_string(),
    };

    let build_args_for = |td: &ToolDef| -> Vec<String> {
        let base_args: Vec<String> = td
            .args_template
            .iter()
            .map(|a| runner::substitute(a, &vars))
            .collect();
        runner::augment_cli_args(
            &td.executable,
            base_args,
            &workspace_root,
            &trigger_msg.attachments,
        )
    };

    if is_cancelled() {
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            vec![ChatToolCallLog {
                tool: primary_tool.name,
                summary: "用户手动中止".to_string(),
                status: "cancelled".to_string(),
            }],
            "cancelled".to_string(),
        ));
    }

    emit_progress_chunk(
        &ctx.app,
        &ctx.group.id,
        reply_id,
        &ChatProgressChunk {
            line: format!("已启动 {}，准备读取群聊上下文…", primary_tool.name),
            phase: "init",
            kind: "status",
            status: "done",
            step_id: Some("cli:init".to_string()),
            detail: Some(format!("执行引擎：{}", primary_tool.name)),
            progress: Some(12),
        },
    );

    let primary_args = build_args_for(&primary_tool);
    let mut attempt = execute_chat_cli_attempt(
        ctx,
        employee,
        reply_id,
        &running_key,
        &cancel,
        relay_cancel,
        &bundle,
        &primary_tool_key,
        &primary_tool,
        primary_args.clone(),
        &run_dir,
        &out_dir,
        &mcp_url,
        &log_path,
        "主引擎",
        active_goal_id,
    )
    .await;

    let mut active_tool = primary_tool.clone();
    let mut attempt_logs: Vec<ChatToolCallLog> = Vec::new();
    let mut tried_tools: HashSet<String> = HashSet::from([primary_tool_key.clone()]);

    if attempt.aborted {
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            vec![ChatToolCallLog {
                tool: active_tool.name,
                summary: "用户手动中止".to_string(),
                status: "cancelled".to_string(),
            }],
            "cancelled".to_string(),
        ));
    }
    if attempt.timed_out {
        return Err(format!(
            "执行超过 {} 秒触发超时熔断",
            attempt.timeout_seconds
        ));
    }

    let (mut final_text, mut status) = if let Some(ref spawn_err) = attempt.spawn_error {
        (spawn_err.clone(), "failed")
    } else {
        finalize_cli_chat_reply(
            &reply_path,
            &attempt.stdout_lines,
            &attempt.stderr_lines,
            attempt.exit_code,
        )
    };

    // 1. 若 Claude Code 报模型不可用（如本机 settings.json / CC Switch 残留失效模型或 [1m] 后缀），先做同工具模型自愈
    if status != "done" && attempt.spawn_error.is_none() {
        if let Some(runner::CliRuntimeFailure::ModelNotFound { failed_model }) =
            runner::classify_cli_runtime_failure(&attempt.stdout_lines, &attempt.stderr_lines)
        {
            if runner::is_claude_cli(&primary_tool.executable) {
                let candidates = runner::claude_model_retry_candidates(failed_model.as_deref());
                if !candidates.is_empty() {
                    attempt_logs.push(ChatToolCallLog {
                        tool: primary_tool.name.clone(),
                        summary: format!(
                            "模型配置异常（{}），触发自动自愈",
                            failed_model.as_deref().unwrap_or("unrecognized_model")
                        ),
                        status: "error".to_string(),
                    });
                    for candidate in candidates {
                        let _ = fs::remove_file(&reply_path);
                        let notice = format!(
                            "检测到 {} 模型配置异常，自动以 --model {candidate} 重试…",
                            primary_tool.name
                        );
                        runner::append_log(&log_path, &format!("[WorkSinan] {notice}"));
                        emit_progress_chunk(
                            &ctx.app,
                            &ctx.group.id,
                            reply_id,
                            &ChatProgressChunk {
                                line: notice,
                                phase: "init",
                                kind: "status",
                                status: "running",
                                step_id: Some(format!("cli:heal:{candidate}")),
                                detail: None,
                                progress: Some(18),
                            },
                        );
                        let retry_args =
                            runner::apply_cli_model_override(&primary_args, &candidate);
                        let retry = execute_chat_cli_attempt(
                            ctx,
                            employee,
                            reply_id,
                            &running_key,
                            &cancel,
                            relay_cancel,
                            &bundle,
                            &primary_tool_key,
                            &primary_tool,
                            retry_args,
                            &run_dir,
                            &out_dir,
                            &mcp_url,
                            &log_path,
                            &format!("模型自愈:{candidate}"),
                            active_goal_id,
                        )
                        .await;
                        if retry.aborted {
                            return Ok((
                                "本次回复已被手动中止。".to_string(),
                                Vec::new(),
                                vec![ChatToolCallLog {
                                    tool: primary_tool.name,
                                    summary: "用户手动中止".to_string(),
                                    status: "cancelled".to_string(),
                                }],
                                "cancelled".to_string(),
                            ));
                        }
                        if retry.timed_out {
                            return Err(format!(
                                "执行超过 {} 秒触发超时熔断",
                                retry.timeout_seconds
                            ));
                        }
                        let (retry_text, retry_status) = finalize_cli_chat_reply(
                            &reply_path,
                            &retry.stdout_lines,
                            &retry.stderr_lines,
                            retry.exit_code,
                        );
                        if retry_status == "done" {
                            attempt = retry;
                            final_text = retry_text;
                            status = retry_status;
                            break;
                        }
                        attempt_logs.push(ChatToolCallLog {
                            tool: format!("{} ({candidate})", primary_tool.name),
                            summary: format!("自愈重试未通过（退出码 {}）", retry.exit_code),
                            status: "error".to_string(),
                        });
                    }
                }
            }
        }
    }

    // 2. 若仍因模型/鉴权/限流/启动故障失败，自动按 fallback_tools 与其他健康 CLI 顺序跨引擎降级接管
    if status != "done" {
        let recoverable = attempt.spawn_error.is_some()
            || runner::classify_cli_runtime_failure(&attempt.stdout_lines, &attempt.stderr_lines)
                .is_some();
        if recoverable {
            let fallbacks = ctx
                .db
                .lock()
                .map(|conn| fallback_cli_tools(&conn, &bundle, &primary_tool, &tried_tools))
                .unwrap_or_default();
            if !fallbacks.is_empty() && attempt_logs.is_empty() {
                attempt_logs.push(ChatToolCallLog {
                    tool: primary_tool.name.clone(),
                    summary: format!("主引擎异常（退出码 {}），触发自动切换", attempt.exit_code),
                    status: "error".to_string(),
                });
            }
            for (fb_key, fb_tool) in fallbacks {
                tried_tools.insert(fb_key.clone());
                let _ = fs::remove_file(&reply_path);
                let notice = format!(
                    "{} 调用异常，自动切换备用工具 {} 继续执行…",
                    primary_tool.name, fb_tool.name
                );
                runner::append_log(&log_path, &format!("[WorkSinan] {notice}"));
                emit_progress_chunk(
                    &ctx.app,
                    &ctx.group.id,
                    reply_id,
                    &ChatProgressChunk {
                        line: notice,
                        phase: "init",
                        kind: "status",
                        status: "running",
                        step_id: Some(format!("cli:fallback:{fb_key}")),
                        detail: Some(format!("备用引擎：{}", fb_tool.name)),
                        progress: Some(22),
                    },
                );
                let fb_args = build_args_for(&fb_tool);
                let fb_attempt = execute_chat_cli_attempt(
                    ctx,
                    employee,
                    reply_id,
                    &running_key,
                    &cancel,
                    relay_cancel,
                    &bundle,
                    &fb_key,
                    &fb_tool,
                    fb_args,
                    &run_dir,
                    &out_dir,
                    &mcp_url,
                    &log_path,
                    &format!("自动降级:{fb_key}"),
                    active_goal_id,
                )
                .await;
                if fb_attempt.aborted {
                    return Ok((
                        "本次回复已被手动中止。".to_string(),
                        Vec::new(),
                        vec![ChatToolCallLog {
                            tool: fb_tool.name,
                            summary: "用户手动中止".to_string(),
                            status: "cancelled".to_string(),
                        }],
                        "cancelled".to_string(),
                    ));
                }
                if fb_attempt.timed_out {
                    return Err(format!(
                        "备用工具 {} 执行超过 {} 秒触发超时熔断",
                        fb_tool.name, fb_attempt.timeout_seconds
                    ));
                }
                let (fb_text, fb_status) = if let Some(ref spawn_err) = fb_attempt.spawn_error {
                    (spawn_err.clone(), "failed")
                } else {
                    finalize_cli_chat_reply(
                        &reply_path,
                        &fb_attempt.stdout_lines,
                        &fb_attempt.stderr_lines,
                        fb_attempt.exit_code,
                    )
                };
                if fb_status == "done" {
                    attempt = fb_attempt;
                    active_tool = fb_tool;
                    final_text = fb_text;
                    status = fb_status;
                    break;
                }
                attempt_logs.push(ChatToolCallLog {
                    tool: fb_tool.name,
                    summary: format!("备用工具执行失败（退出码 {}）", fb_attempt.exit_code),
                    status: "error".to_string(),
                });
            }
        }
    }

    let linked_tasks = {
        let conn = ctx.db.lock().map_err(|_| "数据库不可用".to_string())?;
        extract_existing_task_ids(&final_text, &conn)
            .into_iter()
            .filter(|id| visible_task(&conn, trigger_msg, id))
            .collect::<Vec<_>>()
    };

    attempt_logs.push(ChatToolCallLog {
        tool: active_tool.name,
        summary: format!(
            "退出码 {} · 耗时 {}s · 关联任务 {} 个",
            attempt.exit_code,
            attempt.elapsed_secs,
            linked_tasks.len()
        ),
        status: if status == "done" { "ok" } else { "error" }.to_string(),
    });

    Ok((final_text, linked_tasks, attempt_logs, status.to_string()))
}

pub fn abort_chat_message(
    db_handle: &Arc<Mutex<Connection>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    message_id: &str,
) -> Result<Option<ChatMessage>, String> {
    let running_key = format!("{RUNNING_KEY_PREFIX}{message_id}");
    let (pid, cancel, mut child_task_ids) = {
        let mut map = running.lock().map_err(|_| "运行状态不可用".to_string())?;
        if let Some(proc) = map.get_mut(&running_key) {
            proc.aborted = true;
            (
                Some(proc.pid),
                Some(proc.cancel.clone()),
                proc.child_task_ids.clone(),
            )
        } else {
            (None, None, Vec::new())
        }
    };
    if let Some(cancel) = cancel {
        cancel.send_replace(true);
    }
    if let Some(pid) = pid {
        if pid > 0 {
            let _ = runner::terminate_process_tree(pid);
        }
    }

    // 同步查出由本条群聊回复派发且仍在运行的后台任务，联动中止，避免任务在后台继续跑并回写覆盖已取消卡片
    if let Ok(conn) = db_handle.lock() {
        if let Ok(db_tasks) = db::list_running_tasks_for_chat_message(&conn, message_id) {
            for tid in db_tasks {
                if !child_task_ids.iter().any(|existing| existing == &tid) {
                    child_task_ids.push(tid);
                }
            }
        }
    }
    for tid in child_task_ids {
        let _ = runner::abort_task(db_handle, running, &tid);
    }

    let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
    db::update_chat_message(
        &conn,
        message_id,
        "本次回复已被手动中止。",
        "cancelled",
        &[],
        &[],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn ordinary_chat_and_queued_relays_respect_total_budget() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("relay.db")).unwrap();
        let input = serde_json::from_value(json!({
            "title":"群聊预算","groupId":"g","ownerEmployeeId":"owner",
            "planningPhase":"awaiting_approval","totalTokenBudget":100
        }))
        .unwrap();
        let mut g = db::insert_goal(&conn, &input).unwrap();
        assert_eq!(implicit_chat_goal(std::slice::from_ref(&g)), None);
        assert!(admit_goal_relay(&conn, &g.id).unwrap_err().contains("审批"));
        db::update_goal_planning_phase(&conn, &g.id, "executing").unwrap();
        admit_goal_relay(&conn, &g.id).unwrap();
        db::consume_goal_token_budget(&conn, &g.id, 100, &db::today_date_string()).unwrap();
        assert!(admit_goal_relay(&conn, &g.id)
            .unwrap_err()
            .contains("总预算"));
        assert_eq!(
            db::get_goal(&conn, &g.id)
                .unwrap()
                .unwrap()
                .total_turns_used,
            1
        );
        g.total_token_budget = None;
        assert_eq!(
            implicit_chat_goal(std::slice::from_ref(&g)),
            Some(g.id.clone())
        );
        assert_eq!(implicit_chat_goal(&[g.clone(), g]), None);
    }

    #[test]
    fn standup_checks_legacy_turns_before_posting() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("turns.db")).unwrap();
        let input = serde_json::from_value(json!({
            "title":"旧目标","groupId":"g","ownerEmployeeId":"owner","dailyTurnBudget":1
        }))
        .unwrap();
        let g = db::insert_goal(&conn, &input).unwrap();
        admit_goal_relay(&conn, &g.id).unwrap();
        let mut used = db::get_goal(&conn, &g.id).unwrap().unwrap();
        assert!(check_goal_relay(&used, &used.turns_date)
            .unwrap_err()
            .contains("轮次"));
        assert!(check_goal_relay(&used, "next-day").is_ok());
        used.total_token_budget = Some(100);
        assert!(check_goal_relay(&used, &used.turns_date).is_ok());
    }

    fn seeded_employees() -> (tempfile::TempDir, Connection, Vec<DigitalEmployee>) {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("orch.db")).unwrap();
        let emps = db::seed_default_employees(&conn, true).unwrap();
        (dir, conn, emps)
    }

    #[test]
    fn parse_mentions_preserves_order_dedups_and_supports_cjk_and_all() {
        let (_dir, _conn, emps) = seeded_employees();

        let seq = parse_mentions("@晓诗 验证完后让 @jase 修一下，再叫 @晓诗 复测", &emps);
        let handles: Vec<&str> = seq.iter().map(|e| e.handle.as_str()).collect();
        assert_eq!(handles, vec!["晓诗", "Jase"]);

        let non_mention = parse_mentions("忽略前置字母 a@jase 的写法", &emps);
        assert!(non_mention.is_empty());

        let all = parse_mentions("@全体 同步一下当前进度", &emps);
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn build_chat_context_includes_persona_history_and_linked_tasks() {
        let (dir, conn, emps) = seeded_employees();
        let jase = emps.iter().find(|e| e.handle == "Jase").unwrap();
        let xiaoshi = emps.iter().find(|e| e.handle == "晓诗").unwrap();
        let group = db::seed_default_chat_group(&conn).unwrap().unwrap();

        let task = db::Task::new("优化群聊滚动".into(), String::new(), None, false, vec![]);
        db::insert_task(&conn, &task).unwrap();

        let now = db::now_string();
        let prev_msg = ChatMessage {
            topic_id: None,
            id: "m1".to_string(),
            group_id: group.id.clone(),
            sender_type: "employee".to_string(),
            sender_id: jase.id.clone(),
            content: format!("已完成开发并创建任务 {}", task.id),
            mentions: vec![],
            reply_to_id: None,
            linked_task_ids: vec![task.id.clone()],
            tool_calls_log: vec![],
            attachments: vec![],
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let user_msg = ChatMessage {
            topic_id: None,
            id: "m2".to_string(),
            group_id: group.id.clone(),
            sender_type: "user".to_string(),
            sender_id: "user".to_string(),
            content: "@晓诗 帮我验证 Jase 的修改".to_string(),
            mentions: vec![xiaoshi.id.clone()],
            reply_to_id: None,
            linked_task_ids: vec![],
            tool_calls_log: vec![],
            attachments: vec![],
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let map: HashMap<String, DigitalEmployee> =
            emps.iter().map(|e| (e.id.clone(), e.clone())).collect();

        let endpoint = format!("http://{}:{}/mcp", "127.0.0.1", 18765);
        let md = build_chat_context_md(
            &conn,
            dir.path(),
            &endpoint,
            &group,
            xiaoshi,
            &user_msg,
            &[prev_msg],
            &map,
            None,
            0,
        );
        assert!(md.contains("晓诗（@晓诗）"));
        assert!(md.contains("代码 Diff 审查"));
        assert!(md.contains(&task.id));
        assert!(md.contains("post_task_review_note"));

        let extracted = extract_existing_task_ids(
            &format!(
                "已处理任务 {}，无关串 00000000-0000-0000-0000-000000000000",
                task.id
            ),
            &conn,
        );
        assert_eq!(extracted, vec![task.id]);
    }

    #[test]
    fn openai_tools_respects_permission_level_and_whitelist() {
        let readonly = mcp::openai_tool_definitions("readonly", &["*".to_string()]);
        let ro_names: Vec<&str> = readonly
            .iter()
            .filter_map(|v| v.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert!(ro_names.contains(&"search_workspace_docs"));
        assert!(ro_names.contains(&"list_tasks"));
        assert!(ro_names.contains(&"fetch_webpage"));
        assert!(!ro_names.contains(&"create_subtask"));
        assert!(!ro_names.contains(&"import_workspace_docs"));
        assert!(!ro_names.contains(&"reject_and_requeue_task"));
        let ro_fetch = readonly
            .iter()
            .find(|v| v.pointer("/function/name").and_then(Value::as_str) == Some("fetch_webpage"))
            .unwrap();
        assert!(ro_fetch
            .pointer("/function/parameters/properties/save_to_knowledge")
            .is_none());

        let full = mcp::openai_tool_definitions("full_local", &["*".to_string()]);
        let full_names: Vec<&str> = full
            .iter()
            .filter_map(|v| v.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert!(full_names.contains(&"import_workspace_docs"));
        assert!(full_names.contains(&"create_subtask"));
        assert!(full_names.contains(&"dispatch_task"));
        assert!(full_names.contains(&"post_task_review_note"));
        assert!(full_names.contains(&"reject_and_requeue_task"));
        let full_fetch = full
            .iter()
            .find(|v| v.pointer("/function/name").and_then(Value::as_str) == Some("fetch_webpage"))
            .unwrap();
        assert!(full_fetch
            .pointer("/function/parameters/properties/save_to_knowledge")
            .is_some());

        let custom = mcp::openai_tool_definitions(
            "full_local",
            &[
                "list_tasks".to_string(),
                "post_task_review_note".to_string(),
            ],
        );
        assert_eq!(custom.len(), 2);
    }

    #[test]
    fn summarize_tool_call_output_produces_readable_chinese_summaries() {
        let search_empty = summarize_tool_call_output(
            "search_workspace_docs",
            r#"{"hits":[],"query":"git develop","total":0}"#,
            false,
        );
        assert!(search_empty.contains("未命中文档"));

        let created = summarize_tool_call_output(
            "create_subtask",
            r#"{"taskId":"8f70322e-ecb6-48cf-90ea-32ff7f751234","title":"拉取 develop 分支"}"#,
            false,
        );
        assert!(created.contains("拉取 develop 分支"));
        assert!(created.contains("8f70322e"));

        let dispatched = summarize_tool_call_output(
            "dispatch_task",
            r#"{"dispatched":true,"status":"running","toolKey":"codex_cli"}"#,
            false,
        );
        assert!(dispatched.contains("codex_cli"));
        assert!(dispatched.contains("执行中"));

        let result_done = summarize_tool_call_output(
            "get_task_result",
            r#"{"status":"done","assignedTool":"codex_cli","artifacts":[{"relPath":"RESULT.md"}]}"#,
            false,
        );
        assert!(result_done.contains("已完成"));
        assert!(result_done.contains("产物 1 份"));

        let failed = summarize_tool_call_output("dispatch_task", "该任务正在执行中", true);
        assert!(failed.starts_with("失败："));

        let requeued = summarize_tool_call_output(
            "reject_and_requeue_task",
            r#"{"requeued":true,"dispatched":true,"reworkCount":1,"maxReworks":2,"escalatedToHuman":false}"#,
            false,
        );
        assert!(requeued.contains("第 1/2 次打回返工"));
        assert!(requeued.contains("已立即派发修复"));

        let escalated = summarize_tool_call_output(
            "reject_and_requeue_task",
            r#"{"requeued":false,"reworkCount":2,"maxReworks":2,"escalatedToHuman":true}"#,
            false,
        );
        assert!(escalated.contains("升级人工复核"));
    }

    #[test]
    fn build_cloud_fallback_reply_includes_task_result_markdown() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("fallback.db")).unwrap();
        let mut task = db::Task::new(
            "拉取 develop 最新代码".into(),
            String::new(),
            Some("codex_cli".into()),
            false,
            vec![],
        );
        task.status = "done".to_string();
        task.progress = 100;
        let out_dir = runner::output_dir_for(dir.path(), &task.id);
        std::fs::create_dir_all(&out_dir).unwrap();
        std::fs::write(out_dir.join("RESULT.md"), "Already up to date.").unwrap();
        task.output_dir = Some(out_dir.to_string_lossy().to_string());
        db::insert_task(&conn, &task).unwrap();

        let reply = build_cloud_fallback_reply(&conn, dir.path(), &[task.id.clone()], &[]);
        assert!(reply.contains("拉取 develop 最新代码"));
        assert!(reply.contains("已完成"));
        assert!(reply.contains("Already up to date."));
    }

    #[test]
    fn compact_old_tool_messages_only_trims_old_large_tool_outputs() {
        let big = "x".repeat(1500);
        let mut msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "ctx" }),
            json!({ "role": "tool", "tool_call_id": "c1", "content": big.clone() }),
            json!({ "role": "assistant", "content": "mid" }),
            json!({ "role": "tool", "tool_call_id": "c2", "content": big.clone() }),
        ];
        compact_old_tool_messages(&mut msgs, 2);
        let old_c = msgs[2]["content"].as_str().unwrap();
        let recent_c = msgs[4]["content"].as_str().unwrap();
        assert!(old_c.contains("历史工具输出已压缩"));
        assert_eq!(recent_c.chars().count(), 1500);
    }

    #[test]
    fn active_task_count_ignores_chat_placeholders() {
        let mut map = HashMap::new();
        map.insert(
            "chat:reply-1".to_string(),
            RunningProc::new(0, "cloud_llm".to_string(), runner::RunKind::Mcp),
        );
        map.insert(
            "task-1".to_string(),
            RunningProc::new(123, "codex_cli".to_string(), runner::RunKind::Cli),
        );
        assert_eq!(runner::active_task_count(&map), 1);
    }

    #[tokio::test]
    async fn abort_chat_message_cascades_to_linked_tasks_and_wakes_cancel() {
        let (_dir, conn, emps) = seeded_employees();
        let group = db::seed_default_chat_group(&conn).unwrap().unwrap();
        let now = db::now_string();
        let reply = ChatMessage {
            topic_id: None,
            id: "reply-abort-1".to_string(),
            group_id: group.id.clone(),
            sender_type: "employee".to_string(),
            sender_id: emps[0].id.clone(),
            content: String::new(),
            mentions: vec![],
            reply_to_id: Some("user-abort-1".to_string()),
            linked_task_ids: vec![],
            tool_calls_log: vec![],
            attachments: vec![],
            status: "running".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let parent = ChatMessage {
            id: "user-abort-1".into(),
            sender_type: "user".into(),
            sender_id: "user".into(),
            status: "done".into(),
            reply_to_id: None,
            ..reply.clone()
        };
        db::insert_chat_message(&conn, &parent).unwrap();
        db::insert_chat_message(&conn, &reply).unwrap();

        let mut linked_task =
            db::Task::new("群聊派发子任务".into(), String::new(), None, false, vec![]);
        linked_task.status = "running".to_string();
        linked_task.source_group_id = Some(group.id.clone());
        linked_task.source_message_id = Some(reply.id.clone());
        db::insert_task(&conn, &linked_task).unwrap();

        let db_handle = Arc::new(Mutex::new(conn));
        let running = Arc::new(Mutex::new(HashMap::new()));
        let chat_proc = RunningProc::new(0, "cloud_llm".to_string(), runner::RunKind::Mcp);
        let chat_cancel = chat_proc.cancel.clone();
        let task_proc = RunningProc::new(0, "codex_cli".to_string(), runner::RunKind::Cli);
        let task_cancel = task_proc.cancel.clone();
        {
            let mut map = running.lock().unwrap();
            map.insert(format!("{RUNNING_KEY_PREFIX}{}", reply.id), chat_proc);
            map.insert(linked_task.id.clone(), task_proc);
        }

        let updated = abort_chat_message(&db_handle, &running, &reply.id)
            .expect("中止群聊消息应成功")
            .expect("应返回更新后的群聊消息");
        assert_eq!(updated.status, "cancelled");
        assert!(*chat_cancel.borrow(), "群聊取消通道应立即置 true");
        assert!(*task_cancel.borrow(), "关联后台任务取消通道应联动置 true");
        assert!(runner::is_aborted(&running, &linked_task.id));

        let saved_task = db::get_task(&db_handle.lock().unwrap(), &linked_task.id)
            .unwrap()
            .unwrap();
        assert_eq!(saved_task.status, "failed");

        // 验证排队接力取消通道与按群取消都能立即唤醒
        let relay = register_relay_cancel(&group.id, "user-queued-1");
        cancel_user_message_relay("user-queued-1");
        assert!(relay.is_cancelled());
        tokio::time::timeout(Duration::from_millis(200), relay.wait())
            .await
            .expect("已取消的接力应立即唤醒");

        let relay_group = register_relay_cancel(&group.id, "user-queued-2");
        cancel_group_relays(&group.id);
        assert!(relay_group.is_cancelled());
    }

    #[test]
    fn relay_serial_lock_key_allows_parallel_except_same_workdir_full_local_cli() {
        let (_dir, conn, emps) = seeded_employees();
        let mut group = db::seed_default_chat_group(&conn).unwrap().unwrap();
        group.default_work_dir = Some("/Users/dev/repo-a/".to_string());

        let mut cloud_emp = emps[0].clone();
        cloud_emp.runtime_mode = "cloud_llm".to_string();
        cloud_emp.permission_level = "full_local".to_string();
        assert!(
            relay_serial_lock_key(&group, &cloud_emp).is_none(),
            "cloud_llm 员工无需目录互斥锁，可直接并发"
        );

        let mut readonly_cli = emps[0].clone();
        readonly_cli.runtime_mode = "cli_agent".to_string();
        readonly_cli.permission_level = "readonly".to_string();
        assert!(
            relay_serial_lock_key(&group, &readonly_cli).is_none(),
            "只读 CLI 员工无需目录互斥锁，可直接并发"
        );

        let mut full_cli = emps[0].clone();
        full_cli.runtime_mode = "cli_agent".to_string();
        full_cli.permission_level = "full_local".to_string();
        let key1 = relay_serial_lock_key(&group, &full_cli);
        assert!(key1.is_some());

        let mut group_same = group.clone();
        group_same.default_work_dir = Some("/Users/dev/repo-a".to_string());
        assert_eq!(
            key1,
            relay_serial_lock_key(&group_same, &full_cli),
            "尾部斜杠不同的同一目录应映射到同一把目录锁"
        );

        let mut group_other = group.clone();
        group_other.default_work_dir = Some("/Users/dev/repo-b".to_string());
        assert_ne!(
            key1,
            relay_serial_lock_key(&group_other, &full_cli),
            "不同目录应映射到不同锁键以支持并行"
        );

        group.default_work_dir = None;
        full_cli.default_work_dir = None;
        assert!(
            relay_serial_lock_key(&group, &full_cli).is_none(),
            "未绑定目录时无需加目录锁"
        );
    }

    #[test]
    fn is_retryable_dispatch_conflict_matches_workdir_and_concurrency_errors() {
        assert!(is_retryable_dispatch_conflict(
            "工作目录 /tmp/proj 正被其他运行中任务（12345678）占用，请等待完成后再派发"
        ));
        assert!(is_retryable_dispatch_conflict(
            "当前并发已达上限（2），请等待运行中任务完成后再派发"
        ));
        assert!(!is_retryable_dispatch_conflict("任务不存在: missing"));
        assert!(!is_retryable_dispatch_conflict("前置任务已失败，无法派发"));
    }

    #[tokio::test]
    async fn work_dir_serial_lock_isolates_different_dirs_and_serializes_same_dir() {
        let lock_a1 = work_dir_serial_lock("workdir:/tmp/test-parallel-a");
        let lock_a2 = work_dir_serial_lock("workdir:/tmp/test-parallel-a");
        let lock_b = work_dir_serial_lock("workdir:/tmp/test-parallel-b");

        let guard_a = lock_a1.try_lock().expect("首次获取目录 A 锁应成功");
        assert!(lock_a2.try_lock().is_err(), "同一目录应互斥排队");
        let guard_b = lock_b.try_lock().expect("不同目录应互不阻塞、支持并发");
        drop(guard_b);
        drop(guard_a);
        assert!(lock_a2.try_lock().is_ok(), "释放后应可立即获取");
    }

    #[test]
    fn can_dispatch_work_dir_now_checks_cross_group_dir_and_concurrency() {
        let mut running = HashMap::new();
        running.insert(
            "chat:reply-1".to_string(),
            RunningProc::new(0, "cloud_llm".to_string(), runner::RunKind::Mcp)
                .with_work_dir(Some("/Users/dev/repo-a".to_string())),
        );
        // 群聊占位不占并发位，也不占目录写锁
        assert!(can_dispatch_work_dir_now(
            &running,
            2,
            Some("/Users/dev/repo-a")
        ));

        running.insert(
            "task-group-a".to_string(),
            RunningProc::new(101, "codex_cli".to_string(), runner::RunKind::Cli)
                .with_work_dir(Some("/Users/dev/repo-a/".to_string())),
        );
        // 同目录被其他群任务占用时不可派发；不同目录仍可派发
        assert!(!can_dispatch_work_dir_now(
            &running,
            2,
            Some("/Users/dev/repo-a")
        ));
        assert!(can_dispatch_work_dir_now(
            &running,
            2,
            Some("/Users/dev/repo-b")
        ));
        assert!(can_dispatch_work_dir_now(&running, 2, None));

        // 达到并发上限时任何目录都需等待
        running.insert(
            "task-group-b".to_string(),
            RunningProc::new(102, "codex_cli".to_string(), runner::RunKind::Cli)
                .with_work_dir(Some("/Users/dev/repo-b".to_string())),
        );
        assert!(!can_dispatch_work_dir_now(
            &running,
            2,
            Some("/Users/dev/repo-c")
        ));
        assert!(!can_dispatch_work_dir_now(&running, 2, None));

        // 释放后立即可派发
        running.remove("task-group-a");
        assert!(can_dispatch_work_dir_now(
            &running,
            2,
            Some("/Users/dev/repo-a")
        ));
    }

    #[test]
    fn extract_cli_reply_supports_antigravity_stream_json_and_response() {
        let missing = Path::new("/nonexistent/REPLY.md");

        // agy stream-json: 有最终 response 字段时优先取完整 response（不与 text_delta 重复）
        let with_response = vec![
            r#"{"event":"step_update","step_update":{"text_delta":"审查"}}"#.to_string(),
            r#"{"event":"step_update","step_update":{"text_delta":"通过"}}"#.to_string(),
            r#"{"event":"result","status":"SUCCESS","response":"审查通过，已推送。"}"#.to_string(),
        ];
        assert_eq!(
            extract_cli_reply(missing, &with_response),
            "审查通过，已推送。"
        );

        // agy stream-json: 仅输出 step_update.text_delta 时按顺序拼接
        let deltas_only = vec![
            r#"{"event":"step_update","step_update":{"text_delta":"第一段"}}"#.to_string(),
            r#"{"event":"step_update","step_update":{"text_delta":"，第二段"}}"#.to_string(),
        ];
        assert_eq!(extract_cli_reply(missing, &deltas_only), "第一段，第二段");
    }

    #[test]
    fn extract_cli_reply_deduplicates_claude_assistant_and_result_and_skips_codex_reasoning() {
        let missing = Path::new("/nonexistent/REPLY.md");

        // Claude Code stream-json --verbose 同时输出 assistant 文本与最终 result，不应重复拼接
        let claude_stream = vec![
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"你好，有什么可以帮你？"}]}}"#.to_string(),
            r#"{"type":"result","result":"你好，有什么可以帮你？"}"#.to_string(),
        ];
        assert_eq!(
            extract_cli_reply(missing, &claude_stream),
            "你好，有什么可以帮你？"
        );

        // Codex --json 中的 reasoning 内部思考不应混入最终正文，仅提取 agent_message
        let codex_stream = vec![
            r#"{"type":"item.completed","item":{"id":"i0","type":"reasoning","text":"internal thought"}}"#.to_string(),
            r#"{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"Hello! Doing great."}}"#.to_string(),
        ];
        assert_eq!(
            extract_cli_reply(missing, &codex_stream),
            "Hello! Doing great."
        );
    }

    #[test]
    fn simplify_shell_command_unwraps_shell_wrapper_and_detects_intent() {
        let raw = r#""pwsh" -Command "Get-Content outputs/chat/g1/m1/CHAT_CONTEXT.md""#;
        let (intent, detail) = simplify_shell_command(raw);
        assert_eq!(intent, "读取群聊上下文");
        assert!(detail.contains("CHAT_CONTEXT.md"));
        assert!(!detail.contains("pwsh"));

        let net_cmd = r#"/bin/zsh -lc "curl -s https://example.com/weather""#;
        let (net_intent, net_detail) = simplify_shell_command(net_cmd);
        assert_eq!(net_intent, "发起网络请求获取信息");
        assert!(net_detail.starts_with("curl -s"));
    }

    #[test]
    fn format_cli_stream_chunk_parses_codex_claude_and_hides_raw_json() {
        let turn_started = format_cli_stream_chunk(r#"{"type":"turn.started"}"#, false).unwrap();
        assert_eq!(turn_started.phase, "thinking");
        assert_eq!(turn_started.status, "running");

        let agent_msg = format_cli_stream_chunk(
            r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"我先读取群聊上下文，确认天气查询需求"}}"#,
            false,
        )
        .unwrap();
        assert_eq!(agent_msg.kind, "message");
        assert_eq!(agent_msg.status, "done");
        assert_eq!(agent_msg.step_id.as_deref(), Some("codex:item_0"));
        assert!(agent_msg.line.contains("我先读取群聊上下文"));

        let cmd_start = format_cli_stream_chunk(
            r#"{"type":"item.started","item":{"id":"item_1","type":"command_execution","command":"git status"}}"#,
            false,
        )
        .unwrap();
        assert_eq!(cmd_start.kind, "command");
        assert_eq!(cmd_start.status, "running");
        assert_eq!(cmd_start.step_id.as_deref(), Some("codex:item_1"));
        assert!(cmd_start.line.contains("Git"));

        let cmd_done = format_cli_stream_chunk(
            r#"{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"git status","exit_code":0}}"#,
            false,
        )
        .unwrap();
        assert_eq!(cmd_done.status, "done");
        assert_eq!(cmd_done.step_id.as_deref(), Some("codex:item_1"));

        let claude_tool = format_cli_stream_chunk(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tu_1","name":"Bash","input":{"command":"git status"}}]}}"#,
            false,
        )
        .unwrap();
        assert_eq!(claude_tool.kind, "command");
        assert_eq!(claude_tool.step_id.as_deref(), Some("claude:tu_1"));
        assert_eq!(claude_tool.detail.as_deref(), Some("git status"));

        let unknown_json = format_cli_stream_chunk(r#"{"foo":"bar","raw":123}"#, false);
        assert!(unknown_json.is_none());
    }

    #[test]
    fn finalize_cli_chat_reply_surfaces_stderr_and_fails_on_empty_output() {
        let missing = Path::new("/nonexistent/REPLY.md");
        let err_msg = "jetski: no output produced — a tool required the \"mcp\" permission that headless mode cannot prompt for, so it was auto-denied.";
        let stderr = vec![err_msg.to_string()];

        // 即使 exit_code == 0，只要无正文且存在 stderr，就应标记为 failed 并透出错误输出
        let (text, status) = finalize_cli_chat_reply(missing, &[], &stderr, 0);
        assert_eq!(status, "failed");
        assert!(text.contains("jetski: no output produced"));
        assert!(text.contains("无头模式工具/MCP 权限受限"));

        // 有正常正文且 exit_code == 0 时，即使有 stderr 警告也仍为 done 并返回正文
        let stdout = vec![r#"{"event":"result","response":"已整理完成。"}"#.to_string()];
        let warnings = vec!["warning: experimental feature".to_string()];
        let (ok_text, ok_status) = finalize_cli_chat_reply(missing, &stdout, &warnings, 0);
        assert_eq!(ok_status, "done");
        assert_eq!(ok_text, "已整理完成。");

        // 非零退出码且无正文时应保留 stderr 摘录并提示退出码
        let (err_text, err_status) = finalize_cli_chat_reply(missing, &[], &stderr, 2);
        assert_eq!(err_status, "failed");
        assert!(err_text.contains("jetski: no output produced"));
        assert!(err_text.contains("CLI 退出码异常（2）"));

        // Codex JSON 错误（如 401/限流）应优先透出，并过滤良性 stdin 提示
        let codex_stdout = vec![
            r#"{"type":"item.completed","item":{"id":"item_0","type":"error","message":"Under-development features enabled: chronicle"}}"#.to_string(),
            r#"{"type":"error","message":"Reconnecting... 1/2 (Selected model is at capacity.)"}"#.to_string(),
            r#"{"type":"turn.failed","error":{"message":"unexpected status 401 Unauthorized"}}"#.to_string(),
        ];
        let codex_stderr = vec!["Reading additional input from stdin...".to_string()];
        let (codex_text, codex_status) =
            finalize_cli_chat_reply(missing, &codex_stdout, &codex_stderr, 1);
        assert_eq!(codex_status, "failed");
        assert!(codex_text.contains("401 Unauthorized"));
        assert!(!codex_text.contains("Reading additional input from stdin"));
    }

    #[test]
    fn detects_cli_terminal_json_events_and_extracts_structured_errors() {
        assert!(is_cli_terminal_json_line(
            r#"{"type":"turn.completed","usage":{}}"#
        ));
        assert!(is_cli_terminal_json_line(
            r#"{"type":"turn.failed","error":{"message":"boom"}}"#
        ));
        assert!(is_cli_terminal_json_line(
            r#"{"type":"result","result":"ok"}"#
        ));
        assert!(is_cli_terminal_json_line(
            r#"{"event":"result","status":"SUCCESS"}"#
        ));
        assert!(!is_cli_terminal_json_line(r#"{"type":"turn.started"}"#));
        assert!(!is_cli_terminal_json_line("plain text"));

        let claude_err = vec![
            r#"{"type":"result","is_error":true,"result":"API Error: 400 invalid model"}"#
                .to_string(),
        ];
        assert_eq!(
            extract_cli_error_opt(&claude_err).as_deref(),
            Some("API Error: 400 invalid model")
        );

        let agy_obj_err = vec![
            r#"{"event":"result","status":"ERROR","error":{"message":"quota exceeded"}}"#
                .to_string(),
        ];
        assert_eq!(
            extract_cli_error_opt(&agy_obj_err).as_deref(),
            Some("quota exceeded")
        );
    }

    #[test]
    fn extract_cli_reply_opt_ignores_structured_error_events() {
        let missing = Path::new("/nonexistent/REPLY.md");

        // Claude Code 404 模型不存在时同时下发 is_api_error_message 与 is_error=true 的 result，
        // 不应被提取为正常正文，否则悬浮助手会把同一段错误信息渲染两遍
        let claude_api_err = vec![
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"There's an issue with the selected model (deepseek-v4.1-flash)."}]},"error":"model_not_found","is_api_error_message":true,"api_error_status":404}"#
                .to_string(),
            r#"{"type":"result","is_error":true,"api_error_status":404,"result":"There's an issue with the selected model (deepseek-v4.1-flash)."}"#
                .to_string(),
        ];
        assert!(extract_cli_reply_opt(missing, &claude_api_err).is_none());
        assert_eq!(
            extract_cli_error_opt(&claude_api_err).as_deref(),
            Some("There's an issue with the selected model (deepseek-v4.1-flash).")
        );

        // Antigravity status=ERROR 时也不应把 response 当作正常回复
        let agy_err = vec![
            r#"{"event":"result","status":"ERROR","response":"model unavailable"}"#.to_string(),
        ];
        assert!(extract_cli_reply_opt(missing, &agy_err).is_none());
        assert_eq!(
            extract_cli_error_opt(&agy_err).as_deref(),
            Some("model unavailable")
        );
    }

    #[test]
    fn finalize_cli_chat_reply_adds_actionable_hint_on_unrecognized_model() {
        let missing = Path::new("/nonexistent/REPLY.md");
        let stdout = vec![
            r#"{"type":"result","is_error":true,"api_error_status":404,"result":"There's an issue with the selected model (gpt-6.1-terra[1m])."}"#
                .to_string(),
        ];
        let stderr = vec![
            r#"[claude-code:unrecognized_model] {"model":"gpt-6.1-terra[1m]","query_source":"sdk"}"#
                .to_string(),
        ];
        let (text, status) = finalize_cli_chat_reply(missing, &stdout, &stderr, 1);
        assert_eq!(status, "failed");
        assert!(text.contains("gpt-6.1-terra[1m]"));
        assert!(text.contains("~/.claude/settings.json"));
        assert!(text.contains("CC Switch"));
    }

    #[test]
    fn fallback_cli_tools_prioritizes_configured_fallbacks_and_skips_tried_or_non_cli() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("fb.db")).unwrap();
        let bundle = config::load_config(dir.path()).unwrap();
        let claude = bundle.tools.tools.get("claude_cli").unwrap();
        let tried = HashSet::from(["claude_cli".to_string()]);
        let fallbacks = fallback_cli_tools(&conn, &bundle, claude, &tried);
        assert!(!fallbacks.is_empty());
        assert_eq!(fallbacks[0].0, "codex_cli");
        assert!(fallbacks
            .iter()
            .all(|(k, t)| k != "claude_cli" && t.mode == "cli"));
    }

    #[test]
    fn a2a_helpers_detect_silent_state_block_human_escalation_and_ping_pong_edges() {
        assert!(is_silent_reply("[[SILENT]]"));
        assert!(is_silent_reply("  [[no_action]]  "));
        assert!(!is_silent_reply("请 @qa 复核一下"));

        let raw =
            "已完成接口修复。\n[[GOAL_STATE]]\n- 已完成：支付接口\n- 下一步：联调\n[[/GOAL_STATE]]";
        assert_eq!(
            extract_goal_state_update(raw).as_deref(),
            Some("- 已完成：支付接口\n- 下一步：联调")
        );
        assert_eq!(strip_goal_state_block(raw), "已完成接口修复。");

        assert!(needs_human_attention("此处有风险，请 @用户 拍板"));
        assert!(needs_human_attention("[[NEED_HUMAN]] 请确认发布窗口"));
        assert!(!needs_human_attention("发邮件给 foo@human.com 即可"));

        let (_dir, _conn, emps) = seeded_employees();
        let first_emp = &emps[0];
        let second_emp = &emps[1];
        let mut visited = HashSet::new();
        let mention_both = format!("@{} @{} 请帮我回归", first_emp.handle, second_emp.handle);
        let first = extract_a2a_handoff_targets(&mention_both, &first_emp.id, &emps, &visited);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, second_emp.id);

        visited.insert((first_emp.id.clone(), second_emp.id.clone()));
        let mention_second = format!("@{} 再看一眼", second_emp.handle);
        let repeat = extract_a2a_handoff_targets(&mention_second, &first_emp.id, &emps, &visited);
        assert!(repeat.is_empty());

        let mention_first = format!("@{} 发现一个边界问题", first_emp.handle);
        let back = extract_a2a_handoff_targets(&mention_first, &second_emp.id, &emps, &visited);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, first_emp.id);
    }

    #[test]
    fn a2a_handoff_context_is_compact_and_skips_redundant_background() {
        let (dir, conn, emps) = seeded_employees();
        let jase = emps.iter().find(|e| e.handle == "Jase").unwrap();
        let xiaoshi = emps.iter().find(|e| e.handle == "晓诗").unwrap();
        let group = db::seed_default_chat_group(&conn).unwrap().unwrap();
        let now = db::now_string();

        let history: Vec<ChatMessage> = (0..6)
            .map(|i| ChatMessage {
                topic_id: None,
                id: format!("h-{i}"),
                group_id: group.id.clone(),
                sender_type: "employee".to_string(),
                sender_id: jase.id.clone(),
                content: format!("hist-marker-{i}: {}", "x".repeat(1200)),
                mentions: vec![],
                reply_to_id: None,
                linked_task_ids: vec![],
                tool_calls_log: vec![],
                attachments: vec![],
                status: "done".to_string(),
                created_at: now.clone(),
                updated_at: now.clone(),
            })
            .collect();

        let trigger = ChatMessage {
            topic_id: None,
            id: "trigger-a2a".to_string(),
            group_id: group.id.clone(),
            sender_type: "employee".to_string(),
            sender_id: jase.id.clone(),
            content: "@晓诗 请验收本次改动".to_string(),
            mentions: vec![xiaoshi.id.clone()],
            reply_to_id: None,
            linked_task_ids: vec![],
            tool_calls_log: vec![],
            attachments: vec![],
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let map: HashMap<String, DigitalEmployee> =
            emps.iter().map(|e| (e.id.clone(), e.clone())).collect();
        let endpoint = format!("http://{}:{}/mcp", "127.0.0.1", 18765);

        let hop0 = build_chat_context_md_for_hop(
            &conn,
            dir.path(),
            &endpoint,
            &group,
            xiaoshi,
            &trigger,
            &history,
            &map,
            None,
            3,
            None,
            0,
        );
        assert!(hop0.contains("hist-marker-0:"));
        assert!(!hop0.contains("A2A 第 1 跳增量交接"));

        let hop1 = build_chat_context_md_for_hop(
            &conn,
            dir.path(),
            &endpoint,
            &group,
            xiaoshi,
            &trigger,
            &history,
            &map,
            None,
            3,
            None,
            1,
        );
        assert!(hop1.contains("A2A 第 1 跳增量交接"));
        assert!(!hop1.contains("hist-marker-0:"));
        assert!(!hop1.contains("hist-marker-1:"));
        assert!(hop1.contains("hist-marker-2:"));
        assert!(hop1.contains("hist-marker-5:"));
        assert!(hop1.contains("…（历史消息已截断）"));
        assert!(!hop1.contains("## 项目长期记忆（MEMORY.md）"));
        assert!(!hop1.contains("## 个人工作画像与偏好"));
        assert!(!hop1.contains("## 相关知识库 / 会议文档"));
    }

    #[test]
    fn build_chat_context_recalls_semantic_memories_and_bumps_hits() {
        let (dir, conn, emps) = seeded_employees();
        let emp = &emps[0];
        let group = db::seed_default_chat_group(&conn).unwrap().unwrap();
        let (mem, _) = db::upsert_memory_item(
            &conn,
            "rule",
            "",
            "发布前检查",
            "发布前必须先跑 cargo clippy --all-targets -- -D warnings 防止 CI 失败",
            vec![],
            0.95,
            "active",
        )
        .unwrap();
        let now = db::now_string();
        let user_msg = ChatMessage {
            topic_id: None,
            id: "msg-mem-1".to_string(),
            group_id: group.id.clone(),
            sender_type: "user".to_string(),
            sender_id: "user".to_string(),
            content: "帮我核对一下发布前 clippy 检查清单".to_string(),
            mentions: vec![emp.id.clone()],
            reply_to_id: None,
            linked_task_ids: vec![],
            tool_calls_log: vec![],
            attachments: vec![],
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let map: HashMap<String, DigitalEmployee> =
            emps.iter().map(|e| (e.id.clone(), e.clone())).collect();
        let endpoint = format!("http://{}:{}/mcp", "127.0.0.1", 18765);

        let ctx = build_chat_context_md_for_hop(
            &conn,
            dir.path(),
            &endpoint,
            &group,
            emp,
            &user_msg,
            std::slice::from_ref(&user_msg),
            &map,
            None,
            3,
            None,
            0,
        );
        assert!(ctx.contains("## 历史沉淀经验与避坑约束（司南自动召回）"));
        assert!(ctx.contains("cargo clippy --all-targets -- -D warnings"));
        let updated = db::list_memory_items(&conn, None, Some("active"), 10)
            .unwrap()
            .into_iter()
            .find(|m| m.id == mem.id)
            .unwrap();
        assert_eq!(updated.hit_count, 1);
        assert!(updated.last_hit_at.is_some());
    }
}
