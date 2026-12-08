use std::fs;
use std::path::Path;

use worksinan_lib::db::{self, Attachment};
use worksinan_lib::import;

fn setup() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/work_assistant.db")).unwrap();
    (dir, conn)
}

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[test]
fn imports_markdown_and_text_from_directory() {
    let (dir, conn) = setup();
    let src = dir.path().join("素材");
    write(
        &src.join("需求.md"),
        "---\ntitle: 需求评审纪要\ntags:\n  - 产品\n---\n\n# 需求评审纪要\n\n- 结论一\n",
    );
    write(&src.join("备注.txt"), "第一行\n\n\n\n第二行\n");
    write(&src.join("data.json"), "{}");
    write(&src.join("unknown.bin"), "raw");
    write(&src.join(".git/ignored.md"), "# 不应导入");

    let result = import::import_documents(
        &conn,
        dir.path(),
        "knowledge",
        &[src.to_string_lossy().to_string()],
        &["批量导入".to_string()],
    )
    .expect("导入成功");

    assert_eq!(result.imported.len(), 3, "md、txt 与 json 都应导入");
    assert_eq!(result.skipped.len(), 1, "未知二进制扩展名应被跳过");
    assert!(result
        .skipped
        .iter()
        .any(|item| item.path.ends_with("unknown.bin")));

    let docs = db::list_documents(&conn, Some("knowledge")).unwrap();
    assert_eq!(docs.len(), 3);
    let requirement = docs.iter().find(|doc| doc.title == "需求评审纪要").unwrap();
    assert!(
        requirement.tags.contains("产品") && requirement.tags.contains("批量导入"),
        "原有标签与导入标签都要保留：{}",
        requirement.tags
    );
    assert!(requirement.rel_path.starts_with("knowledge/"));
    assert!(db::get_document_by_rel(&conn, &requirement.rel_path)
        .unwrap()
        .is_some());
}

#[test]
fn imports_into_meeting_directory_without_overwriting() {
    let (dir, conn) = setup();
    let first = dir.path().join("a");
    let second = dir.path().join("b");
    write(&first.join("周会.md"), "# 周会\n\n- [ ] 跟进报价\n");
    write(&second.join("周会.md"), "# 周会\n\n- [ ] 跟进合同\n");

    let result = import::import_documents(
        &conn,
        dir.path(),
        "meeting",
        &[
            first.to_string_lossy().to_string(),
            second.to_string_lossy().to_string(),
        ],
        &[],
    )
    .expect("导入成功");

    assert_eq!(result.imported.len(), 2, "同名文档不能互相覆盖");
    assert!(
        result.target_dir.ends_with("data\\meetings")
            || result.target_dir.ends_with("data/meetings")
    );
    let names: Vec<String> = fs::read_dir(dir.path().join("data/meetings"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names.len(), 2, "磁盘上应有两份文件：{names:?}");
}

#[test]
fn legacy_office_formats_are_skipped_with_hint() {
    let (dir, conn) = setup();
    let legacy = dir.path().join("旧版.doc");
    fs::write(&legacy, b"not a zip").unwrap();
    write(&dir.path().join("说明.txt"), "内容");

    let result = import::import_documents(
        &conn,
        dir.path(),
        "knowledge",
        &[legacy.to_string_lossy().to_string()],
        &[],
    )
    .unwrap();
    assert!(result.imported.is_empty());
    assert!(result.skipped[0].reason.contains("docx"));
}

#[test]
fn unknown_doc_type_is_rejected() {
    let (dir, conn) = setup();
    let err = import::import_documents(&conn, dir.path(), "blog", &[], &[]).unwrap_err();
    assert!(err.contains("knowledge"));
}

#[test]
fn attachments_round_trip_through_database() {
    let (_dir, conn) = setup();
    let mut task = db::Task::new(
        "带附件的任务".to_string(),
        String::new(),
        None,
        false,
        vec![],
    );
    let attachment = Attachment {
        id: "att-1".to_string(),
        name: "截图.png".to_string(),
        rel_path: "data/attachments/task-1/截图.png".to_string(),
        size: 1024,
        kind: "image".to_string(),
    };
    task.attachments = vec![attachment];
    db::insert_task(&conn, &task).unwrap();

    let stored = db::get_task(&conn, &task.id).unwrap().unwrap();
    assert_eq!(stored.attachments.len(), 1);
    assert_eq!(stored.attachments[0].name, "截图.png");
    assert_eq!(stored.attachments[0].kind, "image");

    // 单独更新附件清单（新增第二个）后仍能读回
    let mut list = stored.attachments.clone();
    list.push(Attachment {
        id: "att-2".to_string(),
        name: "报价单.xlsx".to_string(),
        rel_path: "data/attachments/task-1/报价单.xlsx".to_string(),
        size: 2048,
        kind: "binary".to_string(),
    });
    db::set_task_attachments(&conn, &task.id, &list).unwrap();
    let updated = db::get_task(&conn, &task.id).unwrap().unwrap();
    assert_eq!(updated.attachments.len(), 2);
    assert_eq!(
        updated.attachments[1].rel_path,
        "data/attachments/task-1/报价单.xlsx"
    );
}

#[test]
fn imports_multimodal_image_and_video_assets() {
    let (dir, conn) = setup();
    let src = dir.path().join("媒体素材");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("架构图.png"), b"\x89PNG\r\n\x1a\nfake").unwrap();
    fs::write(src.join("演示录屏.mp4"), b"fake-mp4-bytes").unwrap();

    let result = import::import_documents(
        &conn,
        dir.path(),
        "knowledge",
        &[src.to_string_lossy().to_string()],
        &[],
    )
    .expect("多模态媒体导入应成功");

    assert_eq!(result.imported.len(), 2);
    assert!(dir
        .path()
        .join("data/assets/knowledge/架构图.png")
        .is_file());
    assert!(dir
        .path()
        .join("data/assets/knowledge/演示录屏.mp4")
        .is_file());
}

