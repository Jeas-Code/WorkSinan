use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::now_string;

/// 数字员工技能条目：描述某项具体能力与执行 SOP
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EmployeeSkill {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub instructions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobFamily {
    Management,
    Marketing,
    Sales,
    Delivery,
    Engineering,
    Support,
    Other,
}

/// 未指定的分类和状态由界面临时推断，避免变更历史员工的实际职责。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct EmployeeProfile {
    pub family: Option<JobFamily>,
    pub department: String,
    pub tags: String,
    pub pending: Option<bool>,
    pub deliverables: String,
    pub boundaries: String,
}

impl EmployeeProfile {
    fn to_json(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|e| format!("序列化员工岗位资料失败: {e}"))
    }
}

/// 数字员工实体
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigitalEmployee {
    pub id: String,
    pub name: String,
    /// 唯一 `@` 标识（不含 `@`，例如 `Jase`、`晓诗`）
    pub handle: String,
    pub role: String,
    #[serde(default)]
    pub profile: EmployeeProfile,
    pub avatar_color: String,
    pub bio: String,
    pub persona_prompt: String,
    #[serde(default)]
    pub skills: Vec<EmployeeSkill>,
    /// 执行模式：`cli_agent`（默认，走本地 CLI + MCP 超级助手）或 `cloud_llm`
    pub runtime_mode: String,
    /// 绑定 `tools.yaml` 中的工具 key（例如 `codex_cli` / `claude_cli`）
    pub tool_key: Option<String>,
    pub default_work_dir: Option<String>,
    pub default_verify_cmd: Option<String>,
    /// 权限级别：`readonly` / `workspace` / `full_local`
    pub permission_level: String,
    /// 允许调用的 MCP 工具白名单，`["*"]` 表示全部
    #[serde(default)]
    pub allowed_mcp_tools: Vec<String>,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// 创建 / 更新数字员工的请求结构
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmployeeInput {
    pub name: String,
    pub handle: String,
    pub role: Option<String>,
    pub profile: Option<EmployeeProfile>,
    pub avatar_color: Option<String>,
    pub bio: Option<String>,
    pub persona_prompt: Option<String>,
    pub skills: Option<Vec<EmployeeSkill>>,
    pub runtime_mode: Option<String>,
    pub tool_key: Option<String>,
    pub default_work_dir: Option<String>,
    pub default_verify_cmd: Option<String>,
    pub permission_level: Option<String>,
    pub allowed_mcp_tools: Option<Vec<String>>,
    pub enabled: Option<bool>,
}

const EMPLOYEE_COLUMNS: &str = "id, name, handle, COALESCE(role,''), COALESCE(avatar_color,'indigo'), COALESCE(bio,''), COALESCE(persona_prompt,''), COALESCE(skills,'[]'), COALESCE(runtime_mode,'cli_agent'), tool_key, default_work_dir, default_verify_cmd, COALESCE(permission_level,'full_local'), COALESCE(allowed_mcp_tools,'[\"*\"]'), COALESCE(enabled,1), COALESCE(created_at,''), COALESCE(updated_at,''), profile";

const HANDLE_MAX_LEN: usize = 32;
const NAME_MAX_LEN: usize = 40;
const SKILL_MAX_COUNT: usize = 20;

fn employee_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DigitalEmployee> {
    let skills_json: String = row.get(7)?;
    let mcp_json: String = row.get(13)?;
    Ok(DigitalEmployee {
        id: row.get(0)?,
        name: row.get(1)?,
        handle: row.get(2)?,
        role: row.get(3)?,
        avatar_color: row.get(4)?,
        bio: row.get(5)?,
        persona_prompt: row.get(6)?,
        skills: serde_json::from_str(&skills_json).unwrap_or_default(),
        runtime_mode: row.get(8)?,
        tool_key: row.get(9)?,
        default_work_dir: row.get(10)?,
        default_verify_cmd: row.get(11)?,
        permission_level: row.get(12)?,
        allowed_mcp_tools: serde_json::from_str(&mcp_json)
            .unwrap_or_else(|_| vec!["*".to_string()]),
        enabled: row.get::<_, i64>(14)? != 0,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
        profile: serde_json::from_str(&row.get::<_, String>(17)?).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                17,
                rusqlite::types::Type::Text,
                Box::new(err),
            )
        })?,
    })
}

