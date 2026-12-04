use std::path::Path;

use worksinan_lib::workspace;

fn init_root(dir: &Path) {
    for folder in ["data/knowledge", "data/meetings", "trash"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
}

#[test]
fn path_traversal_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    init_root(dir.path());
    std::fs::write(dir.path().join("data/knowledge/ok.md"), "# ok").unwrap();

    assert!(workspace::read_document(dir.path(), "knowledge/ok.md").is_ok());
    assert!(workspace::read_document(dir.path(), "knowledge/../../etc/passwd.md").is_err());
    assert!(workspace::read_document(dir.path(), "knowledge/./ok.md").is_err());
    // 只允许 knowledge / meetings 两个目录
    assert!(workspace::read_document(dir.path(), "outputs/x.md").is_err());
    // 非 Markdown 一律拒绝
    assert!(workspace::read_document(dir.path(), "knowledge/ok.txt").is_err());
}

#[test]
fn rename_moves_file_and_updates_frontmatter_title() {
    let dir = tempfile::tempdir().unwrap();
    init_root(dir.path());
    let rel = "knowledge/old-name.md";
    std::fs::write(
        dir.path().join("data/knowledge/old-name.md"),
        "---\ntitle: 旧标题\ntags:\n- 需求\n---\n\n# 正文\n",
    )
    .unwrap();

    let new_rel = workspace::rename_document(dir.path(), rel, "新的标题").unwrap();
    assert_eq!(new_rel, "knowledge/新的标题.md");
    assert!(!dir.path().join("data/knowledge/old-name.md").exists());

    let content = workspace::read_document(dir.path(), &new_rel).unwrap();
    assert!(content.contains("title: 新的标题"), "{content}");
    assert!(content.contains("tags:"), "标签不能被重命名丢掉: {content}");
    assert!(
        content.contains("# 正文"),
        "正文不能被重命名丢掉: {content}"
    );
}

#[test]
fn rename_does_not_overwrite_existing_document() {
    let dir = tempfile::tempdir().unwrap();
    init_root(dir.path());
    std::fs::write(dir.path().join("data/knowledge/a.md"), "A").unwrap();
    std::fs::write(dir.path().join("data/knowledge/b.md"), "B").unwrap();

    let new_rel = workspace::rename_document(dir.path(), "knowledge/a.md", "b").unwrap();
    assert_eq!(new_rel, "knowledge/b-2.md", "重名应自动加序号");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("data/knowledge/b.md")).unwrap(),
        "B",
        "已有文档不能被覆盖"
    );
}

#[test]
fn update_tags_replaces_single_line_and_list_forms() {
    let dir = tempfile::tempdir().unwrap();
    init_root(dir.path());
    std::fs::write(
        dir.path().join("data/knowledge/k.md"),
        "---\ntitle: K\ntags:\n- old1\n- old2\nsummary: s\n---\n\n正文\n",
    )
    .unwrap();

    workspace::update_document_tags(dir.path(), "knowledge/k.md", &["新1".into(), "新2".into()])
        .unwrap();
    let content = workspace::read_document(dir.path(), "knowledge/k.md").unwrap();
    assert!(!content.contains("old1"), "{content}");
    assert!(content.contains("新1"), "{content}");
    assert!(content.contains("新2"), "{content}");
    assert!(content.contains("summary: s"), "其它字段应保留: {content}");
    assert!(content.contains("正文"), "正文应保留: {content}");

    // 标签清空后不应残留 tags 块
    workspace::update_document_tags(dir.path(), "knowledge/k.md", &[]).unwrap();
    let content = workspace::read_document(dir.path(), "knowledge/k.md").unwrap();
    assert!(!content.contains("tags:"), "{content}");
}

#[test]
fn extract_todos_reads_unchecked_items() {
    let text = "- [ ] 第一项\n- [x] 已完成\n* [ ] 星号项\n- [ ] 第二项\n";
    let todos = workspace::extract_todos(text);
    assert_eq!(todos.len(), 3);
    assert_eq!(todos[0].text, "第一项");
    assert_eq!(todos[0].line, 1);
    assert_eq!(todos[2].line, 4);
}
