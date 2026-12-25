use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;

use crate::workspace;

const MEMORY_MAX_CHARS: usize = 8_000;

fn normalize_dir_key(work_dir: &str) -> String {
    let trimmed = work_dir.trim().replace('\\', "/");
    let stripped = trimmed.trim_end_matches('/');
    if stripped.is_empty() {
        trimmed
    } else {
        stripped.to_string()
    }
}

/// 64 位 FNV-1a 确定性哈希，用于为每个工作目录生成唯一的本地记忆文件名（零额外依赖）
fn fnv1a_64(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// 计算指定本地工作目录在 WorkSinan 工作区内的隔离记忆卡路径（绝不污染外部 Git 仓库）
pub fn memory_file_path(workspace_root: &Path, work_dir: &str) -> PathBuf {
    let normalized = normalize_dir_key(work_dir);
    let base_name = Path::new(&normalized)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".to_string());
    let stem = workspace::sanitize_file_stem(&base_name);
    let hash = fnv1a_64(&normalized);
    workspace_root
        .join("data")
        .join("memories")
        .join(format!("{stem}-{hash:016x}.md"))
}

/// 读取项目记忆卡（支持自定义字符预算；超长时采用「头部核心规则 + 尾部最新条目」双端保留策略，避免新规则被截断）
pub fn read_project_memory_with_budget(
    workspace_root: &Path,
    work_dir: &str,
    max_chars: usize,
) -> String {
    let trimmed = work_dir.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return String::new();
    }
    let managed_path = memory_file_path(workspace_root, trimmed);
    let managed = fs::read_to_string(&managed_path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let repo_memory_path = Path::new(trimmed).join("MEMORY.md");
    let repo_local = fs::read_to_string(&repo_memory_path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let combined = match (managed, repo_local) {
        (Some(m), Some(r)) => format!("{m}\n\n### 仓库内置 MEMORY.md\n\n{r}"),
        (Some(m), None) => m,
        (None, Some(r)) => r,
        (None, None) => return String::new(),
    };

    let total_chars = combined.chars().count();
    if total_chars > max_chars {
        let head_budget = (max_chars / 4).min(2_000);
        let tail_budget = max_chars.saturating_sub(head_budget);
        let head: String = combined.chars().take(head_budget).collect();
        let tail: String = combined
            .chars()
            .skip(total_chars.saturating_sub(tail_budget))
            .collect();
        format!(
            "{head}\n\n（……中间较早记忆已按预算 {max_chars} 字符省略，保留头部核心规则与尾部最新记录；完整内容见 {}）\n\n{tail}",
            managed_path.display()
        )
    } else {
        combined
    }
}

/// 读取项目记忆卡：优先读取 WorkSinan 托管记忆卡，若目标工作目录内也存在手写 MEMORY.md 则一并合并
pub fn read_project_memory(workspace_root: &Path, work_dir: &str) -> String {
    read_project_memory_with_budget(workspace_root, work_dir, MEMORY_MAX_CHARS)
}

/// 仅读取 WorkSinan 托管的该项目记忆卡原文（供前端编辑器加载）
pub fn read_managed_memory(workspace_root: &Path, work_dir: &str) -> String {
    if work_dir.trim().is_empty() {
        return String::new();
    }
    let path = memory_file_path(workspace_root, work_dir);
    fs::read_to_string(path).unwrap_or_default()
}

/// 保存项目记忆卡全文到 WorkSinan 工作区 `data/memories/`
pub fn save_project_memory(
    workspace_root: &Path,
    work_dir: &str,
    content: &str,
) -> Result<PathBuf, String> {
    if work_dir.trim().is_empty() {
        return Err("工作目录不能为空".to_string());
    }
    let path = memory_file_path(workspace_root, work_dir);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建项目记忆目录失败: {e}"))?;
    }
    fs::write(&path, content).map_err(|e| format!("保存项目记忆卡失败: {e}"))?;
    Ok(path)
}

const USER_PROFILE_MAX_CHARS: usize = 1_500;

/// 全局个人工作画像路径（跨项目通用偏好、核心职责、输出风格与工作习惯）
pub fn user_profile_path(workspace_root: &Path) -> PathBuf {
    workspace_root
        .join("data")
        .join("memories")
        .join("_user_profile.md")
}

/// 读取个人工作画像原文（供前端编辑）
pub fn read_user_profile_raw(workspace_root: &Path) -> String {
    fs::read_to_string(user_profile_path(workspace_root)).unwrap_or_default()
}

/// 读取个人工作画像用于注入任务上下文（自动按字符预算截断）
pub fn read_user_profile_for_context(workspace_root: &Path) -> String {
    let raw = read_user_profile_raw(workspace_root);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.chars().count() > USER_PROFILE_MAX_CHARS {
        let clipped: String = trimmed.chars().take(USER_PROFILE_MAX_CHARS).collect();
        format!("{clipped}\n\n（……个人画像已按预算截断）")
    } else {
        trimmed.to_string()
    }
}

/// 保存个人工作画像全文
pub fn save_user_profile(workspace_root: &Path, content: &str) -> Result<PathBuf, String> {
    let path = user_profile_path(workspace_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建记忆目录失败: {e}"))?;
    }
    fs::write(&path, content).map_err(|e| format!("保存个人工作画像失败: {e}"))?;
    Ok(path)
}

/// 向指定工作目录的项目记忆卡追加一条带日期的结构化经验/约定（供 MCP 工具调用）
pub fn append_project_memory(
    workspace_root: &Path,
    work_dir: &str,
    entry: &str,
    section: Option<&str>,
) -> Result<PathBuf, String> {
    let dir = work_dir.trim();
    if dir.is_empty() {
        return Err("缺少 work_dir 参数".to_string());
    }
    let entry = entry.trim();
    if entry.is_empty() {
        return Err("缺少 entry 参数".to_string());
    }
    let path = memory_file_path(workspace_root, dir);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建项目记忆目录失败: {e}"))?;
    }

    let today = Local::now().format("%Y-%m-%d").to_string();
    let heading = section
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("项目约定与经验");
    let bullet = format!("- [{today}] {entry}");

    let existing = fs::read_to_string(&path).unwrap_or_default();
    let updated = if existing.trim().is_empty() {
        format!(
            "---\nwork_dir: \"{}\"\nupdated_at: \"{}\"\n---\n\n# 项目记忆卡\n\n## {heading}\n\n{bullet}\n",
            dir.replace('\\', "\\\\").replace('"', "\\\""),
            today
        )
    } else {
        let marker = format!("## {heading}");
        if let Some(pos) = existing.find(&marker) {
            let insert_at = existing[pos..]
                .find('\n')
                .map(|off| pos + off + 1)
                .unwrap_or(existing.len());
            format!(
                "{}\n{bullet}\n{}",
                existing[..insert_at].trim_end(),
                existing[insert_at..].trim_start()
            )
        } else {
            format!("{}\n\n## {heading}\n\n{bullet}\n", existing.trim_end())
        }
    };
    fs::write(&path, updated).map_err(|e| format!("追加项目记忆失败: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_path_is_deterministic_and_isolated_from_repo() {
        let ws = tempfile::tempdir().unwrap();
        let p1 = memory_file_path(ws.path(), "/Users/dev/my-erp/");
        let p2 = memory_file_path(ws.path(), "/Users/dev/my-erp");
        let p3 = memory_file_path(ws.path(), "/Users/dev/other-repo");

        assert_eq!(p1, p2, "尾部斜杠不同应映射到同一记忆卡文件");
        assert_ne!(p1, p3, "不同工作目录应隔离存储");
        assert!(
            p1.starts_with(ws.path().join("data").join("memories")),
            "记忆卡必须保存在 WorkSinan 工作区内，不污染外部仓库"
        );
    }

    #[test]
    fn append_save_and_merge_repo_local_memory_works() {
        let ws = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let repo_dir = repo.path().to_string_lossy().to_string();

        append_project_memory(
            ws.path(),
            &repo_dir,
            "金额统一使用 Decimal 保留两位小数",
            Some("财务规范"),
        )
        .expect("追加项目记忆应成功");
        append_project_memory(
            ws.path(),
            &repo_dir,
            "接口测试前先运行 seed 脚本",
            Some("财务规范"),
        )
        .expect("二次追加应成功");

        fs::write(repo.path().join("MEMORY.md"), "仓库内置约束：禁止提交 .env").unwrap();

        let merged = read_project_memory(ws.path(), &repo_dir);
        assert!(merged.contains("Decimal 保留两位小数"));
        assert!(merged.contains("seed 脚本"));
        assert!(
            merged.contains("禁止提交 .env"),
            "存在仓库内置 MEMORY.md 时应合并读取"
        );
    }

    #[test]
    fn memory_truncation_preserves_both_head_rules_and_latest_tail() {
        let ws = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let repo_dir = repo.path().to_string_lossy().to_string();
        let filler = "历史中间记录".repeat(500);
        let content = format!(
            "# 核心规范\n头部核心约束：必须保留\n\n{filler}\n\n## 最新变更\n尾部最新规则：不能被截断"
        );
        save_project_memory(ws.path(), &repo_dir, &content).unwrap();

        let clipped = read_project_memory_with_budget(ws.path(), &repo_dir, 400);
        assert!(clipped.contains("头部核心约束：必须保留"));
        assert!(clipped.contains("尾部最新规则：不能被截断"));
        assert!(clipped.contains("保留头部核心规则与尾部最新记录"));
    }
}
