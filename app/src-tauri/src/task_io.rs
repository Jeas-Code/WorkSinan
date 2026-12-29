use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::db::{self, Task};

/// 导入文件大小上限：10 MB，避免误选超大文件卡死主进程
const MAX_IMPORT_BYTES: u64 = 10 * 1024 * 1024;
/// 单次最多导入任务数，避免异常文件瞬间塞满数据库
const MAX_IMPORT_TASKS: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskExportFormat {
    Json,
    Csv,
    Markdown,
}

impl TaskExportFormat {
    pub fn from_hint(format: Option<&str>, path: &Path) -> Result<Self, String> {
        if let Some(raw) = format.map(str::trim).filter(|s| !s.is_empty()) {
            return match raw.to_ascii_lowercase().as_str() {
                "json" => Ok(Self::Json),
                "csv" => Ok(Self::Csv),
                "md" | "markdown" => Ok(Self::Markdown),
                other => Err(format!(
                    "不支持的导出格式：{other}，可选 json / csv / markdown"
                )),
            };
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "json" => Ok(Self::Json),
            "csv" => Ok(Self::Csv),
            "md" | "markdown" => Ok(Self::Markdown),
            _ => Ok(Self::Json),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
            Self::Markdown => "markdown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskExportResult {
    pub path: String,
    pub format: String,
    pub exported_count: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskImportOptions {
    /// 跳过与现有任务 ID 或「标题+描述」完全一致的重复项（默认 true）
    #[serde(default = "default_true")]
    pub skip_duplicates: bool,
    /// 是否保留原任务状态（默认 false，全部作为待办导入；即使开启，running 也会安全复位为 todo）
    #[serde(default)]
    pub preserve_status: bool,
}

fn default_true() -> bool {
    true
}

impl Default for TaskImportOptions {
    fn default() -> Self {
        Self {
            skip_duplicates: true,
            preserve_status: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskImportSkipped {
    pub index: usize,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskImportResult {
    pub format: String,
    pub total: usize,
    pub imported: usize,
    pub skipped: Vec<TaskImportSkipped>,
}

/// 可移植的任务序列化结构：剔除本机绝对产物路径、附件指针与运行期内部状态，
/// 便于跨机器备份与迁移。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortableTask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default, alias = "assigned_tool")]
    assigned_tool: Option<String>,
    #[serde(default, alias = "auto_run")]
    auto_run: bool,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default, alias = "work_dir")]
    work_dir: Option<String>,
    #[serde(default)]
    priority: i64,
    #[serde(default, alias = "depends_on")]
    depends_on: Vec<String>,
    #[serde(default)]
    weak_depends_on: Vec<String>,
    #[serde(default, alias = "verify_cmd")]
    verify_cmd: Option<String>,
    #[serde(default, alias = "auto_approve")]
    auto_approve: bool,
    #[serde(default, alias = "max_retries")]
    max_retries: i64,
    #[serde(default, alias = "context_doc_ids")]
    context_doc_ids: Vec<String>,
    #[serde(default, alias = "review_note")]
    review_note: Option<String>,
    #[serde(default, alias = "created_at")]
    created_at: Option<String>,
    #[serde(default, alias = "updated_at")]
    updated_at: Option<String>,
}

impl From<&Task> for PortableTask {
    fn from(task: &Task) -> Self {
        Self {
            id: Some(task.id.clone()),
            title: task.title.clone(),
            description: task.description.clone(),
            status: Some(task.status.clone()),
            assigned_tool: task.assigned_tool.clone(),
            auto_run: task.auto_run,
            tags: task.tags.clone(),
            work_dir: task.work_dir.clone(),
            priority: task.priority,
            depends_on: task.depends_on.clone(),
            weak_depends_on: task.weak_depends_on.clone(),
            verify_cmd: task.verify_cmd.clone(),
            auto_approve: task.auto_approve,
            max_retries: task.max_retries,
            context_doc_ids: task.context_doc_ids.clone(),
            review_note: task.review_note.clone(),
            created_at: Some(task.created_at.clone()),
            updated_at: Some(task.updated_at.clone()),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportEnvelope {
    schema_version: u32,
    app: String,
    exported_at: String,
    count: usize,
    tasks: Vec<PortableTask>,
}

// ------------------------------------------------------------------ 导出

pub fn export_tasks_to_file(
    tasks: &[Task],
    path: &Path,
    format: TaskExportFormat,
) -> Result<TaskExportResult, String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("创建导出目录失败: {e}"))?;
        }
    }
    let content = match format {
        TaskExportFormat::Json => render_json(tasks)?,
        TaskExportFormat::Csv => render_csv(tasks),
        TaskExportFormat::Markdown => render_markdown(tasks),
    };
    fs::write(path, content).map_err(|e| format!("写入导出文件失败: {e}"))?;
    Ok(TaskExportResult {
        path: path.to_string_lossy().to_string(),
        format: format.as_str().to_string(),
        exported_count: tasks.len(),
    })
}

fn render_json(tasks: &[Task]) -> Result<String, String> {
    let envelope = ExportEnvelope {
        schema_version: 1,
        app: "WorkSinan".to_string(),
        exported_at: db::now_string(),
        count: tasks.len(),
        tasks: tasks.iter().map(PortableTask::from).collect(),
    };
    serde_json::to_string_pretty(&envelope).map_err(|e| format!("序列化 JSON 失败: {e}"))
}

fn csv_escape(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') || value.contains('\r') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn render_csv(tasks: &[Task]) -> String {
    // 带 UTF-8 BOM，确保 Excel 在 Windows / macOS 上直接双击打开不乱码
    let mut out = String::from("\u{FEFF}");
    out.push_str(
        "title,description,status,priority,assignedTool,tags,workDir,autoRun,verifyCmd,autoApprove,maxRetries,createdAt,updatedAt,reviewNote\n",
    );
    for task in tasks {
        let cells = [
            csv_escape(&task.title),
            csv_escape(&task.description),
            csv_escape(&task.status),
            task.priority.clamp(0, 2).to_string(),
            csv_escape(task.assigned_tool.as_deref().unwrap_or("")),
            csv_escape(&task.tags.join(";")),
            csv_escape(task.work_dir.as_deref().unwrap_or("")),
            if task.auto_run { "true" } else { "false" }.to_string(),
            csv_escape(task.verify_cmd.as_deref().unwrap_or("")),
            if task.auto_approve { "true" } else { "false" }.to_string(),
            task.max_retries.clamp(0, 5).to_string(),
            csv_escape(&task.created_at),
            csv_escape(&task.updated_at),
            csv_escape(task.review_note.as_deref().unwrap_or("")),
        ];
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

fn status_label(status: &str) -> &'static str {
    match status {
        "todo" => "待办",
        "running" => "执行中",
        "waiting_review" => "待审核",
        "done" => "已完成",
        "failed" => "失败",
        _ => "待办",
    }
}

fn priority_label(priority: i64) -> &'static str {
    match priority {
        2 => "紧急",
        1 => "高优先",
        _ => "普通",
    }
}

fn render_markdown(tasks: &[Task]) -> String {
    let mut out = String::new();
    out.push_str("# WorkSinan 待办导出\n\n");
    out.push_str(&format!(
        "- 导出时间：{}\n- 任务总数：{}\n\n",
        db::now_string(),
        tasks.len()
    ));
    for task in tasks {
        let mark = if task.status == "done" { "x" } else { " " };
        let title_line = task.title.replace(['\r', '\n'], " ");
        out.push_str(&format!("- [{mark}] {title_line}\n"));

        let mut meta = Vec::new();
        meta.push(format!("状态：{}", status_label(&task.status)));
        if task.priority > 0 {
            meta.push(format!("优先级：{}", priority_label(task.priority)));
        }
        if let Some(tool) = task.assigned_tool.as_deref().filter(|s| !s.is_empty()) {
            meta.push(format!("工具：`{tool}`"));
        }
        if !task.tags.is_empty() {
            let tag_str = task
                .tags
                .iter()
                .map(|t| format!("#{t}"))
                .collect::<Vec<_>>()
                .join(" ");
            meta.push(format!("标签：{tag_str}"));
        }
        if let Some(dir) = task.work_dir.as_deref().filter(|s| !s.is_empty()) {
            meta.push(format!("目录：`{dir}`"));
        }
        out.push_str(&format!("  - {}\n", meta.join(" · ")));

        if !task.description.trim().is_empty() {
            for line in task.description.replace("\r\n", "\n").lines() {
                if line.trim().is_empty() {
                    out.push('\n');
                } else {
                    out.push_str(&format!("  {line}\n"));
                }
            }
        }
        if let Some(note) = task.review_note.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str(&format!("  > 审核备注：{}\n", note.replace('\n', " ")));
        }
        out.push('\n');
    }
    out
}

// ------------------------------------------------------------------ 导入

pub fn import_tasks_from_file(
    conn: &Connection,
    path: &Path,
    available_tools: &HashSet<String>,
    options: &TaskImportOptions,
) -> Result<(TaskImportResult, bool), String> {
    let meta = fs::metadata(path).map_err(|e| format!("无法读取导入文件: {e}"))?;
    if !meta.is_file() {
        return Err("请选择一个有效的导入文件".to_string());
    }
    if meta.len() > MAX_IMPORT_BYTES {
        return Err("导入文件超过 10 MB 限制，请拆分后再导入".to_string());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("读取文件失败（请确认为 UTF-8 编码）: {e}"))?;
    let text = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);

    let (format, records) = parse_import_text(text, path)?;
    if records.is_empty() {
        return Err("文件中未解析到任何待办任务".to_string());
    }
    if records.len() > MAX_IMPORT_TASKS {
        return Err(format!(
            "单次最多导入 {MAX_IMPORT_TASKS} 条待办，当前文件包含 {} 条，请拆分后重试",
            records.len()
        ));
    }

    let (existing_ids, existing_keys) = load_existing_fingerprints(conn)?;
    let mut seen_ids = existing_ids;
    let mut seen_keys = existing_keys;

    let mut skipped = Vec::new();
    let mut staged: Vec<Task> = Vec::new();
    let mut id_remap: HashMap<String, String> = HashMap::new();
    let mut has_any_tags = false;

    for (idx, rec) in records.iter().enumerate() {
        let row_no = idx + 1;
        let title = rec.title.trim().to_string();
        if title.is_empty() {
            skipped.push(TaskImportSkipped {
                index: row_no,
                title: String::new(),
                reason: "标题为空".to_string(),
            });
            continue;
        }
        let description = rec.description.trim().to_string();
        let fingerprint = (title.clone(), description.clone());

        if options.skip_duplicates {
            let dup_id = rec
                .id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|id| seen_ids.contains(id))
                .unwrap_or(false);
            if dup_id || seen_keys.contains(&fingerprint) {
                skipped.push(TaskImportSkipped {
                    index: row_no,
                    title,
                    reason: "已存在相同待办，已跳过".to_string(),
                });
                continue;
            }
        }

        // 跨机迁移时目标机器可能没有配置某个工具，静默清空而非阻断整批导入
        let assigned_tool = rec
            .assigned_tool
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty() && available_tools.contains(*k))
            .map(str::to_string);

