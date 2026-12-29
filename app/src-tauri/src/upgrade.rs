use rusqlite::{Connection, DatabaseName, OpenFlags};
use std::{fs, path::Path};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

fn read_only(path: &Path) -> Result<Connection, String> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Inventory {
    version: i64,
    database: String,
    documents: String,
    files: usize,
    outputs: std::collections::BTreeMap<String, String>,
}

fn digest(file: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = fs::File::open(file).map_err(|e| e.to_string())?;
    let mut bytes = [0u8; 65536];
    let mut hash = Sha256::new();
    loop {
        let n = f.read(&mut bytes).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
    }
    use std::fmt::Write;
    let mut value = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(&mut value, "{byte:02x}").map_err(|e| e.to_string())?;
    }
    Ok(value)
}

fn copy_tree(
    base: &Path,
    dir: &Path,
    dest: &Path,
    inventory: &mut std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let metadata = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if crate::workspace_sync::linked(&metadata) {
        return Err("产物目录中存在外部链接，请先核对".into());
    }
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let src = entry.map_err(|e| e.to_string())?.path();
        let info = fs::symlink_metadata(&src).map_err(|e| e.to_string())?;
        if crate::workspace_sync::linked(&info) {
            return Err("产物包含链接，已停止复制".into());
        }
        if info.is_dir() {
            copy_tree(base, &src, dest, inventory)?;
            continue;
        }
        if !info.is_file() {
            return Err("产物中存在不支持备份的文件类型".into());
        }
        let rel = src.strip_prefix(base).map_err(|e| e.to_string())?;
        let target = dest.join(rel);
        fs::create_dir_all(target.parent().ok_or("无效的产物路径")?).map_err(|e| e.to_string())?;
        let key = rel
            .to_str()
            .ok_or("产物路径不是有效的 UTF-8")?
            .replace('\\', "/");
        let mut out = fs::File::create_new(&target).map_err(|e| e.to_string())?;
        let mut input = fs::File::open(&src).map_err(|e| e.to_string())?;
        std::io::copy(&mut input, &mut out).map_err(|e| e.to_string())?;
        out.sync_all().map_err(|e| e.to_string())?;
        drop(out);
        let hash = digest(&target)?;
        if hash != digest(&src)? || inventory.insert(key, hash).is_some() {
            return Err("产物在复制过程中变化或存在同名文件，请重试".into());
        }
    }
    Ok(())
}

fn version(c: &Connection) -> Result<i64, String> {
    c.query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| e.to_string())
}

fn inventory(dir: &Path) -> Result<Inventory, String> {
    let raw = fs::read(dir.join("inventory.json")).map_err(|_| "找不到已完成的升级备份清单")?;
    let list: Inventory = serde_json::from_slice(&raw).map_err(|_| "升级备份清单无效")?;
    let db = dir.join("work_assistant.db");
    let zip = dir.join("documents.zip");
    if digest(&db)? != list.database
        || digest(&zip)? != list.documents
        || version(&read_only(&db)?)? != list.version
    {
        return Err("升级备份的数据库或快照不一致，请保留原工作区并更换备份".into());
    }
    crate::workspace_sync::verify_snapshot(&zip, list.files)?;
    Ok(list)
}

/// 只还原到新目录，不修改客户端工作区指针或启动调度。
pub fn restore_into_new(
    backup_dir: &Path,
    destination: &Path,
) -> Result<(i64, usize, usize), String> {
    if destination.try_exists().map_err(|e| e.to_string())? {
        return Err("恢复目标已存在，请选择一个尚不存在的目录".into());
    }
    let dir = backup_dir.canonicalize().map_err(|e| e.to_string())?;
    let parent = destination.parent().ok_or("目标需要父目录")?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if parent
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(&dir)
    {
        return Err("恢复目标不能位于升级备份内".into());
    }
    let list = inventory(&dir)?;
    fs::create_dir(destination).map_err(|e| e.to_string())?;
    let incomplete = destination.join(".restore-incomplete");
    fs::write(&incomplete, b"incomplete").map_err(|e| e.to_string())?;
    let restored =
        crate::workspace_sync::import_workspace_snapshot(destination, &dir.join("documents.zip"))?;
    if restored.restored_files != list.files {
        return Err("恢复的文档数与备份不符".into());
    }
    let mut copied = std::collections::BTreeMap::new();
    if dir
        .join("outputs")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        copy_tree(&dir, &dir.join("outputs"), destination, &mut copied)?;
    }
    if copied != list.outputs {
        return Err("恢复的产物与清单不符".into());
    }
    fs::create_dir_all(destination.join("data")).map_err(|e| e.to_string())?;
    let restored_db = destination.join("data/work_assistant.db");
    fs::copy(dir.join("work_assistant.db"), &restored_db).map_err(|e| e.to_string())?;
    if digest(&restored_db)? != list.database {
        return Err("恢复库与原副本不一致".into());
    }
    fs::remove_file(incomplete).map_err(|e| e.to_string())?;
    Ok((list.version, list.files, copied.len()))
}

