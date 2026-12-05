use std::collections::HashMap;

use tauri::State;

use crate::db::{self, TaskBoardData, TaskBoardFilter};
use crate::AppState;

/// 获取任务看板多维度统计、效率分析与明细数据（支持按时间/状态/工具/标签/目录/优先级/关键词过滤）
#[tauri::command]
pub fn get_task_board(
    state: State<'_, AppState>,
    filter: Option<TaskBoardFilter>,
) -> Result<TaskBoardData, String> {
    let tool_meta: HashMap<String, (String, String)> = {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        bundle
            .tools
            .tools
            .iter()
            .map(|(k, v)| (k.clone(), (v.name.clone(), v.mode.clone())))
            .collect()
    };
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::get_task_board(&conn, &filter.unwrap_or_default(), &tool_meta)
}