        let work_dir = rec.work_dir.as_deref().and_then(try_normalize_existing_dir);

        let tags = sanitize_import_tags(&rec.tags);
        if !tags.is_empty() {
            has_any_tags = true;
        }

        let mut doc_ids = rec.context_doc_ids.clone();
        doc_ids.retain(|id| !id.trim().is_empty());
        doc_ids.sort();
        doc_ids.dedup();

        let mut task = Task::new(title, description, assigned_tool, rec.auto_run, doc_ids);
        crate::projects::bind_source(conn, &mut task, None)?;
        task.tags = tags;
        task.work_dir = work_dir;
        task.priority = rec.priority.clamp(0, 2);
        task.depends_on = rec.depends_on.clone();
        task.weak_depends_on = rec.weak_depends_on.clone();
        task.verify_cmd = rec
            .verify_cmd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        task.auto_approve = rec.auto_approve;
        task.max_retries = rec.max_retries.clamp(0, 5);
        task.review_note = rec
            .review_note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if options.preserve_status {
            let status = normalize_import_status(rec.status.as_deref());
            task.progress = if status == "done" { 100 } else { 0 };
            task.status = status.to_string();
        }

        if let Some(old_id) = rec.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            id_remap.insert(old_id.to_string(), task.id.clone());
            seen_ids.insert(old_id.to_string());
        }
        seen_ids.insert(task.id.clone());
        seen_keys.insert(fingerprint);

        staged.push(task);
    }

    // 还原同批次内的前置依赖链（将旧 ID 映射到新生成 ID）
    for task in &mut staged {
        if !task.depends_on.is_empty() {
            let mapped: Vec<String> = task
                .depends_on
                .iter()
                .map(|dep| id_remap.get(dep).cloned().unwrap_or_else(|| dep.clone()))
                .collect();
            task.depends_on = db::normalize_depends_on(&mapped, Some(&task.id));
            for dep in &mut task.weak_depends_on {
                if let Some(next) = id_remap.get(dep) {
                    dep.clone_from(next);
                }
            }
            task.weak_depends_on
                .retain(|dep| task.depends_on.contains(dep));
        }
    }

    let imported = staged.len();
    if imported > 0 {
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| format!("开启导入事务失败: {e}"))?;
        let tx_res = (|| -> Result<(), String> {
            for task in &staged {
                db::insert_task(conn, task)?;
            }
            for task in &staged {
                if db::detect_dependency_cycle(conn, &task.id, &task.depends_on)?.is_some() {
                    return Err("导入包含循环依赖".into());
                }
            }
            Ok(())
        })();
        match tx_res {
            Ok(()) => {
                conn.execute_batch("COMMIT;")
                    .map_err(|e| format!("提交导入事务失败: {e}"))?;
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(e);
            }
        }
    }

    Ok((
        TaskImportResult {
            format: format.as_str().to_string(),
            total: records.len(),
            imported,
            skipped,
        },
        has_any_tags,
    ))
}

