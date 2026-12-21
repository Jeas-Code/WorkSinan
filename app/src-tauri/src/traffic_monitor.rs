use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use chrono::Local;
use serde::Serialize;

use crate::config::ToolDef;

#[cfg(target_os = "windows")]
fn monitor_command(program: &str) -> tokio::process::Command {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = tokio::process::Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW).kill_on_drop(true);
    cmd
}

/// 内存中保留的最近流量请求日志上限
const MAX_HISTORY_ENTRIES: usize = 300;
/// 反向 DNS 缓存有效期（秒）
const DNS_CACHE_TTL_SECS: u64 = 600;
/// 单次刷新最多并发反向 DNS 解析的新 IP 数，避免阻塞刷新
const MAX_DNS_LOOKUPS_PER_POLL: usize = 24;

/// 常见本地代理端口（用于未开启系统代理、但工具通过环境变量/自身配置走本地代理的识别）
const COMMON_PROXY_PORTS: [u16; 20] = [
    1080, 1081, 1082, 1086, 1087, 2080, 2081, 6152, 6153, 7890, 7891, 7892, 7893, 7897, 8080, 8118,
    10808, 10809, 20171, 20172,
];

/// 常见代理守护进程名（排除出 AI 工具识别，同时用于识别监听代理端口）
const PROXY_DAEMON_KEYWORDS: [&str; 18] = [
    "clash",
    "mihomo",
    "sing-box",
    "nekobox",
    "nekohelper",
    "nekoray",
    "v2ray",
    "xray",
    "surge",
    "shadowrocket",
    "flclash",
    "hiddify",
    "privoxy",
    "polipo",
    "tinyproxy",
    "proxyman",
    "charles",
    "mitmproxy",
];