fn backup(root: &Path, dest: &Path, source: &Connection) -> Result<(), String> {
    fs::create_dir_all(dest.parent().ok_or("备份目录无效")?).map_err(|e| e.to_string())?;
    fs::create_dir(dest).map_err(|e| e.to_string())?;
    let db = dest.join("work_assistant.db");
    source
        .backup(DatabaseName::Main, &db, None)
        .map_err(|e| e.to_string())?;
    let result: String = read_only(&db)?
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if result != "ok" {
        return Err("备份完整性检查未通过".into());
    }
    let zip = dest.join("documents.zip");
    let exported = crate::workspace_sync::export_workspace_snapshot(root, &zip)?;
    crate::workspace_sync::verify_snapshot(&zip, exported.file_count)?;
    let mut list = Inventory {
        version: version(source)?,
        database: digest(&db)?,
        documents: digest(&zip)?,
        files: exported.file_count,
        outputs: Default::default(),
    };
    if root
        .join("outputs")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        copy_tree(root, &root.join("outputs"), dest, &mut list.outputs)?;
    }
    let data = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
    fs::write(dest.join("inventory.json"), data).map_err(|e| e.to_string())?;
    Ok(())
}
pub(crate) fn confirm_and_backup(app: &tauri::AppHandle, root: &Path) -> Result<(), String> {
    if root
        .join(".restore-incomplete")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err("此目录恢复尚未完成，请核对备份并改用新的恢复目录".into());
    }
    let path = root.join("data").join("work_assistant.db");
    if !path.is_file() || fs::metadata(&path).map_err(|e| e.to_string())?.len() == 0 {
        return Ok(());
    }
    let c = read_only(&path)?;
    let version: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version >= crate::db::LATEST_VERSION {
        return Ok(());
    }
    let dest = dirs::data_local_dir()
        .ok_or("无法定位本地备份目录")?
        .join("WorkSinan")
        .join("upgrades")
        .join(format!("v{version}-{}", uuid::Uuid::new_v4()));
    if dest.starts_with(root) {
        return Err("备份位置不可位于当前工作区中".into());
    }
    let counts=c.query_row("SELECT (SELECT count(*) FROM tasks),(SELECT count(*) FROM documents),(SELECT count(*) FROM tasks WHERE status='running')",[],|r|Ok(format!("{} 项任务、{} 份文档、{} 项执行中",r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))).unwrap_or_else(|_|"旧版数据库".into());
    let message=format!("工作区：{}\n{counts}\n\n从 v{version} 升级到 v{}。旧版不能直接打开新库。升级前将备份数据库、文档与脱敏配置快照以及工作区内的 outputs 产物至：\n{}\n\n配置快照不包含已排除的凭据或外部目录。原始产物和数据库可能含敏感业务数据，请保护好备份。升级后可在项目空间预览并确认归类。取消将停止打开该工作区。",root.display(),crate::db::LATEST_VERSION,dest.display());
    if !app
        .dialog()
        .message(message)
        .title("确认工作区升级")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancel)
        .blocking_show()
    {
        return Err("已取消工作区升级".into());
    }
    backup(root, &dest, &c).map_err(|e| format!("升级前备份失败，已停止升级：{e}"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_is_offline_non_overwriting_and_checks_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("source");
        let db = crate::db::init(&root.join("data/work_assistant.db")).unwrap();
        let outputs = root.join("outputs/t1/reports");
        fs::create_dir_all(&outputs).unwrap();
        fs::write(outputs.join("monthly.md"), "已交付").unwrap();
        let path = crate::workspace::create_document(&root, "knowledge", "核算制度", &[]).unwrap();
        crate::workspace::save_document(&root, &path, "旧口径").unwrap();
        db.execute("INSERT INTO projects(id,name) VALUES('p','财务')", [])
            .unwrap();
        let dest = dir.path().join("backup");
        backup(&root, &dest, &db).unwrap();
        db.execute("UPDATE projects SET name='新项目'", []).unwrap();
        crate::workspace::save_document(&root, &path, "新口径").unwrap();
        let restored = dir.path().join("restored");
        let (v, _, files) = restore_into_new(&dest, &restored).unwrap();
        assert_eq!(v, crate::db::LATEST_VERSION);
        assert_eq!(files, 1);
        assert_eq!(
            fs::read_to_string(restored.join("outputs/t1/reports/monthly.md")).unwrap(),
            "已交付"
        );
        assert_eq!(
            crate::workspace::read_document(&restored, &path).unwrap(),
            "旧口径"
        );
        assert_eq!(
            crate::workspace::read_document(&root, &path).unwrap(),
            "新口径"
        );
        assert_eq!(
            read_only(&restored.join("data/work_assistant.db"))
                .unwrap()
                .query_row("SELECT name FROM projects", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "财务"
        );
        assert!(restore_into_new(&dest, &restored).is_err());
        fs::write(dest.join("outputs/t1/reports/monthly.md"), "被修改").unwrap();
        let bad = dir.path().join("incomplete");
        assert!(restore_into_new(&dest, &bad).is_err());
        assert!(bad.join(".restore-incomplete").exists());
        assert!(!bad.join("data/work_assistant.db").exists());
        fs::write(dest.join("documents.zip"), b"truncated").unwrap();
        let rejected = dir.path().join("damaged");
        assert!(restore_into_new(&dest, &rejected).is_err());
        assert!(!rejected.exists());
    }

    #[test]
    fn snapshot_can_be_opened_without_touching_live_database() {
        let dir = tempfile::tempdir().unwrap();
        let c = crate::db::init(&dir.path().join("data/work_assistant.db")).unwrap();
        c.execute("INSERT INTO projects(id,name) VALUES ('p','旧版副本')", [])
            .unwrap();
        let dest = dir.path().join("copy");
        backup(dir.path(), &dest, &c).unwrap();
        c.execute("UPDATE projects SET name='新记录'", []).unwrap();
        let copy = read_only(&dest.join("work_assistant.db")).unwrap();
        assert_eq!(
            copy.query_row("SELECT name FROM projects", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "旧版副本"
        );
        assert!(dest.join("documents.zip").is_file());
    }
}