type TaskFingerprints = (HashSet<String>, HashSet<(String, String)>);

fn load_existing_fingerprints(conn: &Connection) -> Result<TaskFingerprints, String> {
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    let mut stmt = conn
        .prepare("SELECT id, title, COALESCE(description,'') FROM tasks")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (id, title, desc) = row.map_err(|e| e.to_string())?;
        ids.insert(id);
        keys.insert((title.trim().to_string(), desc.trim().to_string()));
    }
    Ok((ids, keys))
}

fn try_normalize_existing_dir(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let canon = path.canonicalize().ok()?;
    let text = canon.to_string_lossy().to_string();
    let cleaned = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    };
    Some(cleaned)
}

fn sanitize_import_tags(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        if out.len() >= db::TASK_TAG_MAX {
            break;
        }
        if let Ok(name) = db::normalize_tag(item) {
            if !out.iter().any(|existing| existing == &name) {
                out.push(name);
            }
        }
    }
    out
}

fn normalize_import_status(raw: Option<&str>) -> &'static str {
    match raw
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "done" | "completed" | "closed" | "已完成" => "done",
        "waiting_review" | "review" | "待审核" => "waiting_review",
        "failed" | "error" | "失败" => "failed",
        // running 没有实际子进程，导入时统一安全复位为 todo
        _ => "todo",
    }
}