#[test]
fn skips_venv_and_unsupported_files_do_not_exhaust_quota() {
    let (dir, conn) = setup();
    let src = dir.path().join("混合项目");
    write(&src.join("venv/lib/site-packages/ignored.md"), "# 不应进入");
    write(&src.join("my_env/pyvenv.cfg"), "home = C:\\Python\n");
    write(&src.join("my_env/Lib/ignored2.md"), "# 也不应进入");
    write(&src.join("build/output.md"), "# 构建产物不应进入");

    // 制造 320 个不支持的 .py 文件，验证不会抢占 300 篇受支持文件的配额
    for idx in 0..320 {
        write(
            &src.join(format!("scripts/script_{idx:03}.py")),
            "print(1)\n",
        );
    }
    write(&src.join("docs/有效文档.md"), "# 有效文档\n\n正文内容。\n");

    let result = import::import_documents(
        &conn,
        dir.path(),
        "knowledge",
        &[src.to_string_lossy().to_string()],
        &[],
    )
    .expect("导入应成功");

    assert_eq!(result.imported.len(), 1);
    assert_eq!(result.imported[0].title, "有效文档");
    assert!(
        result
            .skipped
            .iter()
            .any(|item| item.reason.contains("不支持扩展名的文件已省略")),
        "超过 200 条不支持文件时应折叠汇总"
    );
}

#[test]
fn run_import_files_supports_cancellation_and_incremental_indexing() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let (dir, conn) = setup();
    let src = dir.path().join("待导入");
    for idx in 0..25 {
        write(
            &src.join(format!("doc_{idx:02}.md")),
            &format!("# 文档 {idx}\n\n正文关键词批次 {idx}\n"),
        );
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_in_cb = cancel.clone();
    let mut events = Vec::new();
    let batch = import::run_import_files(
        dir.path(),
        "knowledge",
        &[src.to_string_lossy().to_string()],
        &[],
        "job-cancel-test",
        Some(&cancel),
        |progress| {
            if progress.stage == "importing" && progress.imported >= 2 {
                cancel_in_cb.store(true, Ordering::SeqCst);
            }
            events.push(progress);
        },
    )
    .expect("阶段 1 应返回已处理批次");

    assert!(batch.cancelled, "应标记为已取消");
    assert!(
        batch.written.len() >= 2 && batch.written.len() < 25,
        "取消后应只保留部分已处理文件，实际={}",
        batch.written.len()
    );
    assert!(events.iter().any(|e| e.stage == "scanning"));
    assert!(events.iter().any(|e| e.stage == "importing"));

    let expected_count = batch.written.len();
    let result = import::index_import_batch(&conn, dir.path(), batch).expect("增量索引应成功");
    assert!(result.cancelled);
    assert_eq!(result.imported.len(), expected_count);

    let listed = db::list_documents(&conn, Some("knowledge")).unwrap();
    assert_eq!(listed.len(), expected_count);
    let hits = db::search_documents(&conn, "正文关键词批次", Some("knowledge")).unwrap();
    assert_eq!(hits.len(), expected_count);
}