// ------------------------------------------------------------------ 对外 DTO

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalInterfaceDto {
    pub name: String,
    pub ip: String,
    pub is_tun: bool,
    pub is_loopback: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemProxyDto {
    pub enabled: bool,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub socks_proxy: Option<String>,
    pub tun_detected: bool,
    pub tun_interfaces: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficSummaryDto {
    pub running_tool_count: usize,
    pub active_connection_count: usize,
    pub total_bytes_in: u64,
    pub total_bytes_out: u64,
    pub total_bytes: u64,
    pub proxy_connection_count: usize,
    pub direct_connection_count: usize,
    pub local_connection_count: usize,
    pub bytes_available: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolTrafficSummaryDto {
    pub tool_key: String,
    pub tool_name: String,
    pub mode: String,
    pub pids: Vec<u32>,
    pub process_names: Vec<String>,
    pub active_connections: usize,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub total_bytes: u64,
    pub proxy_connections: usize,
    pub direct_connections: usize,
    pub top_sites: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficLogEntryDto {
    pub id: String,
    pub recorded_at: String,
    pub tool_key: String,
    pub tool_name: String,
    pub pid: u32,
    pub process_name: String,
    pub protocol: String,
    pub local_ip: String,
    pub local_port: u16,
    pub remote_ip: String,
    pub remote_port: u16,
    pub remote_host: String,
    pub service_label: Option<String>,
    /// proxy（本地/系统代理）| tun_proxy（TUN 透明代理 / VPN）| direct（直连）| local（本机回环）
    pub route_type: String,
    pub route_detail: String,
    pub state: String,
    pub active: bool,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub total_bytes: u64,
    pub delta_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficOverviewDto {
    pub sampled_at: String,
    pub local_ips: Vec<LocalInterfaceDto>,
    pub system_proxy: SystemProxyDto,
    pub summary: TrafficSummaryDto,
    pub tools: Vec<ToolTrafficSummaryDto>,
    pub logs: Vec<TrafficLogEntryDto>,
}

// ------------------------------------------------------------------ 内存状态

#[derive(Default)]
pub struct TrafficMonitorState {
    dns_cache: HashMap<String, (Option<String>, Instant)>,
    history: VecDeque<TrafficLogEntryDto>,
}

impl TrafficMonitorState {
    pub fn clear_logs(&mut self) {
        self.history.clear();
    }

    fn lookup_cached_dns(&self, ip: &str) -> Option<Option<String>> {
        let (host, ts) = self.dns_cache.get(ip)?;
        if ts.elapsed().as_secs() < DNS_CACHE_TTL_SECS {
            Some(host.clone())
        } else {
            None
        }
    }

    fn put_dns(&mut self, ip: String, host: Option<String>) {
        if self.dns_cache.len() > 1024 {
            let cutoff = Duration::from_secs(DNS_CACHE_TTL_SECS);
            self.dns_cache.retain(|_, (_, ts)| ts.elapsed() < cutoff);
        }
        self.dns_cache.insert(ip, (host, Instant::now()));
    }
}

// ------------------------------------------------------------------ 内部采集结构

#[derive(Debug, Clone)]
struct ProcessInfo {
    pid: u32,
    ppid: u32,
    comm: String,
    args: String,
}

#[derive(Debug, Clone)]
struct RawSocket {
    protocol: String,
    local_ip: String,
    local_port: u16,
    remote_ip: String,
    remote_port: u16,
    state: String,
    bytes_in: u64,
    bytes_out: u64,
    process_name: String,
    pid: u32,
}

#[derive(Debug, Clone)]
struct MatchedTool {
    key: String,
    name: String,
    mode: String,
}

#[derive(Debug, Clone)]
pub(crate) struct BuiltinToolRule {
    pub key: &'static str,
    pub name: &'static str,
    pub mode: &'static str,
    pub keywords: &'static [&'static str],
}

const BUILTIN_AI_TOOL_RULES: &[BuiltinToolRule] = &[
    BuiltinToolRule {
        key: "claude_cli",
        name: "Claude Code",
        mode: "cli",
        keywords: &["claude-code", "claude"],
    },
    BuiltinToolRule {
        key: "codex_cli",
        name: "Codex CLI",
        mode: "cli",
        keywords: &["codex"],
    },
    BuiltinToolRule {
        key: "antigravity_cli",
        name: "Antigravity",
        mode: "cli",
        keywords: &["antigravity", "agy"],
    },
    BuiltinToolRule {
        key: "cursor_desktop",
        name: "Cursor",
        mode: "desktop",
        keywords: &["cursor"],
    },
    BuiltinToolRule {
        key: "workbuddy_desktop",
        name: "WorkBuddy",
        mode: "desktop",
        keywords: &["workbuddy"],
    },
    BuiltinToolRule {
        key: "trae_cn_desktop",
        name: "TRAE CN",
        mode: "desktop",
        keywords: &["trae"],
    },
    BuiltinToolRule {
        key: "gemini_desktop",
        name: "Gemini",
        mode: "desktop",
        keywords: &["gemini"],
    },
    BuiltinToolRule {
        key: "ollama",
        name: "Ollama",
        mode: "cli",
        keywords: &["ollama"],
    },
    BuiltinToolRule {
        key: "lmstudio",
        name: "LM Studio",
        mode: "desktop",
        keywords: &["lm studio", "lmstudio"],
    },
    BuiltinToolRule {
        key: "chatgpt_desktop",
        name: "ChatGPT",
        mode: "desktop",
        keywords: &["chatgpt"],
    },
    BuiltinToolRule {
        key: "windsurf_desktop",
        name: "Windsurf",
        mode: "desktop",
        keywords: &["windsurf"],
    },
    BuiltinToolRule {
        key: "kiro_desktop",
        name: "Kiro",
        mode: "desktop",
        keywords: &["kiro"],
    },
    BuiltinToolRule {
        key: "opencode_cli",
        name: "OpenCode",
        mode: "cli",
        keywords: &["opencode"],
    },
    BuiltinToolRule {
        key: "aider_cli",
        name: "Aider",
        mode: "cli",
        keywords: &["aider"],
    },
];

// ------------------------------------------------------------------ 主采集入口

pub async fn collect_traffic_overview(
    configured_tools: &HashMap<String, ToolDef>,
    running_pids: &HashMap<u32, (String, String)>,
    state_lock: &std::sync::Arc<std::sync::Mutex<TrafficMonitorState>>,
) -> Result<TrafficOverviewDto, String> {
    let sampled_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    // 1. 并行采集本机网卡、系统代理、进程表与网络连接
    let (interfaces, mut proxy_info, processes, (sockets, bytes_available)) = tokio::join!(
        collect_local_interfaces(),
        collect_system_proxy(),
        collect_processes(),
        collect_sockets(),
    );

    // 补充 TUN 虚拟网卡到系统代理摘要
    let tun_interfaces: Vec<String> = interfaces
        .iter()
        .filter(|i| i.is_tun)
        .map(|i| format!("{} ({})", i.name, i.ip))
        .collect();
    proxy_info.tun_detected = !tun_interfaces.is_empty();
    proxy_info.tun_interfaces = tun_interfaces;
    proxy_info.summary = build_proxy_summary(&proxy_info);

    // 构建接口 IP -> LocalInterfaceDto 索引
    let iface_by_ip: HashMap<String, &LocalInterfaceDto> =
        interfaces.iter().map(|i| (i.ip.clone(), i)).collect();

    // 识别本机代理进程正在监听的端口（如有）
    let mut proxy_ports: HashSet<u16> = HashSet::new();
    for endpoint in [
        proxy_info.http_proxy.as_deref(),
        proxy_info.https_proxy.as_deref(),
        proxy_info.socks_proxy.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(port) = extract_port_from_endpoint(endpoint) {
            proxy_ports.insert(port);
        }
    }
    for sock in &sockets {
        if sock.state.eq_ignore_ascii_case("LISTEN") && is_proxy_daemon(&sock.process_name) {
            proxy_ports.insert(sock.local_port);
        }
    }

    // 2. 匹配所有正在运行的 AI 工具连接（含浏览器访问 AI Web 服务的候选连接）
    struct CandidateConn {
        tool: MatchedTool,
        sock: RawSocket,
        route_type: String,
        route_detail: String,
    }
    struct BrowserCandidateConn {
        sock: RawSocket,
        route_type: String,
        route_detail: String,
    }

    let mut matched_conns: Vec<CandidateConn> = Vec::new();
    let mut browser_candidates: Vec<BrowserCandidateConn> = Vec::new();
    let mut ai_ips_to_resolve: Vec<String> = Vec::new();
    let mut browser_ips_to_resolve: Vec<String> = Vec::new();
    let mut seen_resolve_ips: HashSet<String> = HashSet::new();

    for sock in sockets {
        // 跳过纯监听或无远端地址的 socket
        if sock.remote_ip.is_empty()
            || sock.remote_ip == "*"
            || sock.remote_port == 0
            || sock.state.eq_ignore_ascii_case("LISTEN")
        {
            continue;
        }
        // 代理守护进程自身不算 AI 工具
        if is_proxy_daemon(&sock.process_name) {
            continue;
        }

        let (route_type, route_detail) = classify_route(
            &sock.local_ip,
            &sock.remote_ip,
            sock.remote_port,
            &iface_by_ip,
            &proxy_info,
            &proxy_ports,
        );

        if let Some(tool) = match_ai_tool(
            sock.pid,
            &sock.process_name,
            &processes,
            configured_tools,
            running_pids,
        ) {
            if route_type != "local"
                && route_type != "proxy"
                && !is_fake_ip(&sock.remote_ip)
                && seen_resolve_ips.insert(sock.remote_ip.clone())
            {
                ai_ips_to_resolve.push(sock.remote_ip.clone());
            }

            matched_conns.push(CandidateConn {
                tool,
                sock,
                route_type,
                route_detail,
            });
        } else if route_type != "local"
            && route_type != "proxy"
            && !is_fake_ip(&sock.remote_ip)
            && is_browser_process(sock.pid, &sock.process_name, &processes)
        {
            if seen_resolve_ips.insert(sock.remote_ip.clone()) {
                browser_ips_to_resolve.push(sock.remote_ip.clone());
            }
            browser_candidates.push(BrowserCandidateConn {
                sock,
                route_type,
                route_detail,
            });
        }
    }

    // 3. 批量反向 DNS 解析（优先解析直接 AI 工具 IP，避免浏览器大量标签页占满配额）
    let mut ips_to_resolve = ai_ips_to_resolve;
    ips_to_resolve.extend(browser_ips_to_resolve);
    let resolved_hosts = resolve_hostnames_cached(&ips_to_resolve, state_lock).await;

    // 3b. 将浏览器中指向已知 AI Web 站点（如 Gemini Web / ChatGPT / Claude / DeepSeek）的连接纳入监控
    for bc in browser_candidates {
        if let Some(host) = resolved_hosts
            .get(&bc.sock.remote_ip)
            .and_then(|h| h.as_deref())
        {
            if let Some(web_tool) = match_browser_web_ai_tool(host) {
                matched_conns.push(CandidateConn {
                    tool: web_tool,
                    sock: bc.sock,
                    route_type: bc.route_type,
                    route_detail: bc.route_detail,
                });
            }
        }
    }

    // 4. 组装当前活跃连接日志 & 更新历史记录（计算增量字节）
    let mut active_ids: HashSet<String> = HashSet::new();
    let mut current_entries: Vec<TrafficLogEntryDto> = Vec::with_capacity(matched_conns.len());

    for cand in matched_conns {
        let id = connection_key(
            cand.sock.pid,
            &cand.sock.protocol,
            &cand.sock.local_ip,
            cand.sock.local_port,
            &cand.sock.remote_ip,
            cand.sock.remote_port,
        );
        active_ids.insert(id.clone());

        let remote_host = if cand.route_type == "proxy" {
            format!("代理节点 {}:{}", cand.sock.remote_ip, cand.sock.remote_port)
        } else if is_fake_ip(&cand.sock.remote_ip) {
            format!("Fake-IP ({})", cand.sock.remote_ip)
        } else {
            resolved_hosts
                .get(&cand.sock.remote_ip)
                .and_then(|h| h.clone())
                .unwrap_or_else(|| cand.sock.remote_ip.clone())
        };

        let service_label = infer_service_label(
            &remote_host,
            &cand.sock.remote_ip,
            cand.sock.remote_port,
            &cand.route_type,
        );

        let total_bytes = cand.sock.bytes_in.saturating_add(cand.sock.bytes_out);
        let state_label = if cand.sock.state.is_empty() {
            if cand.sock.protocol.starts_with("UDP") {
                "ACTIVE".to_string()
            } else {
                "UNKNOWN".to_string()
            }
        } else {
            cand.sock.state.clone()
        };

        current_entries.push(TrafficLogEntryDto {
            id,
            recorded_at: sampled_at.clone(),
            tool_key: cand.tool.key,
            tool_name: cand.tool.name,
            pid: cand.sock.pid,
            process_name: cand.sock.process_name,
            protocol: cand.sock.protocol,
            local_ip: cand.sock.local_ip,
            local_port: cand.sock.local_port,
            remote_ip: cand.sock.remote_ip,
            remote_port: cand.sock.remote_port,
            remote_host,
            service_label,
            route_type: cand.route_type,
            route_detail: cand.route_detail,
            state: state_label,
            active: true,
            bytes_in: cand.sock.bytes_in,
            bytes_out: cand.sock.bytes_out,
            total_bytes,
            delta_bytes: 0,
        });
    }

    // 合并到历史缓冲，保留已关闭的近期连接日志并计算增量流量
    let merged_logs = {
        let mut guard = state_lock
            .lock()
            .map_err(|_| "流量监控状态锁不可用".to_string())?;
        merge_traffic_history(&mut guard.history, current_entries, &active_ids);
        guard.history.iter().cloned().collect::<Vec<_>>()
    };

    // 5. 按正在运行的 AI 工具聚合统计（基于当前活跃连接，兼顾已发现但暂无活跃连接的运行中 AI 进程）
    let mut tool_acc: HashMap<String, ToolTrafficAcc> = HashMap::new();

    // 先把通过进程表检测到的运行中 AI 工具纳入（即使此刻处于空闲态无连接，也展示为运行中）
    for proc in processes.values() {
        if is_proxy_daemon(&proc.comm) {
            continue;
        }
        if let Some(matched) = match_ai_tool(
            proc.pid,
            &proc.comm,
            &processes,
            configured_tools,
            running_pids,
        ) {
            let entry = tool_acc
                .entry(matched.key.clone())
                .or_insert_with(|| ToolTrafficAcc::new(matched));
            entry.pids.insert(proc.pid);
            if !proc.comm.is_empty() {
                entry.process_names.insert(proc.comm.clone());
            }
        }
    }

    let mut active_connection_count = 0usize;
    let mut total_bytes_in = 0u64;
    let mut total_bytes_out = 0u64;
    let mut proxy_connection_count = 0usize;
    let mut direct_connection_count = 0usize;
    let mut local_connection_count = 0usize;

    for log in &merged_logs {
        if !log.active {
            continue;
        }
        active_connection_count += 1;
        total_bytes_in = total_bytes_in.saturating_add(log.bytes_in);
        total_bytes_out = total_bytes_out.saturating_add(log.bytes_out);
        match log.route_type.as_str() {
            "proxy" | "tun_proxy" => proxy_connection_count += 1,
            "direct" => direct_connection_count += 1,
            _ => local_connection_count += 1,
        }

        let acc = tool_acc.entry(log.tool_key.clone()).or_insert_with(|| {
            ToolTrafficAcc::new(MatchedTool {
                key: log.tool_key.clone(),
                name: log.tool_name.clone(),
                mode: configured_tools
                    .get(&log.tool_key)
                    .map(|t| t.mode.clone())
                    .unwrap_or_else(|| {
                        if log.tool_key.ends_with("_web") {
                            "web".to_string()
                        } else {
                            "other".to_string()
                        }
                    }),
            })
        });
        acc.pids.insert(log.pid);
        acc.process_names.insert(log.process_name.clone());
        acc.active_connections += 1;
        acc.bytes_in = acc.bytes_in.saturating_add(log.bytes_in);
        acc.bytes_out = acc.bytes_out.saturating_add(log.bytes_out);
        match log.route_type.as_str() {
            "proxy" | "tun_proxy" => acc.proxy_connections += 1,
            "direct" => acc.direct_connections += 1,
            _ => {}
        }
        if log.route_type != "local" && acc.top_sites.len() < 5 {
            let site_label = log
                .service_label
                .as_deref()
                .map(|s| format!("{s} ({})", log.remote_host))
                .unwrap_or_else(|| log.remote_host.clone());
            if !acc.top_sites.contains(&site_label) {
                acc.top_sites.push(site_label);
            }
        }
    }

    let mut tools: Vec<ToolTrafficSummaryDto> =
        tool_acc.into_values().map(|acc| acc.into_dto()).collect();
    tools.sort_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| b.active_connections.cmp(&a.active_connections))
            .then_with(|| a.tool_name.cmp(&b.tool_name))
    });

    let summary = TrafficSummaryDto {
        running_tool_count: tools.len(),
        active_connection_count,
        total_bytes_in,
        total_bytes_out,
        total_bytes: total_bytes_in.saturating_add(total_bytes_out),
        proxy_connection_count,
        direct_connection_count,
        local_connection_count,
        bytes_available,
    };

    Ok(TrafficOverviewDto {
        sampled_at,
        local_ips: interfaces,
        system_proxy: proxy_info,
        summary,
        tools,
        logs: merged_logs,
    })
}

struct ToolTrafficAcc {
    tool: MatchedTool,
    pids: HashSet<u32>,
    process_names: HashSet<String>,
    active_connections: usize,
    bytes_in: u64,
    bytes_out: u64,
    proxy_connections: usize,
    direct_connections: usize,
    top_sites: Vec<String>,
}

impl ToolTrafficAcc {
    fn new(tool: MatchedTool) -> Self {
        Self {
            tool,
            pids: HashSet::new(),
            process_names: HashSet::new(),
            active_connections: 0,
            bytes_in: 0,
            bytes_out: 0,
            proxy_connections: 0,
            direct_connections: 0,
            top_sites: Vec::new(),
        }
    }

    fn into_dto(self) -> ToolTrafficSummaryDto {
        let mut pids: Vec<u32> = self.pids.into_iter().collect();
        pids.sort_unstable();
        let mut process_names: Vec<String> = self.process_names.into_iter().collect();
        process_names.sort();
        ToolTrafficSummaryDto {
            tool_key: self.tool.key,
            tool_name: self.tool.name,
            mode: self.tool.mode,
            pids,
            process_names,
            active_connections: self.active_connections,
            bytes_in: self.bytes_in,
            bytes_out: self.bytes_out,
            total_bytes: self.bytes_in.saturating_add(self.bytes_out),
            proxy_connections: self.proxy_connections,
            direct_connections: self.direct_connections,
            top_sites: self.top_sites,
        }
    }
}

fn connection_key(
    pid: u32,
    proto: &str,
    local_ip: &str,
    local_port: u16,
    remote_ip: &str,
    remote_port: u16,
) -> String {
    format!("{pid}:{proto}:{local_ip}:{local_port}->{remote_ip}:{remote_port}")
}

fn merge_traffic_history(
    history: &mut VecDeque<TrafficLogEntryDto>,
    current: Vec<TrafficLogEntryDto>,
    active_ids: &HashSet<String>,
) {
    // 1. 先记录旧值用于计算 delta_bytes，并将不再活跃的旧记录标记为已关闭
    let mut prev_totals: HashMap<String, u64> = HashMap::new();
    for item in history.iter_mut() {
        prev_totals.insert(item.id.clone(), item.total_bytes);
        if !active_ids.contains(&item.id) {
            item.active = false;
            item.delta_bytes = 0;
            if item.state == "ESTABLISHED" || item.state == "ACTIVE" {
                item.state = "CLOSED".to_string();
            }
        }
    }

    // 2. 移除将被最新快照更新的旧条目，按活跃优先 + 总流量排序后置顶插入
    history.retain(|item| !active_ids.contains(&item.id));

    let mut fresh: Vec<TrafficLogEntryDto> = current
        .into_iter()
        .map(|mut item| {
            if let Some(prev) = prev_totals.get(&item.id) {
                item.delta_bytes = item.total_bytes.saturating_sub(*prev);
            }
            item
        })
        .collect();

    fresh.sort_by(|a, b| {
        b.delta_bytes
            .cmp(&a.delta_bytes)
            .then_with(|| b.total_bytes.cmp(&a.total_bytes))
            .then_with(|| a.tool_name.cmp(&b.tool_name))
    });

    for item in fresh.into_iter().rev() {
        history.push_front(item);
    }

    while history.len() > MAX_HISTORY_ENTRIES {
        history.pop_back();
    }
}

// ------------------------------------------------------------------ 进程与 AI 工具匹配

fn is_proxy_daemon(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    PROXY_DAEMON_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

const BROWSER_PROCESS_KEYWORDS: [&str; 14] = [
    "google chrome",
    "chrome",
    "com.apple.webkit.networking",
    "com.apple.webkit",
    "safari",
    "arc",
    "microsoft edge",
    "msedge",
    "firefox",
    "brave",
    "opera",
    "vivaldi",
    "dia",
    "comet",
];

fn is_browser_process(pid: u32, process_name: &str, processes: &HashMap<u32, ProcessInfo>) -> bool {
    let check = |s: &str| {
        let lower = s.to_ascii_lowercase();
        !is_worksinan_self(&lower) && BROWSER_PROCESS_KEYWORDS.iter().any(|kw| lower.contains(kw))
    };
    if check(process_name) {
        return true;
    }
    let mut cur = pid;
    for _ in 0..4 {
        let Some(info) = processes.get(&cur) else {
            break;
        };
        if check(&info.comm) || check(&info.args) {
            return true;
        }
        if info.ppid > 1 && info.ppid != cur {
            cur = info.ppid;
        } else {
            break;
        }
    }
    false
}

/// 将浏览器连接中指向已知 AI Web 服务的域名识别为对应的 Web 端 AI 工具
fn match_browser_web_ai_tool(remote_host: &str) -> Option<MatchedTool> {
    let host = remote_host.trim().to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let rules: &[(&[&str], &str, &str)] = &[
        (
            &[
                "gemini.google.com",
                "aistudio.google.com",
                "generativelanguage.googleapis.com",
                "clients6.google.com",
                "bard.google.com",
                "1e100.net",
            ],
            "gemini_web",
            "Gemini / Google AI (Web)",
        ),
        (
            &[
                "chatgpt.com",
                "chat.openai.com",
                "openai.com",
                "oaistatic.com",
            ],
            "chatgpt_web",
            "ChatGPT (Web)",
        ),
        (
            &["claude.ai", "anthropic.com"],
            "claude_web",
            "Claude (Web)",
        ),
        (&["deepseek.com"], "deepseek_web", "DeepSeek (Web)"),
        (&["perplexity.ai"], "perplexity_web", "Perplexity (Web)"),
        (&["grok.com", "x.ai"], "grok_web", "Grok (Web)"),
        (
            &["kimi.moonshot.cn", "kimi.com", "moonshot.cn"],
            "kimi_web",
            "Kimi (Web)",
        ),
        (&["doubao.com"], "doubao_web", "豆包 (Web)"),
        (&["yuanbao.tencent.com"], "yuanbao_web", "腾讯元宝 (Web)"),
    ];

    for (patterns, key, name) in rules {
        if patterns.iter().any(|p| host.contains(p)) {
            return Some(MatchedTool {
                key: (*key).to_string(),
                name: (*name).to_string(),
                mode: "web".to_string(),
            });
        }
    }
    None
}

fn is_worksinan_self(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("worksinan") || lower.contains("workassistant")
}

fn match_ai_tool(
    pid: u32,
    process_name: &str,
    processes: &HashMap<u32, ProcessInfo>,
    configured_tools: &HashMap<String, ToolDef>,
    running_pids: &HashMap<u32, (String, String)>,
) -> Option<MatchedTool> {
    // 1. 优先匹配 WorkSinan 正在直接托管执行的任务 PID（及其子进程）
    let mut walk = pid;
    for _ in 0..8 {
        if let Some((tool_key, tool_name)) = running_pids.get(&walk) {
            let mode = configured_tools
                .get(tool_key)
                .map(|t| t.mode.clone())
                .unwrap_or_else(|| "cli".to_string());
            return Some(MatchedTool {
                key: tool_key.clone(),
                name: tool_name.clone(),
                mode,
            });
        }
        match processes.get(&walk) {
            Some(info) if info.ppid > 1 && info.ppid != walk => walk = info.ppid,
            _ => break,
        }
    }

    // 2. 检查当前进程及祖先链（最多向上 6 层，覆盖 Electron Helper / node / language_server 子进程）
    let mut candidates: Vec<String> = Vec::new();
    if !process_name.trim().is_empty() {
        candidates.push(process_name.to_ascii_lowercase());
    }
    let mut cur = pid;
    for _ in 0..6 {
        if let Some(info) = processes.get(&cur) {
            if !info.comm.is_empty() {
                candidates.push(info.comm.to_ascii_lowercase());
            }
            if !info.args.is_empty() {
                candidates.push(info.args.to_ascii_lowercase());
            }
            if info.ppid > 1 && info.ppid != cur {
                cur = info.ppid;
            } else {
                break;
            }
        } else {
            break;
        }
    }

    if candidates
        .first()
        .map(|s| is_worksinan_self(s))
        .unwrap_or(false)
    {
        return None;
    }

    // 2a. 先匹配 tools.yaml 中配置的工具
    for text in &candidates {
        if is_proxy_daemon(text) {
            continue;
        }
        if let Some(matched) = match_configured_tool_text(text, configured_tools) {
            return Some(matched);
        }
    }

    // 2b. 再匹配常见内置 AI 工具特征
    for text in &candidates {
        if is_proxy_daemon(text) {
            continue;
        }
        for rule in BUILTIN_AI_TOOL_RULES {
            if rule.keywords.iter().any(|kw| token_matches(text, kw)) {
                return Some(MatchedTool {
                    key: rule.key.to_string(),
                    name: rule.name.to_string(),
                    mode: rule.mode.to_string(),
                });
            }
        }
    }

    None
}

fn match_configured_tool_text(
    lower_text: &str,
    configured_tools: &HashMap<String, ToolDef>,
) -> Option<MatchedTool> {
    for (key, tool) in configured_tools {
        let exec_base = std::path::Path::new(&tool.executable)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&tool.executable)
            .to_ascii_lowercase();
        let name_lower = tool.name.to_ascii_lowercase();

        // 避免过短的通用词（如 "ai" / "sh"）造成误报
        if exec_base.len() >= 3 && token_matches(lower_text, &exec_base) {
            return Some(MatchedTool {
                key: key.clone(),
                name: tool.name.clone(),
                mode: tool.mode.clone(),
            });
        }
        if name_lower.len() >= 4 && token_matches(lower_text, &name_lower) {
            return Some(MatchedTool {
                key: key.clone(),
                name: tool.name.clone(),
                mode: tool.mode.clone(),
            });
        }
    }
    None
}

/// 边界敏感匹配，避免 "agy" 命中 "legacy" 或 "cursor" 命中无关词中的子串
fn token_matches(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_idx = abs + nlen;
        let right_ok = right_idx >= bytes.len() || !bytes[right_idx].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

// ------------------------------------------------------------------ 代理 / 直连判定与服务标签

fn is_loopback_ip(ip: &str) -> bool {
    ip == "127.0.0.1"
        || ip == "::1"
        || ip.starts_with("127.")
        || ip.eq_ignore_ascii_case("localhost")
}

/// RFC 2544 / Clash / Sing-box / Surge Fake-IP 常用段 198.18.0.0/15
pub(crate) fn is_fake_ip(ip: &str) -> bool {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            let octets = v4.octets();
            octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)
        }
        _ => false,
    }
}

