//! Exercise the real migrator on a consistent, disposable copy. Never initialize the source.
use rusqlite::{Connection, DatabaseName, OpenFlags};
use std::path::Path;
use worksinan_lib::db;

fn read_only(path: &Path) -> Connection {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("cannot open rehearsal source read-only");
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=5000;")
        .unwrap();
    conn
}
fn validate(c: &Connection) {
    let integrity: String = c
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert!(integrity == "ok", "database integrity check failed");
    let fk: i64 = c
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(fk, 0, "dangling foreign keys");
}
fn version(c: &Connection) -> i64 {
    c.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}
fn snapshot(c: &Connection, dest: &Path) {
    c.backup(DatabaseName::Main, dest, None)
        .expect("snapshot failed");
}
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

// Compare the multiset of old columns, so new columns are allowed, changed values are not.
// Only aggregate counts are printed. No business content leaves the temporary directory.
fn reconcile(c: &Connection, base: &Path) -> (usize, i64) {
    c.execute(
        "ATTACH DATABASE ?1 AS before_upgrade",
        [base.to_str().unwrap()],
    )
    .unwrap();
    let mut tables = 0;
    let mut rows = 0;
    let names:Vec<String>=c.prepare("SELECT name FROM pragma_table_list WHERE schema='before_upgrade' AND type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name").unwrap()
        .query_map([],|r|r.get(0)).unwrap().collect::<Result<_,_>>().unwrap();
    for name in names {
        let columns = c
            .prepare("SELECT name FROM pragma_table_info(?1,'before_upgrade') ORDER BY cid")
            .unwrap()
            .query_map([&name], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let cols = columns
            .iter()
            .map(|n| quoted(n))
            .collect::<Vec<_>>()
            .join(",");
        let t = quoted(&name);
        let total: i64 = c
            .query_row(
                &format!("SELECT count(*) FROM before_upgrade.{t}"),
                [],
                |r| r.get(0),
            )
            .unwrap();
        let after: i64 = c
            .query_row(&format!("SELECT count(*) FROM main.{t}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(total, after, "row count mismatch in old table #{tables}");
        let check = format!(
            "SELECT EXISTS(SELECT {cols},count(*) FROM before_upgrade.{t} GROUP BY {cols}
          EXCEPT SELECT {cols},count(*) FROM main.{t} GROUP BY {cols})"
        );
        let different: bool = c
            .query_row(&check, [], |r| r.get(0))
            .expect("comparing original columns");
        assert!(!different, "original values changed in table #{tables}");
        rows += total;
        tables += 1;
    }
    c.execute_batch("DETACH DATABASE before_upgrade").unwrap();
    assert!(tables > 0);
    (tables, rows)
}
fn exercise(source: &Path) {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("baseline.db");
    let stage = dir.path().join("candidate.db");
    let restored = dir.path().join("restored.db");
    let original = read_only(source);
    snapshot(&original, &base);
    drop(original);
    let before = read_only(&base);
    let old = version(&before);
    validate(&before);
    assert!((24..=db::LATEST_VERSION).contains(&old));
    snapshot(&before, &stage);
    let start = std::time::Instant::now();
    let candidate = db::init(&stage).expect("upgrade copy");
    let elapsed = start.elapsed();
    assert_eq!(version(&candidate), db::LATEST_VERSION);
    validate(&candidate);
    let (tables, rows) = reconcile(&candidate, &base);
    let tasks = db::task_status_counts(&candidate).unwrap().all;
    let in_flight = db::list_external_runs(&candidate).unwrap().len();
    drop(candidate);
    let candidate = db::init(&stage).expect("reopen copy");
    assert_eq!((tables, rows), reconcile(&candidate, &base));
    let marker = uuid::Uuid::new_v4().to_string();
    candidate
        .execute("INSERT INTO projects(id,name) VALUES(?1,?1)", [&marker])
        .unwrap();
    let rollback = if old < db::LATEST_VERSION {
        let artifact = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .find(|f| {
                f.file_name()
                    .to_string_lossy()
                    .starts_with("candidate.db.bak-")
            })
            .expect("missing upgrade backup");
        read_only(&artifact.path())
    } else {
        read_only(&base)
    };
    snapshot(&rollback, &restored);
    let previous = read_only(&restored);
    validate(&previous);
    assert_eq!(old, version(&previous));
    assert_eq!((tables, rows), reconcile(&previous, &base));
    let kept: bool = candidate
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)",
            [&marker],
            |r| r.get(0),
        )
        .unwrap();
    assert!(kept);
    println!("verified v{old} -> v{} -> v{old}, {tables} original tables, {rows} rows, {tasks} tasks, {in_flight} pending external runs, migration elapsed {elapsed:?}",db::LATEST_VERSION);
}
#[test]
fn isolated_backup_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic.db");
    let c = db::init(&path).unwrap();
    let task = db::Task::new("样例".into(), String::new(), None, false, vec![]);
    db::insert_task(&c, &task).unwrap();
    exercise(&path);
    assert_eq!(db::task_status_counts(&c).unwrap().all, 1);
}
#[test]
#[ignore = "requires a local source path; reads source only via SQLite online backup"]
fn rehearse_existing_database() {
    let path = std::env::var_os("WORKSINAN_VERIFY_DB").expect("set WORKSINAN_VERIFY_DB");
    exercise(Path::new(&path));
}