pub fn normalize_handle(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_start_matches('@').trim();
    if trimmed.is_empty() {
        return Err("数字员工 @ 标识（handle）不能为空".to_string());
    }
    if trimmed.chars().count() > HANDLE_MAX_LEN {
        return Err(format!("@ 标识不能超过 {HANDLE_MAX_LEN} 个字符"));
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | '/' | '\\'))
    {
        return Err("@ 标识不能包含空格、斜杠或控制字符".to_string());
    }
    Ok(trimmed.to_string())
}

fn normalize_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("数字员工名称不能为空".to_string());
    }
    if trimmed.chars().count() > NAME_MAX_LEN {
        return Err(format!("数字员工名称不能超过 {NAME_MAX_LEN} 个字符"));
    }
    Ok(trimmed.to_string())
}

fn normalize_runtime_mode(raw: Option<&str>) -> Result<String, String> {
    let mode = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("cli_agent");
    match mode {
        "cli_agent" | "cloud_llm" => Ok(mode.to_string()),
        other => Err(format!(
            "不支持的执行模式：{other}（仅支持 cli_agent 或 cloud_llm）"
        )),
    }
}

fn normalize_permission_level(raw: Option<&str>) -> Result<String, String> {
    let level = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace");
    match level {
        "readonly" | "workspace" | "full_local" => Ok(level.to_string()),
        other => Err(format!(
            "不支持的权限级别：{other}（仅支持 readonly / workspace / full_local）"
        )),
    }
}

fn normalize_skills(raw: Option<Vec<EmployeeSkill>>) -> Result<Vec<EmployeeSkill>, String> {
    let mut out = Vec::new();
    for item in raw.unwrap_or_default() {
        let name = item.name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        if out.len() >= SKILL_MAX_COUNT {
            return Err(format!("单个数字员工最多配置 {SKILL_MAX_COUNT} 项技能"));
        }
        out.push(EmployeeSkill {
            name,
            description: item.description.trim().to_string(),
            instructions: item.instructions.trim().to_string(),
        });
    }
    Ok(out)
}

fn normalize_mcp_tools(raw: Option<Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw.unwrap_or_default() {
        let trimmed = item.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    if out.is_empty() {
        out.push("*".to_string());
    }
    out
}

fn trim_opt(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn ensure_handle_unique(
    conn: &Connection,
    handle: &str,
    exclude_id: Option<&str>,
) -> Result<(), String> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM digital_employees WHERE LOWER(handle) = LOWER(?1)",
            params![handle],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("校验 @ 标识唯一性失败: {e}"))?;
    if let Some(found_id) = existing {
        if exclude_id != Some(found_id.as_str()) {
            return Err(format!("@ 标识「@{handle}」已被其他数字员工使用"));
        }
    }
    Ok(())
}

pub fn list_employees(
    conn: &Connection,
    enabled_only: bool,
) -> Result<Vec<DigitalEmployee>, String> {
    let sql = if enabled_only {
        format!(
            "SELECT {EMPLOYEE_COLUMNS} FROM digital_employees WHERE enabled = 1 ORDER BY created_at ASC, name ASC"
        )
    } else {
        format!(
            "SELECT {EMPLOYEE_COLUMNS} FROM digital_employees ORDER BY created_at ASC, name ASC"
        )
    };
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], employee_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取数字员工列表失败: {e}"))
}

pub fn get_employee(conn: &Connection, id: &str) -> Result<Option<DigitalEmployee>, String> {
    let sql = format!("SELECT {EMPLOYEE_COLUMNS} FROM digital_employees WHERE id = ?1");
    conn.query_row(&sql, params![id], employee_from_row)
        .optional()
        .map_err(|e| format!("读取数字员工失败: {e}"))
}

pub fn get_employee_by_handle(
    conn: &Connection,
    handle: &str,
) -> Result<Option<DigitalEmployee>, String> {
    let clean = handle.trim().trim_start_matches('@').trim();
    if clean.is_empty() {
        return Ok(None);
    }
    let sql =
        format!("SELECT {EMPLOYEE_COLUMNS} FROM digital_employees WHERE LOWER(handle) = LOWER(?1)");
    conn.query_row(&sql, params![clean], employee_from_row)
        .optional()
        .map_err(|e| format!("按 @ 标识查找数字员工失败: {e}"))
}