pub(crate) fn classify_route(
    local_ip: &str,
    remote_ip: &str,
    remote_port: u16,
    iface_by_ip: &HashMap<String, &LocalInterfaceDto>,
    proxy_info: &SystemProxyDto,
    proxy_ports: &HashSet<u16>,
) -> (String, String) {
    // 1. 连接目标为本机回环地址：判断是本地代理端口还是普通本机服务（如 MCP / Ollama）
    if is_loopback_ip(remote_ip) {
        if proxy_ports.contains(&remote_port) || COMMON_PROXY_PORTS.contains(&remote_port) {
            return (
                "proxy".to_string(),
                format!("本地代理 ({remote_ip}:{remote_port})"),
            );
        }
        return (
            "local".to_string(),
            format!("本机回环 ({remote_ip}:{remote_port})"),
        );
    }

    // 2. 目标地址命中 Fake-IP 段（透明代理 DNS 劫持）
    if is_fake_ip(remote_ip) {
        return ("tun_proxy".to_string(), "TUN Fake-IP 代理".to_string());
    }

    // 3. 本机源 IP 属于 TUN / VPN 虚拟网卡（如 macOS utun8: 172.19.0.1）
    if let Some(iface) = iface_by_ip.get(local_ip) {
        if iface.is_tun {
            return (
                "tun_proxy".to_string(),
                format!("TUN 代理 ({} · {})", iface.name, iface.ip),
            );
        }
        // 物理网卡出站：检查是否直连到了外部代理主机
        for ep in [
            proxy_info.http_proxy.as_deref(),
            proxy_info.https_proxy.as_deref(),
            proxy_info.socks_proxy.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if ep == format!("{remote_ip}:{remote_port}") {
                return ("proxy".to_string(), format!("系统代理 ({ep})"));
            }
        }
        return (
            "direct".to_string(),
            format!("直连 ({} · {})", iface.name, iface.ip),
        );
    }

    // 4. 未匹配到网卡表时，检查是否匹配系统代理地址
    for ep in [
        proxy_info.http_proxy.as_deref(),
        proxy_info.https_proxy.as_deref(),
        proxy_info.socks_proxy.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if ep == format!("{remote_ip}:{remote_port}") {
            return ("proxy".to_string(), format!("系统代理 ({ep})"));
        }
    }

    ("direct".to_string(), format!("直连 ({local_ip})"))
}

