# @jeas-code/worksinan-mcp

WorkSinan 桌面工作台的轻量 MCP（Model Context Protocol）Stdio-to-HTTP 桥接与健康检查工具（零外部依赖，Node.js 18+）。

## 安装（GitHub Packages）

```bash
npm config set @jeas-code:registry https://npm.pkg.github.com
npm install -g @jeas-code/worksinan-mcp
```

## 用法

```bash
# 检查本机 WorkSinan MCP 服务状态
worksinan-mcp --health

# 输出可直接粘贴到 Claude Code / Cursor / Codex 的配置片段
worksinan-mcp --config

# 作为 stdio MCP 桥接供不支持 Streamable HTTP 的客户端调用
worksinan-mcp
```

开发校验可在本目录执行 `npm test`，覆盖配置输出、帮助信息和健康检查。
