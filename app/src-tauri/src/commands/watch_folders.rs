use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::db::{self, WatchFolder, WatchFolderInput, WatchFolderRecord};
use crate::watch_folders::{self, DetectedWatchDir, WatchScanResult};
use crate::AppState;

use super::task_root;

#[tauri::command]
pub fn list_watch_folders(state: State<'_, AppState>) -> Result<Vec<WatchFolder>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_watch_folders(&conn)
}

#[tauri::command]
pub fn create_watch_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    input: WatchFolderInput,
) -> Result<WatchFolder, String> {
    let root = task_root(&state)?;
    let validated = watch_folders::validate_watch_path(&root, &input.path)?;
    let normalized_input = WatchFolderInput {
        path: validated.to_string_lossy().to_string(),
        ..input
    };
    let folder = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::insert_watch_folder(&conn, &normalized_input)?
    };

    if folder.enabled && folder.import_existing {
        if let Ok(conn) = state.db.lock() {
            let _ = watch_folders::scan_watch_folder(&conn, &root, &folder.id);
        }
        let _ = app.emit(
            "documents-changed",
            json!({ "reason": "watch-folder-init" }),
        );
    }

    let _ = watch_folders::reload_external_watchers(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.ext_watcher.clone(),
    );
    let _ = app.emit("watch-folders-changed", json!({ "reason": "created" }));

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    Ok(db::get_watch_folder(&conn, &folder.id)?.unwrap_or(folder))
}

#[tauri::command]
pub fn update_watch_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    input: WatchFolderInput,
) -> Result<WatchFolder, String> {
    let root = task_root(&state)?;
    let validated = watch_folders::validate_watch_path(&root, &input.path)?;
    let normalized_input = WatchFolderInput {
        path: validated.to_string_lossy().to_string(),
        ..input
    };
    let folder = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::update_watch_folder(&conn, &id, &normalized_input)?
    };

    let _ = watch_folders::reload_external_watchers(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.ext_watcher.clone(),
    );
    let _ = app.emit("watch-folders-changed", json!({ "reason": "updated" }));
    Ok(folder)
}

#[tauri::command]
pub fn delete_watch_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_watch_folder(&conn, &id)?;
    }
    let _ = watch_folders::reload_external_watchers(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.ext_watcher.clone(),
    );
    let _ = app.emit("watch-folders-changed", json!({ "reason": "deleted" }));
    Ok(())
}

#[tauri::command]
pub fn scan_watch_folder_now(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<WatchScanResult, String> {
    let root = task_root(&state)?;
    let result = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        watch_folders::scan_watch_folder(&conn, &root, &id)?
    };
    if result.imported > 0 || result.updated > 0 {
        let _ = app.emit(
            "documents-changed",
            json!({ "reason": "watch-folder-scan" }),
        );
    }
    let _ = app.emit(
        "watch-folders-changed",
        json!({ "reason": "scanned", "folderId": id }),
    );
    Ok(result)
}

#[tauri::command]
pub fn list_watch_folder_records(
    state: State<'_, AppState>,
    folder_id: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<WatchFolderRecord>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_watch_records(&conn, folder_id.as_deref(), limit)
}

#[tauri::command]
pub fn detect_common_watch_dirs() -> Vec<DetectedWatchDir> {
    watch_folders::detect_common_watch_dirs()
}