pub(crate) fn infer_service_label(
    remote_host: &str,
    remote_ip: &str,
    remote_port: u16,
    route_type: &str,
) -> Option<String> {
    if route_type == "proxy" {
        return Some("本地代理".to_string());
    }
    if route_type == "local" {
        return match remote_port {
            18765 => Some("WorkSinan MCP".to_string()),
            11434 => Some("Ollama 本地模型".to_string()),
            1234 => Some("LM Studio 本地模型".to_string()),
            _ => Some("本机服务".to_string()),
        };
    }

    let host = remote_host.to_ascii_lowercase();
    let rules: &[(&str, &str)] = &[
        ("openai.com", "OpenAI"),
        ("chatgpt.com", "OpenAI"),
        ("anthropic.com", "Anthropic"),
        ("claude.ai", "Anthropic"),
        ("googleapis.com", "Google AI"),
        ("1e100.net", "Google"),
        ("google.com", "Google"),
        ("deepseek.com", "DeepSeek"),
        ("cursor.sh", "Cursor"),
        ("cursor.com", "Cursor"),
        ("trae.ai", "TRAE"),
        ("byteoversea", "ByteDance / TRAE"),
        ("bytedance", "ByteDance"),
        ("githubcopilot.com", "GitHub Copilot"),
        ("github.com", "GitHub"),
        ("githubusercontent.com", "GitHub"),
        ("cloudflare", "Cloudflare"),
        ("amazonaws.com", "AWS"),
        ("azure", "Microsoft Azure"),
        ("microsoft.com", "Microsoft"),
        ("codeium.com", "Codeium / Windsurf"),
        ("tencent", "Tencent"),
        ("aliyun", "Aliyun"),
        ("volces.com", "火山引擎"),
    ];
    for (pattern, label) in rules {
        if host.contains(pattern) {
            return Some((*label).to_string());
        }
    }
    if is_fake_ip(remote_ip) {
        return Some("代理分流".to_string());
    }
    None
}

fn extract_port_from_endpoint(ep: &str) -> Option<u16> {
    let trimmed = ep.trim();
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host_port = without_scheme.split('/').next().unwrap_or(without_scheme);
    let (_, port_str) = host_port.rsplit_once(':')?;
    port_str.parse::<u16>().ok()
}

fn build_proxy_summary(info: &SystemProxyDto) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(p) = &info.https_proxy {
        parts.push(format!("HTTPS {p}"));
    } else if let Some(p) = &info.http_proxy {
        parts.push(format!("HTTP {p}"));
    }
    if let Some(p) = &info.socks_proxy {
        parts.push(format!("SOCKS {p}"));
    }
    if info.tun_detected {
        parts.push(format!("TUN 透明代理 ({})", info.tun_interfaces.join(", ")));
    }
    if parts.is_empty() {
        "直连（未检测到系统代理或 TUN 网卡）".to_string()
    } else {
        parts.join(" · ")
    }
}

// ------------------------------------------------------------------ 反向 DNS 缓存