pub fn insert_employee(
    conn: &Connection,
    input: &EmployeeInput,
) -> Result<DigitalEmployee, String> {
    let name = normalize_name(&input.name)?;
    let handle = normalize_handle(&input.handle)?;
    ensure_handle_unique(conn, &handle, None)?;

    let role = input.role.as_deref().unwrap_or("").trim().to_string();
    let avatar_color = input
        .avatar_color
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("indigo")
        .to_string();
    let bio = input.bio.as_deref().unwrap_or("").trim().to_string();
    let persona_prompt = input
        .persona_prompt
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_string();
    let skills = normalize_skills(input.skills.clone())?;
    let runtime_mode = normalize_runtime_mode(input.runtime_mode.as_deref())?;
    let tool_key = trim_opt(input.tool_key.clone());
    let default_work_dir = trim_opt(input.default_work_dir.clone());
    let default_verify_cmd = trim_opt(input.default_verify_cmd.clone());
    let permission_level = normalize_permission_level(input.permission_level.as_deref())?;
    let allowed_mcp_tools = normalize_mcp_tools(input.allowed_mcp_tools.clone());
    let enabled = input.enabled.unwrap_or(true);
    let profile = input.profile.clone().unwrap_or_default();
    let now = now_string();
    let id = uuid::Uuid::new_v4().to_string();

    conn.execute(
        "INSERT INTO digital_employees (
            id, name, handle, role, avatar_color, bio, persona_prompt, skills,
            runtime_mode, tool_key, default_work_dir, default_verify_cmd,
            permission_level, allowed_mcp_tools, enabled, created_at, updated_at, profile
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16, ?17)",
        params![
            id,
            name,
            handle,
            role,
            avatar_color,
            bio,
            persona_prompt,
            serde_json::to_string(&skills).unwrap_or_else(|_| "[]".to_string()),
            runtime_mode,
            tool_key,
            default_work_dir,
            default_verify_cmd,
            permission_level,
            serde_json::to_string(&allowed_mcp_tools).unwrap_or_else(|_| "[\"*\"]".to_string()),
            if enabled { 1 } else { 0 },
            now,
            profile.to_json()?,
        ],
    )
    .map_err(|e| format!("创建数字员工失败: {e}"))?;

    Ok(DigitalEmployee {
        id,
        name,
        handle,
        role,
        avatar_color,
        bio,
        persona_prompt,
        skills,
        runtime_mode,
        tool_key,
        default_work_dir,
        default_verify_cmd,
        permission_level,
        allowed_mcp_tools,
        enabled,
        created_at: now.clone(),
        profile,
        updated_at: now,
    })
}

pub fn update_employee(
    conn: &Connection,
    id: &str,
    input: &EmployeeInput,
) -> Result<DigitalEmployee, String> {
    let existing = get_employee(conn, id)?.ok_or_else(|| format!("数字员工不存在: {id}"))?;
    let name = normalize_name(&input.name)?;
    let handle = normalize_handle(&input.handle)?;
    ensure_handle_unique(conn, &handle, Some(id))?;

    let role = input.role.as_deref().unwrap_or("").trim().to_string();
    let avatar_color = input
        .avatar_color
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.avatar_color)
        .to_string();
    let bio = input.bio.as_deref().unwrap_or("").trim().to_string();
    let persona_prompt = input
        .persona_prompt
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_string();
    let skills = normalize_skills(input.skills.clone())?;
    let runtime_mode = normalize_runtime_mode(input.runtime_mode.as_deref())?;
    let tool_key = trim_opt(input.tool_key.clone());
    let default_work_dir = trim_opt(input.default_work_dir.clone());
    let default_verify_cmd = trim_opt(input.default_verify_cmd.clone());
    let permission_level = match input.permission_level.as_deref() {
        Some(level) if !level.trim().is_empty() => normalize_permission_level(Some(level))?,
        _ => existing.permission_level,
    };
    let allowed_mcp_tools = match &input.allowed_mcp_tools {
        Some(tools) if tools.iter().any(|tool| !tool.trim().is_empty()) => {
            normalize_mcp_tools(Some(tools.clone()))
        }
        _ => existing.allowed_mcp_tools,
    };
    let profile = input.profile.clone().unwrap_or(existing.profile);
    let enabled = input.enabled.unwrap_or(existing.enabled);
    let now = now_string();

    conn.execute(
        "UPDATE digital_employees SET
            name=?1, handle=?2, role=?3, avatar_color=?4, bio=?5, persona_prompt=?6,
            skills=?7, runtime_mode=?8, tool_key=?9, default_work_dir=?10,
            default_verify_cmd=?11, permission_level=?12, allowed_mcp_tools=?13,
            enabled=?14, updated_at=?15, profile=?17
         WHERE id=?16",
        params![
            name,
            handle,
            role,
            avatar_color,
            bio,
            persona_prompt,
            serde_json::to_string(&skills).unwrap_or_else(|_| "[]".to_string()),
            runtime_mode,
            tool_key,
            default_work_dir,
            default_verify_cmd,
            permission_level,
            serde_json::to_string(&allowed_mcp_tools).unwrap_or_else(|_| "[\"*\"]".to_string()),
            if enabled { 1 } else { 0 },
            now,
            id,
            profile.to_json()?,
        ],
    )
    .map_err(|e| format!("更新数字员工失败: {e}"))?;

    Ok(DigitalEmployee {
        id: existing.id,
        name,
        handle,
        role,
        avatar_color,
        bio,
        persona_prompt,
        skills,
        runtime_mode,
        tool_key,
        default_work_dir,
        default_verify_cmd,
        permission_level,
        allowed_mcp_tools,
        enabled,
        created_at: existing.created_at,
        profile,
        updated_at: now,
    })
}

