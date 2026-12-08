#!/usr/bin/env node
import http from "node:http";
import readline from "node:readline";

const args = process.argv.slice(2);
const port = Number(process.env.WORKSINAN_MCP_PORT || 18765);
const host = "127.0.0.1";
const mcpUrl = `http://${host}:${port}/mcp`;

function printConfig() {
  console.log(
    JSON.stringify({ mcpServers: { worksinan: { url: mcpUrl } } }, null, 2),
  );
}

function checkHealth() {
  const req = http.get({ host, port, path: "/health", timeout: 4000 }, (res) => {
    let body = "";
    res.setEncoding("utf8");
    res.on("data", (chunk) => {
      body += chunk;
    });
    res.on("end", () => {
      if ((res.statusCode || 500) >= 400) {
        console.error(`HTTP ${res.statusCode}: ${body}`);
        process.exit(1);
      }
      console.log(body);
      process.exit(0);
    });
  });
  req.on("error", (err) => {
    console.error(`WorkSinan MCP unreachable (${mcpUrl}): ${err.message}`);
    process.exit(1);
  });
}

function forwardRpc(payload) {
  const data = Buffer.from(payload, "utf8");
  const req = http.request(
    {
      host,
      port,
      path: "/mcp",
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Content-Length": data.length,
      },
    },
    (res) => {
      let body = "";
      res.setEncoding("utf8");
      res.on("data", (chunk) => {
        body += chunk;
      });
      res.on("end", () => {
        if (body.trim()) {
          process.stdout.write(`${body.trim()}\n`);
        }
      });
    },
  );
  req.on("error", (err) => {
    let id = null;
    try {
      id = JSON.parse(payload)?.id ?? null;
    } catch {
      id = null;
    }
    process.stdout.write(
      `${JSON.stringify({
        jsonrpc: "2.0",
        id,
        error: { code: -32000, message: err.message },
      })}\n`,
    );
  });
  req.write(data);
  req.end();
}

if (args.includes("--help") || args.includes("-h")) {
  console.log(
    "worksinan-mcp - WorkSinan local MCP CLI\n\nUsage:\n  worksinan-mcp           Start stdio-to-HTTP bridge for local WorkSinan\n  worksinan-mcp --health  Check local WorkSinan MCP server\n  worksinan-mcp --config  Print MCP client JSON config",
  );
  process.exit(0);
}

if (args.includes("--config")) {
  printConfig();
  process.exit(0);
}

if (args.includes("--health")) {
  checkHealth();
} else {
  const rl = readline.createInterface({
    input: process.stdin,
    crlfDelay: Infinity,
  });
  rl.on("line", (line) => {
    const trimmed = line.trim();
    if (trimmed) forwardRpc(trimmed);
  });
}