async fn resolve_hostnames_cached(
    ips: &[String],
    state_lock: &std::sync::Arc<std::sync::Mutex<TrafficMonitorState>>,
) -> HashMap<String, Option<String>> {
    let mut result: HashMap<String, Option<String>> = HashMap::new();
    let mut missing: Vec<String> = Vec::new();

    if let Ok(guard) = state_lock.lock() {
        for ip in ips {
            if let Some(cached) = guard.lookup_cached_dns(ip) {
                result.insert(ip.clone(), cached);
            } else if missing.len() < MAX_DNS_LOOKUPS_PER_POLL {
                missing.push(ip.clone());
            }
        }
    }

    if missing.is_empty() {
        return result;
    }

    let mut handles = Vec::with_capacity(missing.len());
    for ip in missing {
        handles.push(tokio::spawn(async move {
            let host = reverse_dns_lookup(&ip).await;
            (ip, host)
        }));
    }

    let mut newly_resolved: Vec<(String, Option<String>)> = Vec::new();
    for handle in handles {
        if let Ok((ip, host)) = handle.await {
            result.insert(ip.clone(), host.clone());
            newly_resolved.push((ip, host));
        }
    }

    if let Ok(mut guard) = state_lock.lock() {
        for (ip, host) in newly_resolved {
            guard.put_dns(ip, host);
        }
    }

    result
}

async fn reverse_dns_lookup(ip: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = tokio::process::Command::new("/usr/bin/dscacheutil");
        cmd.args(["-q", "host", "-a", "ip_address", ip]);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_millis(350), cmd.output()).await {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if let Some(rest) = line.trim().strip_prefix("name:") {
                        let host = rest.trim().trim_end_matches('.');
                        if !host.is_empty() && host != ip {
                            return Some(host.to_string());
                        }
                    }
                }
            }
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        let ip_owned = ip.to_string();
        let mut cmd = monitor_command("nslookup");
        cmd.arg(&ip_owned);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_millis(450), cmd.output()).await {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    let trimmed = line.trim();
                    if let Some(rest) = trimmed
                        .strip_prefix("Name:")
                        .or_else(|| trimmed.strip_prefix("名称:"))
                    {
                        let host = rest.trim().trim_end_matches('.');
                        if !host.is_empty() && host != ip_owned {
                            return Some(host.to_string());
                        }
                    }
                }
            }
        }
        None
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = ip;
        None
    }
}

// ------------------------------------------------------------------ 平台解析器（纯函数，便于单测）

pub(crate) fn is_tun_interface_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("utun")
        || lower.starts_with("tun")
        || lower.starts_with("tap")
        || lower.starts_with("ppp")
        || lower.starts_with("wg")
        || lower.starts_with("ipsec")
        || lower.contains("wintun")
        || lower.contains("clash")
        || lower.contains("mihomo")
        || lower.contains("sing-box")
        || lower.contains("tailscale")
        || lower.contains("wireguard")
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_ifconfig(output: &str) -> Vec<LocalInterfaceDto> {
    let mut result = Vec::new();
    let mut current_iface: Option<String> = None;

    for line in output.lines() {
        if !line.starts_with('\t') && !line.starts_with(' ') {
            if let Some((name, _)) = line.split_once(':') {
                current_iface = Some(name.trim().to_string());
            }
            continue;
        }
        let Some(iface) = current_iface.as_ref() else {
            continue;
        };
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("inet ") {
            if let Some(ip) = rest.split_whitespace().next() {
                let is_loopback = is_loopback_ip(ip) || iface.starts_with("lo");
                let is_tun = !is_loopback && is_tun_interface_name(iface);
                result.push(LocalInterfaceDto {
                    name: iface.clone(),
                    ip: ip.to_string(),
                    is_tun,
                    is_loopback,
                });
            }
        }
    }

    result
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_scutil_proxy(output: &str) -> SystemProxyDto {
    let mut kv: HashMap<String, String> = HashMap::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some((k, v)) = trimmed.split_once(':') {
            kv.insert(k.trim().to_string(), v.trim().to_string());
        }
    }

    let get_enabled = |flag: &str| kv.get(flag).map(|v| v == "1").unwrap_or(false);
    let build_ep = |host_key: &str, port_key: &str| -> Option<String> {
        let host = kv.get(host_key)?.trim();
        let port = kv.get(port_key)?.trim();
        if host.is_empty() || port.is_empty() || port == "0" {
            None
        } else {
            Some(format!("{host}:{port}"))
        }
    };

    let mut http_proxy = if get_enabled("HTTPEnable") {
        build_ep("HTTPProxy", "HTTPPort")
    } else {
        None
    };
    let mut https_proxy = if get_enabled("HTTPSEnable") {
        build_ep("HTTPSProxy", "HTTPSPort")
    } else {
        None
    };
    let mut socks_proxy = if get_enabled("SOCKSEnable") {
        build_ep("SOCKSProxy", "SOCKSPort")
    } else {
        None
    };

    // 同时参考进程环境变量（CLI 工具常通过环境变量配置代理）
    if http_proxy.is_none() {
        http_proxy = env_proxy_endpoint(&["HTTP_PROXY", "http_proxy"]);
    }
    if https_proxy.is_none() {
        https_proxy = env_proxy_endpoint(&["HTTPS_PROXY", "https_proxy"]);
    }
    if socks_proxy.is_none() {
        socks_proxy = env_proxy_endpoint(&["ALL_PROXY", "all_proxy"]);
    }

    let enabled = http_proxy.is_some() || https_proxy.is_some() || socks_proxy.is_some();
    SystemProxyDto {
        enabled,
        http_proxy,
        https_proxy,
        socks_proxy,
        tun_detected: false,
        tun_interfaces: Vec::new(),
        summary: String::new(),
    }
}

fn env_proxy_endpoint(keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Ok(val) = std::env::var(k) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let cleaned = trimmed
                    .split_once("://")
                    .map(|(_, rest)| rest)
                    .unwrap_or(trimmed)
                    .trim_end_matches('/');
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

/// 解析 macOS `netstat -n -v` 里的地址列（如 `192.168.1.227.61308`、`::1.443`、`*.*`）
#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_netstat_addr(addr: &str) -> (String, u16) {
    let trimmed = addr.trim();
    if trimmed == "*.*" || trimmed.is_empty() {
        return ("*".to_string(), 0);
    }
    if let Some((ip_part, port_part)) = trimmed.rsplit_once('.') {
        let port = port_part.parse::<u16>().unwrap_or(0);
        // 去掉 IPv6 scope id（如 fe80::1%en0）
        let clean_ip = ip_part.split('%').next().unwrap_or(ip_part);
        (clean_ip.to_string(), port)
    } else {
        (trimmed.to_string(), 0)
    }
}

/// 解析 macOS `netstat -n -v -p tcp` / `-p udp` 输出
#[cfg(any(target_os = "macos", test))]
fn parse_macos_netstat_verbose(output: &str) -> Vec<RawSocket> {
    let mut sockets = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Active ") || trimmed.starts_with("Proto ") {
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.len() < 10 {
            continue;
        }
        let proto_raw = tokens[0].to_ascii_lowercase();
        if !proto_raw.starts_with("tcp") && !proto_raw.starts_with("udp") {
            continue;
        }
        let protocol = proto_raw.to_ascii_uppercase();
        let (local_ip, local_port) = parse_macos_netstat_addr(tokens[3]);
        let (remote_ip, remote_port) = parse_macos_netstat_addr(tokens[4]);

        // TCP 行第 6 列是 (state)（非数字），UDP 行 (state) 为空，第 6 列直接是 rxbytes
        let (state, rx_idx) = if tokens[5].parse::<u64>().is_ok() {
            (String::new(), 5usize)
        } else {
            (tokens[5].to_string(), 6usize)
        };

        if tokens.len() <= rx_idx + 4 {
            continue;
        }
        let bytes_in = tokens[rx_idx].parse::<u64>().unwrap_or(0);
        let bytes_out = tokens[rx_idx + 1].parse::<u64>().unwrap_or(0);

        // rxbytes, txbytes, rhiwat, shiwat 之后是 process:pid（进程名可能包含空格，如 "Codex (Aperitif):52267"）
        let proc_start = rx_idx + 4;
        let Some((process_name, pid)) = extract_process_pid(&tokens[proc_start..]) else {
            continue;
        };

        sockets.push(RawSocket {
            protocol,
            local_ip,
            local_port,
            remote_ip,
            remote_port,
            state,
            bytes_in,
            bytes_out,
            process_name,
            pid,
        });
    }
    sockets
}

#[cfg(any(target_os = "macos", test))]
fn extract_process_pid(slice: &[&str]) -> Option<(String, u32)> {
    let mut parts: Vec<&str> = Vec::new();
    // 进程名最多跨 6 个空格分词，防止误扫到后面的列
    for token in slice.iter().take(6) {
        if let Some((prefix, pid_str)) = token.rsplit_once(':') {
            if !pid_str.is_empty() && pid_str.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(pid) = pid_str.parse::<u32>() {
                    if !prefix.is_empty() {
                        parts.push(prefix);
                    }
                    let name = parts.join(" ");
                    return Some((name, pid));
                }
            }
        }
        parts.push(token);
    }
    None
}

