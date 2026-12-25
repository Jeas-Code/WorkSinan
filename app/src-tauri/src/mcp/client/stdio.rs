use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

use super::{expand_env_placeholders, parse_tools_list_result, RemoteToolMeta};

const MAX_STDERR_BYTES: usize = 4096;
const MAX_TOOL_LIST_PAGES: usize = 20;

struct StdioIo {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

pub struct StdioMcpClient {
    io: Mutex<StdioIo>,
    stderr_tail: Arc<StdMutex<String>>,
    timeout: Duration,
    next_id: AtomicU64,
}

impl StdioMcpClient {
    pub async fn spawn(
        command: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: Option<&str>,
        timeout_secs: u64,
    ) -> Result<Self, String> {
        let cmd_str = command.trim();
        if cmd_str.is_empty() {
            return Err("stdio MCP Server 缺少 command 配置".to_string());
        }

        #[cfg(target_os = "windows")]
        let mut cmd = {
            let lower = cmd_str.to_ascii_lowercase();
            // Windows 上 npx / npm / pnpm / yarn 常为 .cmd 批处理，需通过 cmd /C 兼容解析
            if matches!(lower.as_str(), "npx" | "npm" | "pnpm" | "yarn")
                || lower.ends_with(".cmd")
                || lower.ends_with(".bat")
            {
                let mut c = Command::new("cmd");
                c.arg("/C").arg(cmd_str).args(args);
                c
            } else {
                let mut c = Command::new(cmd_str);
                c.args(args);
                c
            }
        };

        #[cfg(not(target_os = "windows"))]
        let mut cmd = {
            let mut c = Command::new(cmd_str);
            c.args(args);
            c
        };

        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
            cmd.current_dir(dir);
        }

        for (k, v) in env {
            cmd.env(k, expand_env_placeholders(v));
        }

        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 stdio MCP 进程 ({cmd_str}) 失败: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "无法获取 stdio MCP 进程 stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法获取 stdio MCP 进程 stdout".to_string())?;

        let stderr_tail = Arc::new(StdMutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let tail_ref = stderr_tail.clone();
            tokio::spawn(async move {
                let mut chunk = [0u8; 1024];
                while let Ok(n) = stderr.read(&mut chunk).await {
                    if n == 0 {
                        break;
                    }
                    let piece = String::from_utf8_lossy(&chunk[..n]);
                    if let Ok(mut buf) = tail_ref.lock() {
                        buf.push_str(&piece);
                        if buf.len() > MAX_STDERR_BYTES {
                            let mut cut = buf.len() - MAX_STDERR_BYTES;
                            while cut < buf.len() && !buf.is_char_boundary(cut) {
                                cut += 1;
                            }
                            buf.drain(..cut);
                        }
                    }
                }
            });
        }

        Ok(Self {
            io: Mutex::new(StdioIo {
                child,
                stdin,
                stdout: BufReader::new(stdout),
            }),
            stderr_tail,
            timeout: Duration::from_secs(timeout_secs.clamp(5, 600)),
            next_id: AtomicU64::new(1),
        })
    }

    fn stderr_snippet(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    async fn send_json_line(stdin: &mut ChildStdin, payload: &Value) -> Result<(), String> {
        let mut line =
            serde_json::to_string(payload).map_err(|e| format!("序列化 JSON-RPC 失败: {e}"))?;
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("写入 stdio MCP 失败: {e}"))?;
        stdin
            .flush()
            .await
            .map_err(|e| format!("刷新 stdio MCP 缓冲失败: {e}"))?;
        Ok(())
    }

    async fn rpc_call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });

        let mut guard = self.io.lock().await;
        Self::send_json_line(&mut guard.stdin, &req).await?;

        let read_fut = async {
            let mut line = String::new();
            loop {
                line.clear();
                let n = guard
                    .stdout
                    .read_line(&mut line)
                    .await
                    .map_err(|e| format!("读取 stdio MCP 输出失败: {e}"))?;
                if n == 0 {
                    let err_detail = self.stderr_snippet();
                    if err_detail.is_empty() {
                        return Err("stdio MCP 子进程已提前退出".to_string());
                    }
                    return Err(format!("stdio MCP 子进程已提前退出：{err_detail}"));
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                // 跳过子进程可能混入的非 JSON 日志行或通知消息
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if val.get("id").and_then(Value::as_u64) == Some(id) {
                    return Ok(val);
                }
            }
        };

        let resp = tokio::time::timeout(self.timeout, read_fut)
            .await
            .map_err(|_| {
                let err_detail = self.stderr_snippet();
                if err_detail.is_empty() {
                    format!(
                        "stdio MCP 调用 {method} 超时（{} 秒）",
                        self.timeout.as_secs()
                    )
                } else {
                    format!(
                        "stdio MCP 调用 {method} 超时（{} 秒）：{err_detail}",
                        self.timeout.as_secs()
                    )
                }
            })??;

        if let Some(err) = resp.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("stdio MCP 返回未知错误");
            return Err(format!("外部 MCP 错误 ({method}): {msg}"));
        }

        resp.get("result")
            .cloned()
            .ok_or_else(|| format!("stdio MCP 响应缺少 result 字段: {resp}"))
    }

    pub async fn initialize_and_list_tools(&self) -> Result<Vec<RemoteToolMeta>, String> {
        let _ = self
            .rpc_call(
                "initialize",
                json!({
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": {
                        "name": "worksinan",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            )
            .await?;

        {
            let mut guard = self.io.lock().await;
            let _ = Self::send_json_line(
                &mut guard.stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/initialized",
                    "params": {}
                }),
            )
            .await;
        }

        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_TOOL_LIST_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.rpc_call("tools/list", params).await?;
            all_tools.extend(parse_tools_list_result(&res));
            let next = res
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if next.is_none() || next == cursor {
                break;
            }
            cursor = next;
        }
        Ok(all_tools)
    }

    pub async fn call_tool(&self, name: &str, arguments: &Value) -> Result<Value, String> {
        self.rpc_call(
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments
            }),
        )
        .await
    }

    pub async fn shutdown(&self) {
        let mut guard = self.io.lock().await;
        #[cfg(target_os = "windows")]
        if let Some(pid) = guard.child.id() {
            // Windows 上 cmd /C 拉起的 npx/node 子进程树需用 taskkill /T 整树清理，避免残留孤儿进程
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = Command::new("taskkill")
                .args(["/F", "/T", "/PID", &pid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .await;
        }
        let _ = guard.child.kill().await;
    }
}
