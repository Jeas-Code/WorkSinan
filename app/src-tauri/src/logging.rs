use std::fs;
use std::io::Write;
use std::path::Path;

use crate::db;

const MAX_APP_LOG_BYTES: u64 = 5 * 1024 * 1024;
const MAX_LOG_BACKUPS: usize = 3;

fn rotate_if_needed(path: &Path, max_bytes: u64, max_backups: usize) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() <= max_bytes {
        return;
    }
    for index in (1..=max_backups).rev() {
        let source = if index == 1 {
            path.to_path_buf()
        } else {
            path.with_extension(format!("log.{}", index - 1))
        };
        let target = path.with_extension(format!("log.{index}"));
        if index == max_backups {
            let _ = fs::remove_file(&target);
        }
        if source.exists() {
            let _ = fs::rename(source, target);
        }
    }
}

/// 统一向工作区 `logs/app.log` 追加带时间戳的日志，超过 5MB 时保留最近三份轮转文件。
pub fn append_app_log(root: &Path, message: &str) {
    let dir = root.join("logs");
    let _ = fs::create_dir_all(&dir);
    let line = format!("[{}] {}\n", db::now_string(), message);
    let path = dir.join("app.log");
    rotate_if_needed(&path, MAX_APP_LOG_BYTES, MAX_LOG_BACKUPS);
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(line.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_log_files_and_keeps_bounded_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.log");
        for _ in 0..5 {
            fs::write(&path, "123456789").unwrap();
            rotate_if_needed(&path, 4, 3);
            fs::write(&path, "new").unwrap();
        }
        assert!(path.exists());
        assert!(path.with_extension("log.1").exists());
        assert!(path.with_extension("log.2").exists());
        assert!(path.with_extension("log.3").exists());
        assert!(!path.with_extension("log.4").exists());
    }
}
