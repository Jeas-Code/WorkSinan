use std::fs;
use std::io::Write;
use std::path::Path;

use crate::db;

const MAX_APP_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// 统一向工作区 `logs/app.log` 追加带时间戳的日志，超过 5MB 时自动轮转为 `app.log.1`
pub fn append_app_log(root: &Path, message: &str) {
    let dir = root.join("logs");
    let _ = fs::create_dir_all(&dir);
    let line = format!("[{}] {}\n", db::now_string(), message);
    let path = dir.join("app.log");
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_APP_LOG_BYTES {
            let _ = fs::rename(&path, dir.join("app.log.1"));
        }
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(line.as_bytes());
    }
}
