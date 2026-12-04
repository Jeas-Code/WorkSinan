#!/usr/bin/env node
/**
 * WorkAssistant MCP stdio <-> Streamable HTTP 桥接器
 *
 * 用法：node mcp_stdio_bridge.js [http://127.0.0.1:18765/mcp]
 * 供仅支持 stdio 的 MCP 客户端（如 Claude Desktop）连接本地 WorkAssistant MCP 服务。
 */
const readline = require('node:readline');

const endpoint = process.argv[2] || 'http://127.0.0.1:18765/mcp';
let sessionId = null;
let queue = Promise.resolve();

function send(message) {
  process.stdout.write(JSON.stringify(message) + '\n');
}

async function forward(line) {
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return;
  }

  const headers = {
    'Content-Type': 'application/json',
    Accept: 'application/json, text/event-stream',
  };
  if (sessionId) {
    headers['Mcp-Session-Id'] = sessionId;
  }

  let response;
  try {
    response = await fetch(endpoint, {
      method: 'POST',
      headers,
      body: JSON.stringify(message),
    });
  } catch (error) {
    if (message.id !== undefined) {
      send({
        jsonrpc: '2.0',
        id: message.id,
        error: { code: -32000, message: 'MCP 桥接连接失败: ' + error.message },
      });
    }
    return;
  }

  const sid = response.headers.get('mcp-session-id');
  if (sid) {
    sessionId = sid;
  }
  if (response.status === 202) {
    return;
  }

  const text = await response.text();
  const contentType = (response.headers.get('content-type') || '').toLowerCase();

  if (!response.ok && !text.trim()) {
    if (message.id !== undefined) {
      send({
        jsonrpc: '2.0',
        id: message.id,
        error: { code: -32000, message: 'MCP HTTP ' + response.status },
      });
    }
    return;
  }

  if (contentType.includes('text/event-stream')) {
    for (const block of text.split(/\r?\n\r?\n/)) {
      const data = block
        .split(/\r?\n/)
        .filter((item) => item.startsWith('data:'))
        .map((item) => item.slice(5).trim())
        .join('\n');
      if (data) {
        try {
          send(JSON.parse(data));
        } catch {
          // 忽略无法解析的 SSE 片段
        }
      }
    }
    return;
  }

  if (text.trim()) {
    try {
      send(JSON.parse(text));
    } catch {
      if (message.id !== undefined) {
        send({
          jsonrpc: '2.0',
          id: message.id,
          error: { code: -32700, message: 'MCP 服务返回了非法 JSON' },
        });
      }
    }
  }
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  const trimmed = line.trim();
  if (!trimmed) {
    return;
  }
  queue = queue.then(() => forward(trimmed)).catch((error) => {
    process.stderr.write('[workassistant-mcp-bridge] ' + (error && error.stack ? error.stack : error) + '\n');
  });
});
rl.on('close', () => {
  queue.finally(() => process.exit(0));
});