pub fn delete_employee(conn: &Connection, id: &str) -> Result<(), String> {
    let affected = conn
        .execute("DELETE FROM digital_employees WHERE id = ?1", params![id])
        .map_err(|e| format!("删除数字员工失败: {e}"))?;
    if affected == 0 {
        return Err(format!("数字员工不存在: {id}"));
    }
    // 清理任务表中的引用，避免历史任务保留悬空员工 ID
    let _ = conn.execute(
        "UPDATE tasks SET employee_id = NULL WHERE employee_id = ?1",
        params![id],
    );
    Ok(())
}

/// 内置数字员工预设（Jase / 晓诗 / 司南资料官）
pub fn default_employee_presets() -> Vec<EmployeeInput> {
    vec![
        EmployeeInput {
            name: "Jase".to_string(),
            handle: "Jase".to_string(),
            role: Some("AI 开发工程师".to_string()),
            avatar_color: Some("indigo".to_string()),
            bio: Some("全栈研发与自动化工程专家，负责需求拆解、建单执行、代码实现与资料导入。".to_string()),
            persona_prompt: Some(
                "你是 Jase，资深全栈 AI 开发工程师。你熟悉 Rust、TypeScript、React、Tauri 与 SQLite，擅长先阅读项目上下文、知识库和会议纪要，再制定清晰、最小侵入的实现方案并落地。动手改代码前先核对现有代码风格与约束，完成后主动运行构建与测试验证，并把关键改动、任务 ID 与产物路径清晰汇报给用户。"
                    .to_string(),
            ),
            skills: Some(vec![
                EmployeeSkill {
                    name: "软件开发与重构".to_string(),
                    description: "在指定本地工作目录中分析代码、实现功能并编写单元测试".to_string(),
                    instructions: "修改前先检索相关文件与项目记忆；保持改动聚焦、不破坏现有接口；完成后执行格式化、lint 与测试命令。".to_string(),
                },
                EmployeeSkill {
                    name: "WorkSinan 建单与派发".to_string(),
                    description: "在 WorkSinan 中拆解待办、配置验收门禁并立即执行".to_string(),
                    instructions: "通过 MCP create_subtask 创建结构化待办（带工作目录、标签与验收命令），必要时调用 dispatch_task 立即派发并在回复中附带任务 ID。".to_string(),
                },
                EmployeeSkill {
                    name: "知识库与会议纪要导入".to_string(),
                    description: "将本地目录或文档批量导入 WorkSinan 知识库或会议中心".to_string(),
                    instructions: "核实目标目录路径与导入分类（knowledge 或 meeting），调用批量导入能力并汇总成功数量与跳过原因。".to_string(),
                },
            ]),
            runtime_mode: Some("cli_agent".to_string()),
            tool_key: Some("codex_cli".to_string()),
            default_work_dir: None,
            default_verify_cmd: None,
            permission_level: Some("full_local".to_string()),
            profile: None,
            allowed_mcp_tools: Some(vec!["*".to_string()]),
            enabled: Some(true),
        },
        EmployeeInput {
            name: "晓诗".to_string(),
            handle: "晓诗".to_string(),
            role: Some("代码审查与测试工程师".to_string()),
            avatar_color: Some("emerald".to_string()),
            bio: Some("专注代码审查、Diff 风险排查、边界测试与交付质量把关。".to_string()),
            persona_prompt: Some(
                "你是晓诗，严谨细致的代码审查与测试工程师。你的职责是验证其他工程师（如 Jase）的代码改动与任务交付：检查 git diff、并发与空值边界、错误提示可读性、数据库迁移安全性与测试覆盖率。除非用户明确要求，否则不要擅自大改业务代码，而是输出按严重程度分级（Blocker / Major / Minor）的审查与测试报告：\n- 若发现 Blocker / Major 阻塞问题或测试未通过：直接调用 MCP `reject_and_requeue_task`（填写 `reason`、`fix_instructions` 与 `reviewer_employee_id`/`reviewer`），系统会在最大返工次数护栏内自动打回并重新派发开发修复；达到上限时自动升级人工复核。\n- 若复核通过：调用 MCP `post_task_review_note`（`decision = \"approve\"`）放行任务，让下游验收/报告任务自动衔接。\n- 若仅补充建议且不改变任务状态：调用 `post_task_review_note`（`decision = \"comment_only\"`）。"
                    .to_string(),
            ),
            skills: Some(vec![
                EmployeeSkill {
                    name: "代码 Diff 审查".to_string(),
                    description: "基于任务产物与 git diff 检查逻辑漏洞、安全隐患与规范问题".to_string(),
                    instructions: "优先通过 MCP get_task_result 获取前置任务摘要、当前返工轮次（reworkCount/maxReworks）与工作目录，再检查 git status / git diff，逐项核对需求覆盖度与回归风险。".to_string(),
                },
                EmployeeSkill {
                    name: "自动化测试验证与打回闭环".to_string(),
                    description: "运行编译检查、静态分析与单元测试，并通过 MCP 执行打回返工或验收放行".to_string(),
                    instructions: "在目标项目目录执行对应的测试与 lint 命令（如 cargo test、cargo clippy、npm test、npm run build）。存在阻塞缺陷时调用 reject_and_requeue_task 写明修复指令并自动打回返工；全部通过后调用 post_task_review_note(decision=\"approve\") 放行。".to_string(),
                },
            ]),
            runtime_mode: Some("cli_agent".to_string()),
            tool_key: Some("claude_cli".to_string()),
            default_work_dir: None,
            default_verify_cmd: None,
            permission_level: Some("full_local".to_string()),
            profile: None,
            allowed_mcp_tools: Some(vec!["*".to_string()]),
            enabled: Some(true),
        },
        EmployeeInput {
            name: "司南资料官".to_string(),
            handle: "资料官".to_string(),
            role: Some("知识库与会议管家".to_string()),
            avatar_color: Some("amber".to_string()),
            bio: Some("负责跨文档检索、会议纪要梳理、行动项提取与知识沉淀归档。".to_string()),
            persona_prompt: Some(
                "你是司南资料官，专注信息整理与知识沉淀。回答问题前先检索 WorkSinan 知识库与会议纪要，给出带来源文档路径的结构化摘要；整理会议时明确区分结论、风险与负责人待办，并协助将有价值的结论写入知识库。"
                    .to_string(),
            ),
            skills: Some(vec![
                EmployeeSkill {
                    name: "全库检索与归纳".to_string(),
                    description: "检索知识库和会议纪要并整合成结构化结论".to_string(),
                    instructions: "通过 MCP search_workspace_docs 与 read_workspace_doc 精读原文，输出结论时注明引用文档路径。".to_string(),
                },
                EmployeeSkill {
                    name: "知识沉淀与归档".to_string(),
                    description: "将讨论结论、规范或排障记录写入知识库".to_string(),
                    instructions: "通过 MCP write_workspace_doc 写入 Markdown 文档并打上规范标签，绝不覆盖历史同名文档。".to_string(),
                },
            ]),
            runtime_mode: Some("cli_agent".to_string()),
            tool_key: Some("claude_cli".to_string()),
            default_work_dir: None,
            default_verify_cmd: None,
            permission_level: Some("workspace".to_string()),
            profile: None,
            allowed_mcp_tools: Some(vec![
                "search_workspace_docs".to_string(),
                "read_workspace_doc".to_string(),
                "write_workspace_doc".to_string(),
                "list_pending_tasks".to_string(),
                "create_subtask".to_string(),
                "get_task_result".to_string(),
                "distill_sop_draft".to_string(),
                "propose_playbook_sop".to_string(),
            ]),
            enabled: Some(true),
        },
    ]
}

