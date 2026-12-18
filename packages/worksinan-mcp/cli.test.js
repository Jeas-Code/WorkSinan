import assert from "node:assert/strict";
import { createServer } from "node:http";
import { spawn, spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = dirname(fileURLToPath(import.meta.url));
const cli = join(root, "cli.js");

test("--config prints a usable MCP client configuration", () => {
  const result = spawnSync(process.execPath, [cli, "--config"], {
    encoding: "utf8",
  });
  assert.equal(result.status, 0);
  const value = JSON.parse(result.stdout);
  assert.equal(value.mcpServers.worksinan.url, "http://127.0.0.1:18765/mcp");
});

test("--help is available without a running desktop app", () => {
  const result = spawnSync(process.execPath, [cli, "--help"], {
    encoding: "utf8",
  });
  assert.equal(result.status, 0);
  assert.match(result.stdout, /--health/);
  assert.match(result.stdout, /--config/);
});

test("--health reports the local server response", async () => {
  const server = createServer((_req, res) => {
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ status: "ok", name: "test-server" }));
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const port = server.address().port;
  const result = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [cli, "--health"], {
      env: { ...process.env, WORKSINAN_MCP_PORT: String(port) },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let stdout = "";
    let stderr = "";
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      stdout += chunk;
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk;
    });
    const timer = setTimeout(() => {
      child.kill();
      reject(new Error(`health check timed out: ${stderr}`));
    }, 6000);
    child.on("error", reject);
    child.on("close", (status) => {
      clearTimeout(timer);
      resolve({ status, stdout, stderr });
    });
  });
  await new Promise((resolve) => server.close(resolve));
  assert.equal(result.status, 0);
  assert.deepEqual(JSON.parse(result.stdout), {
    status: "ok",
    name: "test-server",
  });
});
