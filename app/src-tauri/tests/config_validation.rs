use std::collections::HashMap;

use worksinan_lib::config::{self, QuotaRule, SchedulerConfig, ToolDef, ToolsConfig};

fn tool(mode: &str, executable: &str, args: &[&str]) -> ToolDef {
    ToolDef {
        name: "测试工具".to_string(),
        mode: mode.to_string(),
        executable: executable.to_string(),
        args_template: args.iter().map(|s| s.to_string()).collect(),
        context_file: Some("AGENTS.md".to_string()),
        quota: Some(QuotaRule {
            quota_type: "daily_limit".to_string(),
            max_requests_per_5h: None,
            monthly_budget_usd: None,
            max_requests_per_day: Some(10),
            warn_threshold: 0.8,
        }),
        mcp_enabled: false,
        auto_paste: false,
        auto_submit: false,
        auto_paste_delay_ms: None,
        mcp_short_prompt: false,
        usage_format: None,
        usage_aggregate: None,
        fallback_tools: Vec::new(),
        timeout_seconds: None,
    }
}

fn base_config(tools: Vec<(&str, ToolDef)>) -> ToolsConfig {
    let mut map = HashMap::new();
    for (key, def) in tools {
        map.insert(key.to_string(), def);
    }
    ToolsConfig {
        workspace_root: String::new(),
        scheduler: SchedulerConfig::default(),
        mcp_server: Default::default(),
        web_tools: Default::default(),
        external_mcp_servers: Default::default(),
        im_push: Default::default(),
        quick_capture: Default::default(),
        updater: Default::default(),
        tools: map,
    }
}

#[test]
fn valid_config_passes() {
    let cfg = base_config(vec![("cli", tool("cli", "claude", &["-p", "{prompt}"]))]);
    assert!(config::validate_tools_config(&cfg).is_ok());
}

#[test]
fn empty_tool_set_is_rejected() {
    let cfg = base_config(vec![]);
    let err = config::validate_tools_config(&cfg).unwrap_err();
    assert!(err.contains("tools:"), "错误信息应带字段路径: {err}");
}

#[test]
fn unknown_placeholder_is_rejected_with_field_path() {
    let cfg = base_config(vec![(
        "cli",
        tool("cli", "claude", &["-p", "{promt}", "{output_dir}"]),
    )]);
    let err = config::validate_tools_config(&cfg).unwrap_err();
    assert!(err.contains("{promt}"), "应指出未知占位符: {err}");
    assert!(err.contains("args_template[1]"), "应标明出错的下标: {err}");
}

#[test]
fn unclosed_placeholder_is_rejected() {
    let cfg = base_config(vec![("cli", tool("cli", "claude", &["{prompt"]))]);
    let err = config::validate_tools_config(&cfg).unwrap_err();
    assert!(err.contains("未闭合"), "{err}");
}

#[test]
fn invalid_mode_and_blank_executable_are_rejected() {
    let cfg = base_config(vec![
        ("bad_mode", tool("daemon", "claude", &[])),
        ("blank_exe", tool("cli", "   ", &[])),
    ]);
    let err = config::validate_tools_config(&cfg).unwrap_err();
    assert!(err.contains("bad_mode.mode"), "{err}");
    assert!(err.contains("blank_exe.executable"), "{err}");
}

#[test]
fn scheduler_bounds_are_enforced() {
    let mut cfg = base_config(vec![("cli", tool("cli", "claude", &[]))]);
    cfg.scheduler.interval_seconds = 3;
    cfg.scheduler.max_concurrency = 0;
    let err = config::validate_tools_config(&cfg).unwrap_err();
    assert!(err.contains("scheduler.interval_seconds"), "{err}");
    assert!(err.contains("scheduler.max_concurrency"), "{err}");
}

#[test]
fn mcp_host_falls_back_to_loopback() {
    assert_eq!(config::sanitize_mcp_host("0.0.0.0"), "127.0.0.1");
    assert_eq!(config::sanitize_mcp_host("192.168.1.10"), "127.0.0.1");
    assert_eq!(config::sanitize_mcp_host("localhost"), "127.0.0.1");
    assert_eq!(config::sanitize_mcp_host("127.0.0.1"), "127.0.0.1");
    assert_eq!(config::sanitize_mcp_host("::1"), "127.0.0.1");
}

#[test]
fn fallback_tools_and_timeout_bounds_are_validated() {
    let mut primary = tool("cli", "codex", &["{prompt}"]);
    primary.fallback_tools = vec!["primary".to_string(), "missing_tool".to_string()];
    primary.timeout_seconds = Some(10);
    let cfg = base_config(vec![("primary", primary)]);
    let err = config::validate_tools_config(&cfg).unwrap_err();
    assert!(err.contains("fallback_tools[0]"), "自引用应被拦截: {err}");
    assert!(
        err.contains("fallback_tools[1]"),
        "不存在的降级工具应被拦截: {err}"
    );
    assert!(
        err.contains("timeout_seconds"),
        "小于 30 秒的超时应被拦截: {err}"
    );
}