fn build_stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut local: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in files {
        let offset = local.len() as u32;
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u32.to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        local.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = local.len() as u32;
    let mut out = local;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn auto_extracts_zip_archive_with_nested_zip_and_deduplication() {
    let (dir, conn) = setup();
    let inner_zip = build_stored_zip(&[
        (
            "nested/纪要A.md",
            "# 纪要A\n\n嵌套压缩包内的会议结论。\n".as_bytes(),
        ),
        // 与外层重复的文件，应自动去重
        ("nested/重复说明.txt", "完全一致的发票说明内容".as_bytes()),
    ]);
    let outer_zip = build_stored_zip(&[
        ("invoices/说明.txt", "完全一致的发票说明内容".as_bytes()),
        ("invoices/清单.csv", "编号,金额\nINV-1,100\n".as_bytes()),
        ("__MACOSX/invoices/._说明.txt", b"mac-junk"),
        (
            "../escape/安全测试.md",
            "# 安全测试\n\n路径遍历应被净化到临时目录内。\n".as_bytes(),
        ),
        ("sub/inner.zip", &inner_zip),
    ]);

    let zip_path = dir.path().join("tiktok_invoices.zip");
    fs::write(&zip_path, &outer_zip).unwrap();

    let result = import::import_documents(
        &conn,
        dir.path(),
        "meeting",
        &[zip_path.to_string_lossy().to_string()],
        &["发票".to_string()],
    )
    .expect("自动解压压缩包并导入应成功");

    assert_eq!(result.extracted_archives, 2, "外层与嵌套 zip 均应自动解压");
    assert_eq!(
        result.imported.len(),
        4,
        "应解压导入 说明.txt、清单.csv、安全测试.md、纪要A.md 四篇独立文档"
    );
    assert_eq!(result.deduplicated, 1, "嵌套包内的重复文件应自动去重跳过");
    assert!(
        !dir.path().join("escape/安全测试.md").exists(),
        "Zip Slip 路径遍历不得写入工作区外部"
    );

    // 再次导入同一个压缩包，所有条目均应被去重拦截
    let second = import::import_documents(
        &conn,
        dir.path(),
        "meeting",
        &[zip_path.to_string_lossy().to_string()],
        &[],
    )
    .expect("重复导入不应报错");
    assert!(
        second.imported.is_empty(),
        "重复导入同一压缩包不应产生新文档"
    );
    assert_eq!(second.deduplicated, 5, "包内全部 5 个文件应全部命中去重");
}

#[test]
fn scans_and_cleans_existing_duplicate_documents() {
    let (dir, conn) = setup();
    let kdir = dir.path().join("data/knowledge");
    write(
        &kdir.join("规范.md"),
        "---\ntitle: 归档规范\nsourceHash: deadbeef\n---\n\n# 归档规范\n\n核心内容。\n",
    );
    write(
        &kdir.join("规范-2.md"),
        "---\ntitle: 归档规范副本\nsourceHash: deadbeef\n---\n\n# 归档规范副本\n\n核心内容。\n",
    );
    write(
        &kdir.join("独立文档.md"),
        "---\ntitle: 独立文档\n---\n\n# 独立文档\n\n互不相同的内容。\n",
    );
    worksinan_lib::workspace::sync_documents_force(&conn, dir.path()).unwrap();

    let scan = import::scan_duplicate_documents(dir.path(), "knowledge").unwrap();
    assert_eq!(scan.total_scanned, 3);
    assert_eq!(scan.groups.len(), 1);
    assert_eq!(scan.removable_count, 1);
    let kept = scan.groups[0].items.iter().find(|i| i.keep).unwrap();
    let removable: Vec<String> = scan.groups[0]
        .items
        .iter()
        .filter(|i| !i.keep)
        .map(|i| i.rel_path.clone())
        .collect();
    assert_eq!(kept.rel_path, "knowledge/规范.md");
    assert_eq!(removable, vec!["knowledge/规范-2.md".to_string()]);

    let cleaned =
        import::deduplicate_documents(&conn, dir.path(), "knowledge", &removable).unwrap();
    assert_eq!(cleaned.removed_count, 1);
    assert!(cleaned.failed.is_empty());
    assert!(kdir.join("规范.md").is_file());
    assert!(!kdir.join("规范-2.md").exists());
    assert_eq!(
        db::list_documents(&conn, Some("knowledge")).unwrap().len(),
        2
    );
}
