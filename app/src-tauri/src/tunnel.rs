//! 内网穿透辅助（Cloudflare Tunnel / Tailscale Funnel）：
//! MCP 服务默认只监听 127.0.0.1，为了在不暴露内网端口的前提下让手机飞书/钉钉/企微
//! 直接回调本地 `/webhook/im/*` 接口，提供本机隧道工具探测与一键启动 Cloudflare Quick Tunnel。

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
}

#[cfg(not(windows))]
fn hide_window(_cmd: &mut Command) {}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStatusDto {
    pub cloudflared_available: bool,
    pub cloudflared_version: Option<String>,
    pub tailscale_available: bool,
    pub tailscale_domain: Option<String>,
    pub running: bool,
    pub public_url: Option<String>,
    pub local_port: u16,
    pub message: String,
}

#[derive(Default)]
pub struct TunnelRuntime {
    child: Option<Child>,
    public_url: Option<String>,
}

impl TunnelRuntime {
    pub fn is_running(&mut self) -> bool {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(None) => return true,
                _ => {
                    self.child = None;
                    self.public_url = None;
                }
            }
        }
        false
    }

    pub fn public_url(&mut self) -> Option<String> {
        if self.is_running() {
            self.public_url.clone()
        } else {
            None
        }
    }

    pub fn stop(&mut self) -> bool {
        self.public_url = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
            return true;
        }
        false
    }
}

fn probe_cmd_version(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    hide_window(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .chain(String::from_utf8_lossy(&out.stderr).lines())
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string());
    line
}

fn probe_tailscale_domain() -> Option<String> {
    let mut cmd = Command::new("tailscale");
    cmd.args(["status", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    hide_window(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let dns = v
        .get("Self")
        .and_then(|s| s.get("DNSName"))
        .and_then(serde_json::Value::as_str)?
        .trim_end_matches('.')
        .trim();
    if dns.is_empty() {
        None
    } else {
        Some(format!("https://{dns}"))
    }
}

pub fn probe_tunnel_status(
    runtime: &Arc<Mutex<TunnelRuntime>>,
    local_port: u16,
) -> TunnelStatusDto {
    let cf_ver = probe_cmd_version("cloudflared", &["--version"]);
    let ts_ver = probe_cmd_version("tailscale", &["version"]);
    let ts_domain = if ts_ver.is_some() {
        probe_tailscale_domain()
    } else {
        None
    };
    let (running, public_url) = runtime
        .lock()
        .map(|mut rt| (rt.is_running(), rt.public_url()))
        .unwrap_or((false, None));

    let message = if let Some(url) = &public_url {
        format!("Cloudflare 临时隧道运行中：{url}")
    } else if cf_ver.is_some() {
        "检测到本机已安装 cloudflared，可一键开启临时公网回调隧道".to_string()
    } else if let Some(domain) = &ts_domain {
        format!("检测到 Tailscale（{domain}），可执行 `tailscale funnel {local_port}` 暴露回调")
    } else {
        "未检测到 cloudflared 或 tailscale，安装后可一键打通外网回调".to_string()
    };

    TunnelStatusDto {
        cloudflared_available: cf_ver.is_some(),
        cloudflared_version: cf_ver,
        tailscale_available: ts_ver.is_some(),
        tailscale_domain: ts_domain,
        running,
        public_url,
        local_port,
        message,
    }
}

fn extract_trycloudflare_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let rest = &line[start..];
    let url: String = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '|' && *c != '"' && *c != '\'')
        .collect();
    if url.contains(".trycloudflare.com") {
        Some(url.trim_end_matches('/').to_string())
    } else {
        None
    }
}

/// 启动 `cloudflared tunnel --url http://127.0.0.1:{local_port}` 并捕获公网地址
pub fn start_cloudflare_tunnel(
    runtime: &Arc<Mutex<TunnelRuntime>>,
    local_port: u16,
) -> Result<String, String> {
    if let Ok(mut rt) = runtime.lock() {
        if let Some(existing) = rt.public_url() {
            return Ok(existing);
        }
        rt.stop();
    }

    let mut cmd = Command::new("cloudflared");
    cmd.args([
        "tunnel",
        "--url",
        &format!("http://127.0.0.1:{local_port}"),
        "--no-autoupdate",
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    hide_window(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 cloudflared 失败（请确认已安装 cloudflared）: {e}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 cloudflared 输出流".to_string())?;

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            if let Some(url) = extract_trycloudflare_url(&line) {
                let _ = tx.send(url);
                break;
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut found_url: Option<String> = None;
    while Instant::now() < deadline {
        if let Ok(url) = rx.recv_timeout(Duration::from_millis(250)) {
            found_url = Some(url);
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("cloudflared 提前退出（{status}），请检查网络环境"));
        }
    }

    let Some(url) = found_url else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("等待 cloudflared 分配公网地址超时（15 秒）".to_string());
    };

    if let Ok(mut rt) = runtime.lock() {
        rt.child = Some(child);
        rt.public_url = Some(url.clone());
    }
    Ok(url)
}

pub fn stop_cloudflare_tunnel(runtime: &Arc<Mutex<TunnelRuntime>>) -> bool {
    runtime.lock().map(|mut rt| rt.stop()).unwrap_or(false)
}
