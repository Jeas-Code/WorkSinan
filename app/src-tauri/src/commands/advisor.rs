use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::advisor::{self, AdvisorScanResult, ExecuteInsightResult};
use crate::db::{self, MemoryItem, ProactiveInsight, ReflectionRun, Task};
use crate::{memory, AppState};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserProfileMemoryDto {
    pub content: String,
    pub path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMemoryInput {
    pub id: Option<String>,
    pub scope: String,
    pub scope_key: Option<String>,
    pub category: Option<String>,
    pub content: String,
    pub status: Option<String>,
}

/// 立即运行零 Token 本地规则探针，扫描会议遗漏待办、停滞任务、高频重复任务与工具异常
#[tauri::command]
pub fn run_advisor_scan(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AdvisorScanResult, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let result = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        advisor::run_rule_probes(&conn, &root)?
    };
    let _ = app.emit(
        "insights-changed",
        json!({ "reason": "rule-scan", "created": result.insights_created }),
    );
    Ok(result)
}

/// 生成一次增量 AI 深度认知复盘任务（默认开启自动巡检，也可手动派发）
#[tauri::command]
pub fn trigger_ai_reflection(
    app: AppHandle,
    state: State<'_, AppState>,
    assigned_tool: Option<String>,
) -> Result<Task, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let tool = assigned_tool
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        advisor::create_ai_reflection_task(&conn, &root, tool)?
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "ai-reflection-created", "taskId": task.id }),
    );
    let _ = app.emit("insights-changed", json!({ "reason": "ai-reflection" }));
    Ok(task)
}

#[tauri::command]
pub fn list_insights(
    state: State<'_, AppState>,
    status: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<ProactiveInsight>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_insights(&conn, status.as_deref(), limit.unwrap_or(20))
}

/// 处理一条建议：accept（执行一键动作并标记采纳）/ dismiss（忽略并记录负反馈约束）/ snooze
#[tauri::command]
pub fn resolve_insight(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    action: String,
    feedback: Option<String>,
) -> Result<ExecuteInsightResult, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let result = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        match action.trim() {
            "accept" | "accepted" => advisor::execute_insight_action(&conn, &root, &id)?,
            "dismiss" | "dismissed" => {
                let insight = db::resolve_insight(&conn, &id, "dismissed", feedback.as_deref())?;
                ExecuteInsightResult {
                    insight,
                    message: "已忽略该建议，后续复盘将参考你的反馈避免重复打扰".to_string(),
                    created_task_id: None,
                }
            }
            "snooze" | "snoozed" => {
                let insight = db::resolve_insight(&conn, &id, "snoozed", feedback.as_deref())?;
                ExecuteInsightResult {
                    insight,
                    message: "已暂缓该建议".to_string(),
                    created_task_id: None,
                }
            }
            other => return Err(format!("不支持的处理动作: {other}")),
        }
    };
    let _ = app.emit(
        "insights-changed",
        json!({ "reason": "resolved", "id": id }),
    );
    if result.created_task_id.is_some() {
        let _ = app.emit(
            "tasks-changed",
            json!({ "reason": "insight-task", "taskId": result.created_task_id }),
        );
    }
    if result.insight.action_type == "evolve_employee" {
        let _ = app.emit(
            "employees-changed",
            json!({ "reason": "insight-evolve-employee", "insightId": id }),
        );
    }
    Ok(result)
}

#[tauri::command]
pub fn list_memory_items(
    state: State<'_, AppState>,
    scope: Option<String>,
    status: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<MemoryItem>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_memory_items(
        &conn,
        scope.as_deref(),
        status.as_deref(),
        limit.unwrap_or(100),
    )
}

#[tauri::command]
pub fn save_memory_item(
    app: AppHandle,
    state: State<'_, AppState>,
    input: SaveMemoryInput,
) -> Result<MemoryItem, String> {
    let item = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        if let Some(id) = input.id.as_deref().filter(|s| !s.trim().is_empty()) {
            db::update_memory_item(
                &conn,
                id,
                &input.scope,
                input.scope_key.as_deref().unwrap_or(""),
                input.category.as_deref().unwrap_or("经验"),
                &input.content,
                input.status.as_deref().unwrap_or("active"),
            )?
        } else {
            let (created, _) = db::upsert_memory_item(
                &conn,
                &input.scope,
                input.scope_key.as_deref().unwrap_or(""),
                input.category.as_deref().unwrap_or("经验"),
                &input.content,
                Vec::new(),
                0.9,
                input.status.as_deref().unwrap_or("active"),
            )?;
            created
        }
    };
    let _ = app.emit("insights-changed", json!({ "reason": "memory-saved" }));
    Ok(item)
}

#[tauri::command]
pub fn confirm_memory_item(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<MemoryItem, String> {
    let item = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::confirm_memory_item(&conn, &id)?
    };
    let _ = app.emit("insights-changed", json!({ "reason": "memory-confirmed" }));
    Ok(item)
}

#[tauri::command]
pub fn delete_memory_item(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_memory_item(&conn, &id)?;
    }
    let _ = app.emit("insights-changed", json!({ "reason": "memory-deleted" }));
    Ok(())
}