// ------------------------------------------------------------------ 平台命令采集实现

async fn collect_local_interfaces() -> Vec<LocalInterfaceDto> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = tokio::process::Command::new("/sbin/ifconfig");
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(3), cmd.output()).await {
            if out.status.success() {
                return parse_macos_ifconfig(&String::from_utf8_lossy(&out.stdout));
            }
        }
        Vec::new()
    }

    #[cfg(target_os = "windows")]
    {
        let mut cmd = monitor_command("powershell");
        cmd.args([
            "-NoProfile",
            "-Command",
            "Get-NetIPAddress -AddressFamily IPv4 | Select-Object InterfaceAlias,IPAddress | ConvertTo-Json -Compress",
        ]);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(4), cmd.output()).await {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                    let arr = match val {
                        serde_json::Value::Array(a) => a,
                        obj @ serde_json::Value::Object(_) => vec![obj],
                        _ => Vec::new(),
                    };
                    let mut list = Vec::new();
                    for item in arr {
                        let name = item
                            .get("InterfaceAlias")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let ip = item
                            .get("IPAddress")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if !ip.is_empty() {
                            let is_loopback = is_loopback_ip(&ip);
                            let is_tun = !is_loopback && is_tun_interface_name(&name);
                            list.push(LocalInterfaceDto {
                                name,
                                ip,
                                is_tun,
                                is_loopback,
                            });
                        }
                    }
                    return list;
                }
            }
        }
        Vec::new()
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Vec::new()
    }
}

async fn collect_system_proxy() -> SystemProxyDto {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = tokio::process::Command::new("/usr/sbin/scutil");
        cmd.arg("--proxy");
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(3), cmd.output()).await {
            if out.status.success() {
                return parse_macos_scutil_proxy(&String::from_utf8_lossy(&out.stdout));
            }
        }
        parse_macos_scutil_proxy("")
    }

    #[cfg(target_os = "windows")]
    {
        let mut info = SystemProxyDto {
            enabled: false,
            http_proxy: env_proxy_endpoint(&["HTTP_PROXY", "http_proxy"]),
            https_proxy: env_proxy_endpoint(&["HTTPS_PROXY", "https_proxy"]),
            socks_proxy: env_proxy_endpoint(&["ALL_PROXY", "all_proxy"]),
            tun_detected: false,
            tun_interfaces: Vec::new(),
            summary: String::new(),
        };
        let mut cmd = monitor_command("powershell");
        cmd.args([
            "-NoProfile",
            "-Command",
            "Get-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings' | Select-Object ProxyEnable,ProxyServer | ConvertTo-Json -Compress",
        ]);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(4), cmd.output()).await {
            if out.status.success() {
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    let enabled = val.get("ProxyEnable").and_then(|v| v.as_i64()) == Some(1);
                    if enabled {
                        if let Some(server) = val.get("ProxyServer").and_then(|v| v.as_str()) {
                            let s = server.trim();
                            if !s.is_empty() {
                                info.http_proxy = Some(s.to_string());
                                info.https_proxy = Some(s.to_string());
                            }
                        }
                    }
                }
            }
        }
        info.enabled =
            info.http_proxy.is_some() || info.https_proxy.is_some() || info.socks_proxy.is_some();
        info
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let http_proxy = env_proxy_endpoint(&["HTTP_PROXY", "http_proxy"]);
        let https_proxy = env_proxy_endpoint(&["HTTPS_PROXY", "https_proxy"]);
        let socks_proxy = env_proxy_endpoint(&["ALL_PROXY", "all_proxy"]);
        let enabled = http_proxy.is_some() || https_proxy.is_some() || socks_proxy.is_some();
        SystemProxyDto {
            enabled,
            http_proxy,
            https_proxy,
            socks_proxy,
            tun_detected: false,
            tun_interfaces: Vec::new(),
            summary: String::new(),
        }
    }
}

async fn collect_processes() -> HashMap<u32, ProcessInfo> {
    #[cfg(not(target_os = "windows"))]
    {
        let mut map = HashMap::new();
        let mut cmd = tokio::process::Command::new("/bin/ps");
        cmd.args(["-axo", "pid=,ppid=,comm=,args="]);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(3), cmd.output()).await {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let mut parts = trimmed.splitn(4, char::is_whitespace);
                    let Some(pid_s) = parts.next() else { continue };
                    let rest1 = parts.next().unwrap_or("").trim_start();
                    // 因为 splitn(4, ...) 对连续空格会切出空串，改为手动解析前 2 个数字列
                    let _ = rest1;
                    if let Some(info) = parse_unix_ps_line(trimmed) {
                        map.insert(info.pid, info);
                    }
                    let _ = pid_s;
                }
            }
        }
        map
    }

    #[cfg(target_os = "windows")]
    {
        let mut map = HashMap::new();
        let mut cmd = monitor_command("powershell");
        cmd.args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name,CommandLine | ConvertTo-Json -Compress",
        ]);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(5), cmd.output()).await {
            if out.status.success() {
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    let arr = match val {
                        serde_json::Value::Array(a) => a,
                        obj @ serde_json::Value::Object(_) => vec![obj],
                        _ => Vec::new(),
                    };
                    for item in arr {
                        let pid =
                            item.get("ProcessId").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        let ppid = item
                            .get("ParentProcessId")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0) as u32;
                        let comm = item
                            .get("Name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let args = item
                            .get("CommandLine")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if pid > 0 {
                            map.insert(
                                pid,
                                ProcessInfo {
                                    pid,
                                    ppid,
                                    comm,
                                    args,
                                },
                            );
                        }
                    }
                }
            }
        }
        map
    }
}

#[cfg(any(not(target_os = "windows"), test))]
fn parse_unix_ps_line(line: &str) -> Option<ProcessInfo> {
    let trimmed = line.trim();
    let (pid_s, rest) = split_first_token(trimmed)?;
    let pid = pid_s.parse::<u32>().ok()?;
    let (ppid_s, rest) = split_first_token(rest)?;
    let ppid = ppid_s.parse::<u32>().ok()?;
    let (comm_s, args_s) = split_first_token(rest)?;
    let comm = std::path::Path::new(comm_s)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(comm_s)
        .to_string();
    Some(ProcessInfo {
        pid,
        ppid,
        comm,
        args: args_s.trim().to_string(),
    })
}

#[cfg(any(not(target_os = "windows"), test))]
fn split_first_token(s: &str) -> Option<(&str, &str)> {
    let trimmed = s.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.find(char::is_whitespace) {
        Some(idx) => Some((&trimmed[..idx], trimmed[idx..].trim_start())),
        None => Some((trimmed, "")),
    }
}