fn parse_import_text(
    text: &str,
    path: &Path,
) -> Result<(TaskExportFormat, Vec<PortableTask>), String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "json" => Ok((TaskExportFormat::Json, parse_json_tasks(text)?)),
        "csv" => Ok((TaskExportFormat::Csv, parse_csv_tasks(text)?)),
        "md" | "markdown" => Ok((TaskExportFormat::Markdown, parse_markdown_tasks(text))),
        _ => {
            let trimmed = text.trim_start();
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                Ok((TaskExportFormat::Json, parse_json_tasks(text)?))
            } else {
                Err(format!(
                    "暂不支持导入 .{ext} 文件，请使用 JSON、CSV 或 Markdown（.md）格式"
                ))
            }
        }
    }
}

fn parse_json_tasks(text: &str) -> Result<Vec<PortableTask>, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("JSON 格式解析失败: {e}"))?;
    if value.is_array() {
        serde_json::from_value::<Vec<PortableTask>>(value)
            .map_err(|e| format!("JSON 任务数组格式不正确: {e}"))
    } else if let Some(tasks_val) = value.get("tasks") {
        serde_json::from_value::<Vec<PortableTask>>(tasks_val.clone())
            .map_err(|e| format!("JSON tasks 字段格式不正确: {e}"))
    } else {
        Err("JSON 文件需为任务数组，或包含 tasks 数组字段".to_string())
    }
}