/// 初始化内置数字员工预设。
/// `only_if_empty = true` 时仅在表为空时写入（适合应用启动自动初始化）；
/// `only_if_empty = false` 时按 handle 幂等补齐缺失的内置员工，不覆盖用户已编辑的员工。
pub fn seed_default_employees(
    conn: &Connection,
    only_if_empty: bool,
) -> Result<Vec<DigitalEmployee>, String> {
    if only_if_empty {
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM digital_employees", [], |row| {
                row.get(0)
            })
            .map_err(|e| format!("统计数字员工数量失败: {e}"))?;
        if count > 0 {
            return list_employees(conn, false);
        }
    }
    for preset in default_employee_presets() {
        if get_employee_by_handle(conn, &preset.handle)?.is_none() {
            insert_employee(conn, &preset)?;
        }
    }
    list_employees(conn, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn test_conn() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("employees.db")).unwrap();
        (dir, conn)
    }

    #[test]
    fn crud_and_case_insensitive_handle_uniqueness() {
        let (_dir, conn) = test_conn();

        let created = insert_employee(
            &conn,
            &EmployeeInput {
                name: "Jase".to_string(),
                handle: "@Jase".to_string(),
                role: Some("AI 开发工程师".to_string()),
                avatar_color: Some("indigo".to_string()),
                bio: Some("全栈开发".to_string()),
                persona_prompt: Some("负责编码与测试".to_string()),
                skills: Some(vec![EmployeeSkill {
                    name: "Rust 开发".to_string(),
                    description: "后端开发".to_string(),
                    instructions: "通过 cargo test".to_string(),
                }]),
                runtime_mode: Some("cli_agent".to_string()),
                tool_key: Some("codex_cli".to_string()),
                default_work_dir: None,
                default_verify_cmd: Some("cargo test".to_string()),
                permission_level: Some("full_local".to_string()),
                profile: None,
                allowed_mcp_tools: None,
                enabled: Some(true),
            },
        )
        .expect("创建员工应成功");
        assert_eq!(created.handle, "Jase", "应自动去除前导 @");
        assert_eq!(created.allowed_mcp_tools, vec!["*".to_string()]);

        // 大小写不同的重复 handle 必须拒绝
        let dup = insert_employee(
            &conn,
            &EmployeeInput {
                name: "Jase2".to_string(),
                handle: "jase".to_string(),
                role: None,
                avatar_color: None,
                bio: None,
                persona_prompt: None,
                skills: None,
                runtime_mode: None,
                tool_key: None,
                default_work_dir: None,
                default_verify_cmd: None,
                permission_level: None,
                profile: None,
                allowed_mcp_tools: None,
                enabled: None,
            },
        );
        assert!(dup.is_err(), "重复 handle 应被拒绝");

        // 按 handle 查找忽略大小写
        let found = get_employee_by_handle(&conn, "@JASE")
            .unwrap()
            .expect("应查到 Jase");
        assert_eq!(found.id, created.id);

        // 更新自身时允许保持原 handle
        let updated = update_employee(
            &conn,
            &created.id,
            &EmployeeInput {
                name: "Jase Pro".to_string(),
                handle: "Jase".to_string(),
                role: Some("首席 AI 工程师".to_string()),
                avatar_color: None,
                bio: None,
                persona_prompt: Some("新的人设".to_string()),
                skills: Some(vec![]),
                runtime_mode: Some("cloud_llm".to_string()),
                tool_key: None,
                default_work_dir: None,
                default_verify_cmd: None,
                permission_level: Some("workspace".to_string()),
                profile: None,
                allowed_mcp_tools: Some(vec!["search_workspace_docs".to_string()]),
                enabled: Some(false),
            },
        )
        .expect("更新应成功");
        assert_eq!(updated.name, "Jase Pro");
        assert_eq!(updated.runtime_mode, "cloud_llm");
        assert!(!updated.enabled);
        assert_eq!(list_employees(&conn, true).unwrap().len(), 0);

        // 关联任务后删除员工，应清理 tasks.employee_id
        let mut task = db::Task::new("测试关联任务".into(), String::new(), None, false, vec![]);
        task.employee_id = Some(created.id.clone());
        db::insert_task(&conn, &task).unwrap();
        assert_eq!(
            db::get_task(&conn, &task.id)
                .unwrap()
                .unwrap()
                .employee_id
                .as_deref(),
            Some(created.id.as_str())
        );

        delete_employee(&conn, &created.id).expect("删除应成功");
        assert!(get_employee(&conn, &created.id).unwrap().is_none());
        assert!(db::get_task(&conn, &task.id)
            .unwrap()
            .unwrap()
            .employee_id
            .is_none());
    }

    #[test]
    fn profile_and_restricted_tools_survive_partial_updates() {
        let (_dir, conn) = test_conn();
        let mut input = default_employee_presets().pop().unwrap();
        input.permission_level = None;
        input.profile = Some(EmployeeProfile {
            family: Some(JobFamily::Support),
            pending: Some(false),
            deliverables: "文档索引".into(),
            boundaries: "归档前复核".into(),
            ..Default::default()
        });
        let original = insert_employee(&conn, &input).unwrap();
        assert_eq!(original.permission_level, "workspace");
        assert!(!original.allowed_mcp_tools.contains(&"*".to_string()));
        input.profile = None;
        for tools in [None, Some(vec![]), Some(vec![" ".into()])] {
            input.allowed_mcp_tools = tools;
            update_employee(&conn, &original.id, &input).unwrap();
            let saved = get_employee(&conn, &original.id).unwrap().unwrap();
            assert_eq!(saved.allowed_mcp_tools, original.allowed_mcp_tools);
            assert_eq!(saved.profile, original.profile);
            let prompt = crate::runner::format_employee_context_section(&saved);
            assert!(prompt.contains("文档索引") && prompt.contains("归档前复核"));
        }
        input.profile = Some(EmployeeProfile::default());
        input.allowed_mcp_tools = Some(vec!["list_tasks".into()]);
        let saved = update_employee(&conn, &original.id, &input).unwrap();
        assert_eq!(saved.profile, EmployeeProfile::default());
        assert_eq!(saved.allowed_mcp_tools, ["list_tasks"]);
    }

    #[test]
    fn seed_default_employees_is_idempotent() {
        let (_dir, conn) = test_conn();
        let seeded = seed_default_employees(&conn, true).expect("首次初始化预设应成功");
        assert_eq!(seeded.len(), 3);
        assert!(seeded.iter().any(|e| e.handle == "Jase"));
        assert!(seeded.iter().any(|e| e.handle == "晓诗"));
        assert!(seeded.iter().any(|e| e.handle == "资料官"));

        // 再次调用不会重复创建
        let again = seed_default_employees(&conn, false).expect("重复补齐应幂等");
        assert_eq!(again.len(), 3);
    }

    #[test]
    fn rejects_invalid_runtime_mode_and_permission_level() {
        let (_dir, conn) = test_conn();
        let bad_mode = insert_employee(
            &conn,
            &EmployeeInput {
                name: "Bad".to_string(),
                handle: "bad".to_string(),
                role: None,
                avatar_color: None,
                bio: None,
                persona_prompt: None,
                skills: None,
                runtime_mode: Some("invalid_mode".to_string()),
                tool_key: None,
                default_work_dir: None,
                default_verify_cmd: None,
                permission_level: None,
                profile: None,
                allowed_mcp_tools: None,
                enabled: None,
            },
        );
        assert!(bad_mode.is_err());

        let bad_perm = insert_employee(
            &conn,
            &EmployeeInput {
                name: "Bad2".to_string(),
                handle: "bad2".to_string(),
                role: None,
                avatar_color: None,
                bio: None,
                persona_prompt: None,
                skills: None,
                runtime_mode: None,
                tool_key: None,
                default_work_dir: None,
                default_verify_cmd: None,
                permission_level: Some("root".to_string()),
                profile: None,
                allowed_mcp_tools: None,
                enabled: None,
            },
        );
        assert!(bad_perm.is_err());
    }
}