#[tauri::command]
pub fn get_user_profile_memory(state: State<'_, AppState>) -> Result<UserProfileMemoryDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    Ok(UserProfileMemoryDto {
        content: memory::read_user_profile_raw(&root),
        path: memory::user_profile_path(&root)
            .to_string_lossy()
            .to_string(),
    })
}

#[tauri::command]
pub fn save_user_profile_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    content: String,
) -> Result<UserProfileMemoryDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let path = memory::save_user_profile(&root, &content)?;
    let _ = app.emit("insights-changed", json!({ "reason": "profile-saved" }));
    Ok(UserProfileMemoryDto {
        content,
        path: path.to_string_lossy().to_string(),
    })
}

#[tauri::command]
pub fn list_reflection_runs(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<ReflectionRun>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_reflection_runs(&conn, limit.unwrap_or(20))
}

/// 基于近 60 天历史通过率与执行耗时，为当前任务推荐最优可用 CLI 工具
#[tauri::command]
pub fn recommend_tool(
    state: State<'_, AppState>,
    work_dir: Option<String>,
    tags: Option<Vec<String>>,
) -> Result<Option<advisor::ToolRecommendation>, String> {
    let bundle = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();
    let ordered_cli: Vec<(String, crate::config::ToolDef)> =
        crate::config::ordered_tool_keys(&bundle.tools.tools)
            .into_iter()
            .filter_map(|key| {
                bundle
                    .tools
                    .tools
                    .get(&key)
                    .filter(|t| t.mode == "cli")
                    .map(|t| (key, t.clone()))
            })
            .collect();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let tags_vec = tags.unwrap_or_default();
    Ok(advisor::recommend_tool_for_task(
        &conn,
        &ordered_cli,
        work_dir.as_deref(),
        &tags_vec,
    ))
}

/// 一键整理记忆库：合并重复/包含关系的冗余记忆，归档陈旧低置信度条目
#[tauri::command]
pub fn consolidate_memories(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<db::MemoryConsolidateResult, String> {
    let res = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::consolidate_memories(&conn)?
    };
    let _ = app.emit(
        "insights-changed",
        json!({ "reason": "memory-consolidated" }),
    );
    Ok(res)
}

// ------------------------------------------------------------------ Phase 3: 云端模型配置、云端复盘与混合语义检索

#[tauri::command]
pub fn get_cloud_llm_config(
    state: State<'_, AppState>,
) -> Result<crate::cloud_llm::CloudLlmPublicDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    Ok(crate::cloud_llm::load_config(&root).to_public_dto())
}

#[tauri::command]
pub fn save_cloud_llm_config(
    state: State<'_, AppState>,
    input: crate::cloud_llm::SaveCloudLlmInput,
) -> Result<crate::cloud_llm::CloudLlmPublicDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    crate::cloud_llm::save_config(&root, input)
}

#[tauri::command]
pub async fn test_cloud_llm_connection(
    state: State<'_, AppState>,
) -> Result<crate::cloud_llm::CloudLlmTestResult, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let cfg = crate::cloud_llm::load_config(&root);
    crate::cloud_llm::test_connection(&cfg).await
}

#[tauri::command]
pub async fn run_cloud_reflection(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<advisor::CloudReflectionResult, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let cfg = crate::cloud_llm::load_config(&root);
    let res = advisor::run_cloud_reflection(state.db.clone(), &root, &cfg).await?;
    let _ = app.emit(
        "insights-changed",
        json!({ "reason": "cloud-reflection", "created": res.insights_created }),
    );
    Ok(res)
}

#[tauri::command]
pub fn get_embedding_status(
    state: State<'_, AppState>,
) -> Result<db::EmbeddingIndexStatus, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let cfg = crate::cloud_llm::load_config(&root);
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::embedding_index_status(&conn, &cfg.embedding_model)
}

#[tauri::command]
pub async fn sync_doc_embeddings(
    state: State<'_, AppState>,
) -> Result<advisor::EmbeddingSyncResult, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let cfg = crate::cloud_llm::load_config(&root);
    advisor::sync_doc_embeddings(state.db.clone(), &root, &cfg).await
}

#[tauri::command]
pub async fn hybrid_search_documents(
    state: State<'_, AppState>,
    keyword: String,
    doc_type: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<db::DocumentHit>, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let cfg = crate::cloud_llm::load_config(&root);
    let query_vec = if cfg.is_embedding_ready() && !keyword.trim().is_empty() {
        crate::cloud_llm::embed_texts(&cfg, &[keyword.trim().to_string()])
            .await
            .ok()
            .and_then(|mut v| v.pop())
    } else {
        None
    };
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::hybrid_search_documents(
        &conn,
        &keyword,
        query_vec.as_deref(),
        &cfg.embedding_model,
        doc_type.as_deref(),
        limit.unwrap_or(20),
    )
}

#[tauri::command]
pub fn delete_custom_playbook(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::delete_custom_playbook(&conn, &id)
}