fn parse_csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            match ch {
                '"' => {
                    if chars.peek() == Some(&'"') {
                        cell.push('"');
                        chars.next();
                    } else {
                        in_quotes = false;
                    }
                }
                _ => cell.push(ch),
            }
        } else {
            match ch {
                '"' if cell.is_empty() => in_quotes = true,
                ',' => {
                    row.push(cell);
                    cell = String::new();
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(cell);
                    cell = String::new();
                    if row.iter().any(|c| !c.trim().is_empty()) {
                        rows.push(row);
                    }
                    row = Vec::new();
                }
                '\n' => {
                    row.push(cell);
                    cell = String::new();
                    if row.iter().any(|c| !c.trim().is_empty()) {
                        rows.push(row);
                    }
                    row = Vec::new();
                }
                _ => cell.push(ch),
            }
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        if row.iter().any(|c| !c.trim().is_empty()) {
            rows.push(row);
        }
    }
    rows
}

fn parse_bool_str(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "y" | "是" | "开启"
    )
}

fn parse_priority_str(raw: &str) -> i64 {
    let trimmed = raw.trim().to_ascii_lowercase();
    if let Ok(num) = trimmed.parse::<i64>() {
        return num.clamp(0, 2);
    }
    match trimmed.as_str() {
        "urgent" | "紧急" | "p0" => 2,
        "high" | "高" | "高优先" | "p1" => 1,
        _ => 0,
    }
}

