<p align="center">
  <img src="app/app-icon.svg" alt="WorkSinan" width="112" height="112" />
</p>

# WorkSinan · 司南

> 本地优先的 AI 工作指南针：把知识沉淀、会议待办、AI 工具调度与产物管理收拢到同一个桌面工作区。

![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)
![Tauri](https://img.shields.io/badge/Tauri-2.x-24C8DB)
![React](https://img.shields.io/badge/React-18-61DAFB)
![Rust](https://img.shields.io/badge/Rust-stable-000000)

WorkSinan（中文名「司南」）是一个基于 Tauri v2 的桌面应用。所有数据保存在本地工作区，不依赖云端服务。它可以把任务派发给本机的 Codex CLI、Claude Code、Antigravity 等 AI 工具，也可以通过本地 MCP Server 让 Claude Desktop 等客户端反向领取任务并回传结果。

名字取自中国古代指南针「司南」：数据留在本地，方向交给 WorkSinan。

## 功能特性

- **任务工作台**：创建任务、挂载知识文档作为上下文，一键派发给 CLI / 桌面 AI 工具；实时查看执行日志、token 用量、费用估算与产物。
- **主动巡检调度器**：按设定间隔自动派发待办任务，可配置开关、轮询间隔与并发数。
- **知识库**：以 Markdown + YAML Frontmatter 沉淀资料，支持标签筛选、搜索与系统编辑器打开。
- **会议中心**：记录会议纪要，一键把 `- [ ]` 待办项转为任务，并自动关联会议文档作为上下文。
- **额度与工具监控**：探测本机 AI 工具可用性，统计近 5 小时 / 今日 / 本月调用量与费用，支持阈值告警。
- **本地 MCP Server**：在 `127.0.0.1:18765` 提供 Streamable HTTP MCP，支持任务领取与完成回传；附带 stdio 桥接器，兼容仅支持 stdio 的客户端。
- **桌面体验**：系统托盘、原生通知、剪贴板复制、产物目录快速打开。

## 技术栈

| 层 | 技术 |
| --- | --- |
| 桌面框架 | Tauri v2 |
| 前端 | React 18 · TypeScript · Vite · Tailwind CSS · lucide-react |
| 后端 | Rust · Tokio · Axum（MCP） · rusqlite（SQLite） · notify（文件监听） |
| 数据格式 | SQLite + Markdown（YAML Frontmatter） |

## 快速开始

### 环境要求

- Node.js 18+（推荐 20+）
- Rust stable（通过 [rustup](https://rustup.rs/) 安装）
- Tauri v2 系统依赖：Windows 需要 WebView2 与 MSVC Build Tools；macOS 需要 Xcode Command Line Tools
- 至少一个可用的 AI CLI（可选；也可使用内置 Node 测试 Agent 验证完整链路）

### 开发模式

```bash
git clone https://github.com/Jeas-Code/WorkSinan.git
cd WorkSinan/app
npm install
npm run tauri dev
```

### 打包构建

```bash
cd app
npm run tauri build
```

构建产物位于 `app/src-tauri/target/release/bundle/`。Windows 生成 `.msi` / `.exe`，macOS 生成 `.app` / `.dmg`。

## 工作区结构

应用首次启动时会自动创建所需目录和配置文件。新安装的默认工作区为：

- Windows：`C:\Programs\WorkSinan`
- macOS / Linux：`~/WorkSinan`

若检测到旧版 `WorkAssistant` 工作区，客户端会自动沿用旧路径，已有任务、知识与产物无需迁移；也可以随时在「系统设置」页切换工作区。

```text
WorkSinan/
├── app/                       # Tauri 客户端（React 前端 + Rust 后端）
├── config/
│   ├── tools.example.yaml     # 工具与调度配置示例
│   ├── mcp_stdio_bridge.js    # MCP stdio ↔ HTTP 桥接器
│   └── test_agent.js          # 内置链路测试 Agent
├── data/                      # 本地数据（知识库 / 会议 / 任务数据库）
├── outputs/                   # 任务产物，按 outputs/<task_id>/ 隔离
└── logs/                      # 运行日志
```

`data/`、`outputs/`、`logs/`、`config/tools.yaml` 属于本地运行数据，已在 `.gitignore` 中排除。

### 从 WorkAssistant 升级

首次启动 WorkSinan 时，客户端会自动读取旧版 `WorkAssistant/client.json` 客户端配置并迁移到 `WorkSinan/client.json`，原工作区与数据库保持原位，不会丢失已有数据。

## 配置说明

首次启动会自动生成 `config/tools.yaml`，可在「系统设置」页直接编辑；字段说明参考 [config/tools.example.yaml](config/tools.example.yaml)。

主要配置项：

- `workspace_root`：当前工作区绝对路径，建议通过设置页「切换工作区」修改。
- `scheduler`：`enabled`、`interval_seconds`、`max_concurrency` 控制主动巡检。
- `mcp_server`：`host` 仅允许环回地址（其他地址会回退为 `127.0.0.1`）与 `port`。
- `tools`：每个 AI 工具的名称、模式（`cli` / `desktop`）、可执行文件、参数模板、上下文文件与额度规则。
  - 参数占位符：`{prompt}`、`{output_dir}`、`{workspace_root}`。
  - 额度类型：`window_limit`（5 小时请求数）、`daily_limit`（每日请求数）、`token_billing`（月度预算美元）。

## MCP 集成

应用启动后会开启本地 MCP Server：

- Streamable HTTP：`http://127.0.0.1:18765/mcp`
- 健康检查：`http://127.0.0.1:18765/health`

提供的工具：

| 工具 | 说明 |
| --- | --- |
| `list_pending_tasks` | 列出待领取任务 |
| `read_workspace_doc` | 按相对路径读取工作区文档 |
| `claim_task` | 领取任务，创建产物目录与上下文文件 |
| `complete_task` | 回传任务摘要并标记完成 |

仅支持 stdio 的客户端（如 Claude Desktop）可通过桥接器接入：

```json
{
  "mcpServers": {
    "worksinan": {
      "command": "node",
      "args": [
        "/absolute/path/to/WorkSinan/config/mcp_stdio_bridge.js",
        "http://127.0.0.1:18765/mcp"
      ]
    }
  }
}
```

也可以使用 CLI 注册：

```bash
claude mcp add --transport http worksinan http://127.0.0.1:18765/mcp
```

## 项目结构

```text
app/src/                       # React 视图与 Tauri API 封装
app/src-tauri/src/
├── config.rs                  # tools.yaml 加载、校验与工作区管理
├── db.rs                      # SQLite 任务 / 文档 / 额度数据访问
├── mcp.rs                     # 本地 MCP Server（Axum）
├── runner.rs                  # AI 工具进程派发、日志流与产物处理
├── scheduler.rs               # 主动巡检调度器
└── workspace.rs               # Markdown 文档解析与同步
```

## 数据与隐私

所有任务、文档、日志与产物都保存在本地工作区，应用不会主动上传任何数据。MCP Server 仅监听环回地址，并强制将通配 / 局域网地址回退为 `127.0.0.1`。

## 许可证

[MIT](LICENSE) © 2026 Jeas-Code