async fn collect_sockets() -> (Vec<RawSocket>, bool) {
    #[cfg(target_os = "macos")]
    {
        let tcp_fut = async {
            let mut cmd = tokio::process::Command::new("/usr/sbin/netstat");
            cmd.args(["-n", "-v", "-p", "tcp"]);
            tokio::time::timeout(Duration::from_secs(4), cmd.output()).await
        };
        let udp_fut = async {
            let mut cmd = tokio::process::Command::new("/usr/sbin/netstat");
            cmd.args(["-n", "-v", "-p", "udp"]);
            tokio::time::timeout(Duration::from_secs(4), cmd.output()).await
        };
        let (tcp_res, udp_res) = tokio::join!(tcp_fut, udp_fut);
        let mut all = Vec::new();
        if let Ok(Ok(out)) = tcp_res {
            if out.status.success() && !out.stdout.is_empty() {
                all.extend(parse_macos_netstat_verbose(&String::from_utf8_lossy(
                    &out.stdout,
                )));
            }
        }
        if let Ok(Ok(out)) = udp_res {
            if out.status.success() && !out.stdout.is_empty() {
                all.extend(parse_macos_netstat_verbose(&String::from_utf8_lossy(
                    &out.stdout,
                )));
            }
        }
        if !all.is_empty() {
            return (all, true);
        }

        // macOS 15+ 下未签名/普通桌面应用进程调用 netstat -n -v 可能静默返回空输出（退出码 0），
        // 自动回退到 lsof -F 机器可读模式，稳定采集当前用户的全部 TCP/UDP 实时连接。
        let mut lsof = tokio::process::Command::new("/usr/sbin/lsof");
        lsof.args(["-nP", "-iTCP", "-iUDP", "-F", "pcPtTn"]);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(4), lsof.output()).await {
            if !out.stdout.is_empty() {
                let sockets = parse_macos_lsof_fields(&String::from_utf8_lossy(&out.stdout));
                return (sockets, false);
            }
        }
        (Vec::new(), false)
    }

    #[cfg(target_os = "windows")]
    {
        let mut cmd = monitor_command("netstat");
        cmd.args(["-ano"]);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(4), cmd.output()).await {
            if out.status.success() {
                let sockets = parse_windows_netstat_ano(&String::from_utf8_lossy(&out.stdout));
                return (sockets, false);
            }
        }
        (Vec::new(), false)
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        (Vec::new(), false)
    }
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_netstat_ano(output: &str) -> Vec<RawSocket> {
    let mut sockets = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.len() < 4 {
            continue;
        }
        let proto = tokens[0].to_ascii_uppercase();
        if proto != "TCP" && proto != "UDP" {
            continue;
        }
        let (local_ip, local_port) = split_colon_addr(tokens[1]);
        let (remote_ip, remote_port) = split_colon_addr(tokens[2]);
        let (state, pid_str) = if proto == "TCP" && tokens.len() >= 5 {
            (tokens[3].to_string(), tokens[4])
        } else {
            (String::new(), tokens[3])
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        sockets.push(RawSocket {
            protocol: proto,
            local_ip,
            local_port,
            remote_ip,
            remote_port,
            state,
            bytes_in: 0,
            bytes_out: 0,
            process_name: format!("pid:{pid}"),
            pid,
        });
    }
    sockets
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_lsof_fields(output: &str) -> Vec<RawSocket> {
    let mut sockets = Vec::new();
    let mut seen: HashSet<(u32, String, String, u16, String, u16)> = HashSet::new();

    let mut cur_pid: u32 = 0;
    let mut cur_comm = String::new();
    let mut fd_active = false;
    let mut fd_ip_ver = String::new();
    let mut fd_proto = String::new();
    let mut fd_name = String::new();
    let mut fd_state = String::new();

    #[allow(clippy::too_many_arguments)]
    let flush_fd = |sockets: &mut Vec<RawSocket>,
                    seen: &mut HashSet<(u32, String, String, u16, String, u16)>,
                    pid: u32,
                    comm: &str,
                    ip_ver: &str,
                    proto: &str,
                    name: &str,
                    state: &str| {
        if pid == 0 || name.is_empty() || state.eq_ignore_ascii_case("CLOSED") {
            return;
        }
        let proto_upper = proto.to_ascii_uppercase();
        if proto_upper != "TCP" && proto_upper != "UDP" {
            return;
        }
        let suffix = if ip_ver.eq_ignore_ascii_case("IPv6") {
            "6"
        } else if ip_ver.eq_ignore_ascii_case("IPv4") {
            "4"
        } else {
            ""
        };
        let protocol = format!("{proto_upper}{suffix}");

        let (local_ip, local_port, remote_ip, remote_port) =
            if let Some((lhs, rhs)) = name.split_once("->") {
                let (lip, lport) = split_colon_addr(lhs);
                let (rip, rport) = split_colon_addr(rhs);
                (lip, lport, rip, rport)
            } else {
                let (lip, lport) = split_colon_addr(name);
                (lip, lport, "*".to_string(), 0)
            };

        let key = (
            pid,
            protocol.clone(),
            local_ip.clone(),
            local_port,
            remote_ip.clone(),
            remote_port,
        );
        if !seen.insert(key) {
            return;
        }

        sockets.push(RawSocket {
            protocol,
            local_ip,
            local_port,
            remote_ip,
            remote_port,
            state: state.to_string(),
            bytes_in: 0,
            bytes_out: 0,
            process_name: comm.to_string(),
            pid,
        });
    };

    for line in output.lines() {
        let Some(first) = line.chars().next() else {
            continue;
        };
        let rest = &line[first.len_utf8()..];
        match first {
            'p' => {
                if fd_active {
                    flush_fd(
                        &mut sockets,
                        &mut seen,
                        cur_pid,
                        &cur_comm,
                        &fd_ip_ver,
                        &fd_proto,
                        &fd_name,
                        &fd_state,
                    );
                    fd_active = false;
                }
                cur_pid = rest.trim().parse::<u32>().unwrap_or(0);
                cur_comm.clear();
                fd_ip_ver.clear();
                fd_proto.clear();
                fd_name.clear();
                fd_state.clear();
            }
            'c' => {
                cur_comm = rest.trim().to_string();
            }
            'f' => {
                if fd_active {
                    flush_fd(
                        &mut sockets,
                        &mut seen,
                        cur_pid,
                        &cur_comm,
                        &fd_ip_ver,
                        &fd_proto,
                        &fd_name,
                        &fd_state,
                    );
                }
                fd_active = true;
                fd_ip_ver.clear();
                fd_proto.clear();
                fd_name.clear();
                fd_state.clear();
            }
            't' => {
                fd_ip_ver = rest.trim().to_string();
            }
            'P' => {
                fd_proto = rest.trim().to_string();
            }
            'n' => {
                fd_name = rest.trim().to_string();
            }
            'T' => {
                if let Some(st) = rest.strip_prefix("ST=") {
                    fd_state = st.trim().to_string();
                }
            }
            _ => {}
        }
    }

    if fd_active {
        flush_fd(
            &mut sockets,
            &mut seen,
            cur_pid,
            &cur_comm,
            &fd_ip_ver,
            &fd_proto,
            &fd_name,
            &fd_state,
        );
    }

    sockets
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn split_colon_addr(addr: &str) -> (String, u16) {
    let trimmed = addr.trim();
    if trimmed == "*:*" || trimmed == "*" || trimmed.is_empty() {
        return ("*".to_string(), 0);
    }
    if let Some((ip, port_s)) = trimmed.rsplit_once(':') {
        let clean_ip = ip
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split('%')
            .next()
            .unwrap_or(ip);
        let port = port_s.parse::<u16>().unwrap_or(0);
        (clean_ip.to_string(), port)
    } else {
        (trimmed.to_string(), 0)
    }
}

// ------------------------------------------------------------------ 单元测试

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn monitor_command_captures_output_without_a_console() {
        const CHILD: &str = "WORKSINAN_MONITOR_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            #[link(name = "kernel32")]
            extern "system" {
                fn GetConsoleWindow() -> *mut std::ffi::c_void;
            }
            // SAFETY: GetConsoleWindow 只查询当前进程关联的控制台，无入参。
            assert!(unsafe { GetConsoleWindow() }.is_null());
            println!("monitor child verified");
            return;
        }

        let exe = std::env::current_exe().unwrap();
        let mut cmd = monitor_command(exe.to_str().unwrap());
        assert!(cmd.get_kill_on_drop());
        let output = cmd
            .env(CHILD, "1")
            .args([
                "monitor_command_captures_output_without_a_console",
                "--nocapture",
            ])
            .output()
            .await
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("monitor child verified"));
    }

    #[test]
    fn parses_macos_ifconfig_physical_and_tun() {
        let sample = "\
lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384
\tinet 127.0.0.1 netmask 0xff000000
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tinet 192.168.1.227 netmask 0xfffffe00 broadcast 192.168.1.255
utun8: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 9000
\tinet 172.19.0.1 --> 172.19.0.1 netmask 0xfffffff0
";
        let ifaces = parse_macos_ifconfig(sample);
        assert_eq!(ifaces.len(), 3);
        assert!(ifaces[0].is_loopback && !ifaces[0].is_tun);
        assert_eq!(ifaces[1].name, "en0");
        assert_eq!(ifaces[1].ip, "192.168.1.227");
        assert!(!ifaces[1].is_tun);
        assert_eq!(ifaces[2].name, "utun8");
        assert_eq!(ifaces[2].ip, "172.19.0.1");
        assert!(ifaces[2].is_tun);
    }

    #[test]
    fn parses_macos_netstat_tcp_and_udp_with_spaces_in_process_name() {
        let sample = "\
Active Internet connections
Proto Recv-Q Send-Q  Local Address          Foreign Address        (state)          rxbytes      txbytes  rhiwat  shiwat          process:pid    state  options
tcp4       0      0  172.19.0.1.61301       104.18.32.47.443       ESTABLISHED        12048         3420  276096  134220      Claude Helper:78539  00102 00000008
udp4       0      0  172.19.0.1.53179       142.250.107.95.443                        556886        11912  786896    9216 Codex (Aperitif):52267  00102 00020000
";
        let sockets = parse_macos_netstat_verbose(sample);
        assert_eq!(sockets.len(), 2);

        assert_eq!(sockets[0].protocol, "TCP4");
        assert_eq!(sockets[0].local_ip, "172.19.0.1");
        assert_eq!(sockets[0].local_port, 61301);
        assert_eq!(sockets[0].remote_ip, "104.18.32.47");
        assert_eq!(sockets[0].remote_port, 443);
        assert_eq!(sockets[0].state, "ESTABLISHED");
        assert_eq!(sockets[0].bytes_in, 12048);
        assert_eq!(sockets[0].bytes_out, 3420);
        assert_eq!(sockets[0].process_name, "Claude Helper");
        assert_eq!(sockets[0].pid, 78539);

        assert_eq!(sockets[1].protocol, "UDP4");
        assert_eq!(sockets[1].remote_ip, "142.250.107.95");
        assert_eq!(sockets[1].remote_port, 443);
        assert_eq!(sockets[1].bytes_in, 556886);
        assert_eq!(sockets[1].bytes_out, 11912);
        assert_eq!(sockets[1].process_name, "Codex (Aperitif)");
        assert_eq!(sockets[1].pid, 52267);
    }

    #[test]
    fn classifies_proxy_tun_direct_and_local_routes() {
        let ifaces = [
            LocalInterfaceDto {
                name: "en0".to_string(),
                ip: "192.168.1.227".to_string(),
                is_tun: false,
                is_loopback: false,
            },
            LocalInterfaceDto {
                name: "utun8".to_string(),
                ip: "172.19.0.1".to_string(),
                is_tun: true,
                is_loopback: false,
            },
        ];
        let by_ip: HashMap<String, &LocalInterfaceDto> =
            ifaces.iter().map(|i| (i.ip.clone(), i)).collect();
        let proxy = SystemProxyDto {
            enabled: true,
            http_proxy: Some("127.0.0.1:7890".to_string()),
            https_proxy: Some("127.0.0.1:7890".to_string()),
            socks_proxy: None,
            tun_detected: true,
            tun_interfaces: vec!["utun8 (172.19.0.1)".to_string()],
            summary: String::new(),
        };
        let mut proxy_ports = HashSet::new();
        proxy_ports.insert(7890);

        let (rt, _) = classify_route("127.0.0.1", "127.0.0.1", 7890, &by_ip, &proxy, &proxy_ports);
        assert_eq!(rt, "proxy");

        let (rt, _) = classify_route(
            "127.0.0.1",
            "127.0.0.1",
            18765,
            &by_ip,
            &proxy,
            &proxy_ports,
        );
        assert_eq!(rt, "local");

        let (rt, _) = classify_route(
            "172.19.0.1",
            "104.18.32.47",
            443,
            &by_ip,
            &proxy,
            &proxy_ports,
        );
        assert_eq!(rt, "tun_proxy");

        let (rt, _) = classify_route(
            "192.168.1.227",
            "198.18.0.42",
            443,
            &by_ip,
            &proxy,
            &proxy_ports,
        );
        assert_eq!(rt, "tun_proxy");

        let (rt, _) = classify_route(
            "192.168.1.227",
            "14.29.32.70",
            443,
            &by_ip,
            &proxy,
            &proxy_ports,
        );
        assert_eq!(rt, "direct");
    }

    #[test]
    fn matches_ai_tool_via_parent_process_and_excludes_proxy_daemons() {
        let mut procs = HashMap::new();
        procs.insert(
            100,
            ProcessInfo {
                pid: 100,
                ppid: 1,
                comm: "Cursor".to_string(),
                args: "/Applications/Cursor.app/Contents/MacOS/Cursor".to_string(),
            },
        );
        procs.insert(
            101,
            ProcessInfo {
                pid: 101,
                ppid: 100,
                comm: "node".to_string(),
                args: "node extensionHost.js".to_string(),
            },
        );
        let configured = HashMap::new();
        let running = HashMap::new();

        let matched = match_ai_tool(101, "node", &procs, &configured, &running).unwrap();
        assert_eq!(matched.key, "cursor_desktop");
        assert_eq!(matched.name, "Cursor");

        assert!(is_proxy_daemon("NekoHelper"));
        assert!(is_proxy_daemon("clash-meta"));
        assert!(!is_proxy_daemon("Codex (Aperitif)"));
    }

    #[test]
    fn parses_scutil_proxy_and_windows_netstat() {
        let scutil = "\
<dictionary> {
  HTTPEnable : 1
  HTTPPort : 7890
  HTTPProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 7891
  SOCKSProxy : 127.0.0.1
}
";
        let p = parse_macos_scutil_proxy(scutil);
        assert!(p.enabled);
        assert_eq!(p.http_proxy.as_deref(), Some("127.0.0.1:7890"));
        assert_eq!(p.socks_proxy.as_deref(), Some("127.0.0.1:7891"));

        let win = "  TCP    192.168.1.10:54321     104.18.32.47:443       ESTABLISHED     4321\n";
        let socks = parse_windows_netstat_ano(win);
        assert_eq!(socks.len(), 1);
        assert_eq!(socks[0].local_ip, "192.168.1.10");
        assert_eq!(socks[0].remote_ip, "104.18.32.47");
        assert_eq!(socks[0].remote_port, 443);
        assert_eq!(socks[0].pid, 4321);
    }

    #[test]
    fn parses_macos_lsof_machine_fields_for_ipv4_ipv6_tcp_and_udp() {
        let sample = "\
p19368
cGemini
f11
tIPv4
PTCP
n172.19.0.1:64809->172.217.114.4:443
TST=CLOSED
f14
tIPv4
PTCP
n172.19.0.1:50474->142.251.151.1:443
TST=ESTABLISHED
f15
tIPv4
PTCP
n172.19.0.1:50474->142.251.151.1:443
TST=ESTABLISHED
p52267
cCodex (Aperitif)
f24
tIPv6
PTCP
n[::1]:54525->[::1]:17891
TST=ESTABLISHED
f30
tIPv4
PUDP
n172.19.0.1:50596->35.190.80.1:443
f31
tIPv4
PTCP
n127.0.0.1:18766
TST=LISTEN
";
        let sockets = parse_macos_lsof_fields(sample);
        // CLOSED 被忽略，重复的 fd 14/15 去重为 1 条，保留 ESTABLISHED/UDP/LISTEN 共 4 条
        assert_eq!(sockets.len(), 4);

        assert_eq!(sockets[0].pid, 19368);
        assert_eq!(sockets[0].process_name, "Gemini");
        assert_eq!(sockets[0].protocol, "TCP4");
        assert_eq!(sockets[0].local_ip, "172.19.0.1");
        assert_eq!(sockets[0].local_port, 50474);
        assert_eq!(sockets[0].remote_ip, "142.251.151.1");
        assert_eq!(sockets[0].remote_port, 443);
        assert_eq!(sockets[0].state, "ESTABLISHED");

        assert_eq!(sockets[1].pid, 52267);
        assert_eq!(sockets[1].process_name, "Codex (Aperitif)");
        assert_eq!(sockets[1].protocol, "TCP6");
        assert_eq!(sockets[1].local_ip, "::1");
        assert_eq!(sockets[1].remote_port, 17891);

        assert_eq!(sockets[2].protocol, "UDP4");
        assert_eq!(sockets[2].remote_ip, "35.190.80.1");
        assert_eq!(sockets[2].remote_port, 443);

        assert_eq!(sockets[3].state, "LISTEN");
        assert_eq!(sockets[3].local_port, 18766);
    }

    #[test]
    fn matches_browser_web_ai_and_excludes_non_ai_sites() {
        let gemini = match_browser_web_ai_tool("gemini.google.com").unwrap();
        assert_eq!(gemini.key, "gemini_web");
        assert_eq!(gemini.mode, "web");

        let aistudio = match_browser_web_ai_tool("aistudio.google.com").unwrap();
        assert_eq!(aistudio.key, "gemini_web");

        let chatgpt = match_browser_web_ai_tool("chatgpt.com").unwrap();
        assert_eq!(chatgpt.key, "chatgpt_web");
        assert_eq!(chatgpt.mode, "web");

        let claude = match_browser_web_ai_tool("claude.ai").unwrap();
        assert_eq!(claude.key, "claude_web");

        let deepseek = match_browser_web_ai_tool("chat.deepseek.com").unwrap();
        assert_eq!(deepseek.key, "deepseek_web");

        assert!(match_browser_web_ai_tool("news.ycombinator.com").is_none());
        assert!(match_browser_web_ai_tool("www.bilibili.com").is_none());
    }

    #[test]
    fn parses_unix_ps_line_with_arguments_and_paths() {
        let with_args = parse_unix_ps_line(
            "  1234    1 /Applications/Cursor.app/Contents/MacOS/Cursor /Applications/Cursor.app/Contents/MacOS/Cursor --flag",
        )
        .unwrap();
        assert_eq!(with_args.pid, 1234);
        assert_eq!(with_args.ppid, 1);
        assert_eq!(with_args.comm, "Cursor");
        assert!(with_args
            .args
            .starts_with("/Applications/Cursor.app/Contents/MacOS/Cursor --flag"));

        let bare = parse_unix_ps_line("5678 1234 node").unwrap();
        assert_eq!(bare.pid, 5678);
        assert_eq!(bare.ppid, 1234);
        assert_eq!(bare.comm, "node");
        assert_eq!(bare.args, "");

        assert!(parse_unix_ps_line("").is_none());
        assert!(parse_unix_ps_line("abc 1 foo").is_none());
    }
}