fn parse_csv_tasks(text: &str) -> Result<Vec<PortableTask>, String> {
    let rows = parse_csv_rows(text);
    if rows.len() < 2 {
        return Err("CSV 文件缺少表头或任务数据行".to_string());
    }
    let headers: Vec<String> = rows[0]
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();

    let find_col = |aliases: &[&str]| -> Option<usize> {
        headers
            .iter()
            .position(|h| aliases.iter().any(|alias| h == alias))
    };

    let col_title = find_col(&["title", "标题", "任务标题", "待办", "name"])
        .ok_or_else(|| "CSV 表头中未找到标题列（支持 title / 标题）".to_string())?;
    let col_desc = find_col(&["description", "desc", "描述", "任务描述", "详情"]);
    let col_status = find_col(&["status", "状态"]);
    let col_priority = find_col(&["priority", "优先级"]);
    let col_tool = find_col(&["assignedtool", "assigned_tool", "tool", "执行工具", "工具"]);
    let col_tags = find_col(&["tags", "tag", "标签"]);
    let col_workdir = find_col(&["workdir", "work_dir", "工作目录", "本地工作目录"]);
    let col_autorun = find_col(&["autorun", "auto_run", "自动执行"]);
    let col_verify = find_col(&["verifycmd", "verify_cmd", "验收命令"]);
    let col_autoapprove = find_col(&["autoapprove", "auto_approve", "自动通过"]);
    let col_retries = find_col(&["maxretries", "max_retries", "最大重试"]);
    let col_note = find_col(&["reviewnote", "review_note", "审核备注", "备注"]);

    let cell = |row: &[String], idx: Option<usize>| -> String {
        idx.and_then(|i| row.get(i))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };

    let mut out = Vec::new();
    for row in rows.iter().skip(1) {
        let title = cell(row, Some(col_title));
        let tags_raw = cell(row, col_tags);
        let tags: Vec<String> = tags_raw
            .split([';', '；', ',', '，'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let assigned_tool = {
            let v = cell(row, col_tool);
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        };
        let work_dir = {
            let v = cell(row, col_workdir);
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        };
        let verify_cmd = {
            let v = cell(row, col_verify);
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        };
        let review_note = {
            let v = cell(row, col_note);
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        };
        let status = {
            let v = cell(row, col_status);
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        };
        let max_retries = cell(row, col_retries)
            .parse::<i64>()
            .unwrap_or(0)
            .clamp(0, 5);

        out.push(PortableTask {
            id: None,
            title,
            description: cell(row, col_desc),
            status,
            assigned_tool,
            auto_run: parse_bool_str(&cell(row, col_autorun)),
            tags,
            work_dir,
            priority: parse_priority_str(&cell(row, col_priority)),
            depends_on: Vec::new(),
            weak_depends_on: Vec::new(),
            verify_cmd,
            auto_approve: parse_bool_str(&cell(row, col_autoapprove)),
            max_retries,
            context_doc_ids: Vec::new(),
            review_note,
            created_at: None,
            updated_at: None,
        });
    }
    Ok(out)
}

fn parse_markdown_tasks(text: &str) -> Vec<PortableTask> {
    let mut out: Vec<PortableTask> = Vec::new();
    let mut current: Option<PortableTask> = None;
    let mut desc_lines: Vec<String> = Vec::new();

    let flush = |current: &mut Option<PortableTask>,
                 desc_lines: &mut Vec<String>,
                 out: &mut Vec<PortableTask>| {
        if let Some(mut task) = current.take() {
            let desc = desc_lines.join("\n").trim().to_string();
            task.description = desc;
            out.push(task);
        }
        desc_lines.clear();
    };

    for raw_line in text.replace("\r\n", "\n").lines() {
        let trimmed = raw_line.trim_start();
        let indent = raw_line.len() - trimmed.len();

        if indent == 0 {
            if let Some((done, rest)) = parse_md_checkbox(trimmed) {
                flush(&mut current, &mut desc_lines, &mut out);
                current = Some(PortableTask {
                    id: None,
                    title: rest.trim().to_string(),
                    description: String::new(),
                    status: Some(if done { "done" } else { "todo" }.to_string()),
                    assigned_tool: None,
                    auto_run: false,
                    tags: Vec::new(),
                    work_dir: None,
                    priority: 0,
                    depends_on: Vec::new(),
                    weak_depends_on: Vec::new(),
                    verify_cmd: None,
                    auto_approve: false,
                    max_retries: 0,
                    context_doc_ids: Vec::new(),
                    review_note: None,
                    created_at: None,
                    updated_at: None,
                });
                continue;
            }
            // 非缩进的标题或空行之外的新块结束当前任务收集
            if trimmed.starts_with('#') {
                flush(&mut current, &mut desc_lines, &mut out);
                continue;
            }
        }

        if let Some(task) = current.as_mut() {
            if indent >= 2 {
                // 跳过本工具导出时附加的元信息行与审核备注行，尽量回填到对应字段
                if let Some(meta_line) = trimmed.strip_prefix("- 状态：") {
                    parse_md_meta_line(meta_line, task);
                    continue;
                }
                if let Some(note) = trimmed.strip_prefix("> 审核备注：") {
                    task.review_note = Some(note.trim().to_string());
                    continue;
                }
                desc_lines.push(trimmed.to_string());
            } else if trimmed.is_empty() && !desc_lines.is_empty() {
                desc_lines.push(String::new());
            }
        }
    }
    flush(&mut current, &mut desc_lines, &mut out);
    out
}

fn parse_md_checkbox(trimmed: &str) -> Option<(bool, &str)> {
    for prefix in ["- [ ] ", "* [ ] "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((false, rest));
        }
    }
    for prefix in ["- [x] ", "- [X] ", "* [x] ", "* [X] "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((true, rest));
        }
    }
    None
}

fn parse_md_meta_line(meta_line: &str, task: &mut PortableTask) {
    // 格式：待办 · 优先级：高优先 · 工具：`codex_cli` · 标签：#后端 #性能 · 目录：`/path`
    for (i, part) in meta_line.split(" · ").enumerate() {
        let p = part.trim();
        if i == 0 {
            task.status = Some(normalize_import_status(Some(p)).to_string());
        } else if let Some(val) = p.strip_prefix("优先级：") {
            task.priority = parse_priority_str(val);
        } else if let Some(val) = p.strip_prefix("工具：") {
            let cleaned = val.trim().trim_matches('`').to_string();
            if !cleaned.is_empty() {
                task.assigned_tool = Some(cleaned);
            }
        } else if let Some(val) = p.strip_prefix("标签：") {
            task.tags = val
                .split_whitespace()
                .map(|t| t.trim_start_matches('#').to_string())
                .filter(|t| !t.is_empty())
                .collect();
        } else if let Some(val) = p.strip_prefix("目录：") {
            let cleaned = val.trim().trim_matches('`').to_string();
            if !cleaned.is_empty() {
                task.work_dir = Some(cleaned);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("test.db")).unwrap();
        (dir, conn)
    }

    fn tools_set() -> HashSet<String> {
        ["codex_cli", "gemini_desktop", "cursor_desktop"]
            .into_iter()
            .map(String::from)
            .collect()
    }

    #[test]
    fn json_export_and_import_roundtrip_remaps_dependencies_and_skips_duplicates() {
        let (dir, conn) = init_db();
        let mut t1 = Task::new(
            "梳理需求".into(),
            "确认字段与接口".into(),
            Some("codex_cli".into()),
            true,
            vec![],
        );
        t1.tags = vec!["核心".into(), "后端".into()];
        t1.priority = 2;
        t1.status = "done".into();
        t1.progress = 100;
        db::insert_task(&conn, &t1).unwrap();

        let mut t2 = Task::new(
            "编写实现".into(),
            "依赖需求梳理".into(),
            Some("missing_tool".into()),
            false,
            vec![],
        );
        t2.depends_on = vec![t1.id.clone()];
        db::insert_task(&conn, &t2).unwrap();

        let export_path = dir.path().join("tasks.json");
        let tasks = db::list_tasks_for_export(&conn, None, None, None).unwrap();
        let exp = export_tasks_to_file(&tasks, &export_path, TaskExportFormat::Json).unwrap();
        assert_eq!(exp.exported_count, 2);

        // 导入到全新数据库：保留状态、映射依赖、无效工具清空
        let (_dir2, conn2) = init_db();
        let opts = TaskImportOptions {
            skip_duplicates: true,
            preserve_status: true,
        };
        let (res, has_tags) =
            import_tasks_from_file(&conn2, &export_path, &tools_set(), &opts).unwrap();
        assert_eq!(res.imported, 2);
        assert!(res.skipped.is_empty());
        assert!(has_tags);

        let imported_tasks = db::list_tasks_for_export(&conn2, None, None, None).unwrap();
        let imp1 = imported_tasks
            .iter()
            .find(|t| t.title == "梳理需求")
            .unwrap();
        let imp2 = imported_tasks
            .iter()
            .find(|t| t.title == "编写实现")
            .unwrap();
        assert_eq!(imp1.status, "done");
        assert_eq!(imp1.priority, 2);
        assert_eq!(imp1.assigned_tool.as_deref(), Some("codex_cli"));
        assert_eq!(imp2.assigned_tool, None, "目标机器不存在的工具应清空");
        assert_eq!(imp2.depends_on, vec![imp1.id.clone()], "依赖链 ID 应重映射");

        // 再次导入同一文件：重复项应全部跳过
        let (res_dup, _) =
            import_tasks_from_file(&conn2, &export_path, &tools_set(), &opts).unwrap();
        assert_eq!(res_dup.imported, 0);
        assert_eq!(res_dup.skipped.len(), 2);
    }

    #[test]
    fn csv_roundtrip_handles_commas_quotes_and_multiline() {
        let (dir, conn) = init_db();
        let mut t = Task::new(
            "修复 \"导出\" 逗号,问题".into(),
            "第一行\n第二行，带引号\"测试\"".into(),
            Some("cursor_desktop".into()),
            true,
            vec![],
        );
        t.tags = vec!["前端".into(), "修复".into()];
        t.priority = 1;
        db::insert_task(&conn, &t).unwrap();

        let csv_path = dir.path().join("tasks.csv");
        let tasks = db::list_tasks_for_export(&conn, None, None, None).unwrap();
        export_tasks_to_file(&tasks, &csv_path, TaskExportFormat::Csv).unwrap();

        let (_dir2, conn2) = init_db();
        let (res, _) = import_tasks_from_file(
            &conn2,
            &csv_path,
            &tools_set(),
            &TaskImportOptions::default(),
        )
        .unwrap();
        assert_eq!(res.imported, 1);

        let loaded = db::list_tasks_for_export(&conn2, None, None, None).unwrap();
        assert_eq!(loaded[0].title, t.title);
        assert_eq!(loaded[0].description, t.description);
        assert_eq!(loaded[0].tags, vec!["前端", "修复"]);
        assert_eq!(loaded[0].priority, 1);
        assert!(loaded[0].auto_run);
    }

    #[test]
    fn markdown_roundtrip_preserves_tasks_and_checkbox_status() {
        let (dir, conn) = init_db();
        let mut t1 = Task::new(
            "整理发布说明".into(),
            "汇总本周所有新功能".into(),
            Some("gemini_desktop".into()),
            false,
            vec![],
        );
        t1.status = "done".into();
        t1.tags = vec!["发布".into()];
        db::insert_task(&conn, &t1).unwrap();

        let md_path = dir.path().join("tasks.md");
        let tasks = db::list_tasks_for_export(&conn, None, None, None).unwrap();
        export_tasks_to_file(&tasks, &md_path, TaskExportFormat::Markdown).unwrap();

        let (_dir2, conn2) = init_db();
        let opts = TaskImportOptions {
            skip_duplicates: true,
            preserve_status: true,
        };
        let (res, _) = import_tasks_from_file(&conn2, &md_path, &tools_set(), &opts).unwrap();
        assert_eq!(res.imported, 1);

        let loaded = db::list_tasks_for_export(&conn2, None, None, None).unwrap();
        assert_eq!(loaded[0].title, "整理发布说明");
        assert_eq!(loaded[0].description, "汇总本周所有新功能");
        assert_eq!(loaded[0].status, "done");
        assert_eq!(loaded[0].tags, vec!["发布"]);
        assert_eq!(loaded[0].assigned_tool.as_deref(), Some("gemini_desktop"));
    }
}
