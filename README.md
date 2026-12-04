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

- **任务工作台**：创建任务、挂载知识文档作为上下文，一键派发给 CLI / 桌面 AI 工具；支持任务编辑与多次执行历史，实时查看执行日志、token 用量、费用估算与产物。任务列表支持关键词搜索、状态筛选与分页加载（超过 50 条时提示「还有多少未加载」，不会静默截断）。
- **本地工作目录**：可为任务指定一个本地项目目录，CLI 工具直接以该目录为工作根目录运行，AI 可按任务要求检索资料并修改其中的代码；产物仍隔离写入 `outputs/<task_id>/`。未指定时回退到产物目录，不会误伤工作区。
- **任务分组与标签**：列表可按「创建日期」分组（今天 / 昨天 / 本周 / 具体日期）、按本地工作目录分组，也可按自定义分类标签分组展示，未打标签的任务归入「未分类」。标签在新建/编辑任务时可直接输入创建（单个任务最多 6 个、名称最长 16 字符，超出会被前后端同时拦下），颜色由名称哈希决定，无需额外配置；删除标签会同时从所有任务上移除。
- **产物审核闭环**：执行结束后在应用内预览产物（Markdown / 文本 / 图片），支持「通过」或「打回待办」并记录审核备注。桌面工具执行完毕后可用「标记桌面执行完成」主动收尾（生成 `RESULT.md` 并转入待审核），不再依赖 30 分钟的产物监听窗口。
- **主动巡检调度器**：按设定间隔自动派发待办任务，可配置开关、轮询间隔与并发数；桌面工具同样占用并发位，不会被重复派发。设置页展示上次巡检、派发数量、跳过原因与下次巡检时间。
- **知识库**：以 Markdown + YAML Frontmatter 沉淀资料，支持标签筛选与标题/正文全文搜索、文档重命名、标签编辑、保存历史版本（保留最近 20 份并可一键恢复）、系统编辑器打开。
- **会议中心**：记录会议纪要，一键把 `- [ ]` 待办项转为任务，并自动关联会议文档作为上下文。
- **额度与工具监控**：探测本机 AI 工具可用性，统计近 5 小时 / 今日 / 本月调用量与费用；结构化用量解析失败时显式标注「未取到」，达到阈值触发系统通知。
- **本地 MCP Server**：在 `127.0.0.1:18765` 提供 Streamable HTTP MCP，支持任务领取、进度上报、完成回传与失败上报；附带 stdio 桥接器，兼容仅支持 stdio 的客户端。跨域请求仅接受本机回环来源，其他 Origin 直接拒绝。
- **桌面体验**：单实例运行（重复启动只聚焦已有窗口）、系统托盘、原生通知、剪贴板复制、删除进回收站、浅色/深色主题。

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

Windows 上也可以直接双击仓库根目录的 `start.bat`：它会比对 `app/dist/index.html` 与 `release/worksinan.exe` 的时间戳，需要时执行 `npx tauri build --no-bundle`，再校验 exe 里确实嵌入了 `assets/index-*.js` 后启动。**不要用 `cargo build --release` 代替打包**——那样只编译 Rust，exe 里没有前端资源，窗口会显示 `ERR_CONNECTION_REFUSED`。

Windows 安装器默认使用简体中文（WiX `zh-CN`、NSIS `SimpChinese`），配置见 `app/src-tauri/tauri.conf.json` 的 `bundle.windows`。正式分发前建议配置 Windows 代码签名证书（`tauri.conf.json` 的 `bundle.windows.certificateThumbprint` + `digestAlgorithm`，或 CI 中注入对应证书环境变量），否则 SmartScreen 会提示未知发布者；仓库中不保存任何证书。

> 当前版本**未接入自动更新**：`Cargo.toml` 中没有 `tauri-plugin-updater`，`tauri.conf.json` 也未开启 `bundle.createUpdaterArtifacts`，因此 `TAURI_SIGNING_PRIVATE_KEY` 这类**更新签名**密钥对本项目无效，升级方式为重新下载安装包覆盖安装。如需自动更新，需先加入 updater 插件、配置 `plugins.updater.pubkey` 与更新端点，再启用上面两个开关。

## 工作区结构

应用首次启动时会自动创建所需目录和配置文件。新安装的默认工作区为：

- Windows：`%USERPROFILE%\WorkSinan`（即 `C:\Users\<用户名>\WorkSinan`）
- macOS / Linux：`~/WorkSinan`

若检测到旧版 `WorkAssistant` 工作区或历史 `C:\Programs\WorkSinan` 目录，客户端会自动沿用旧路径，已有任务、知识与产物无需迁移；也可以随时在「系统设置」页切换工作区。

```text
WorkSinan/
├── app/                       # Tauri 客户端（React 前端 + Rust 后端）
├── config/
│   ├── tools.example.yaml     # 工具与调度配置示例
│   ├── mcp_stdio_bridge.js    # MCP stdio ↔ HTTP 桥接器
│   └── test_agent.js          # 内置链路测试 Agent
├── data/                      # 本地数据（知识库 / 会议 / 任务数据库）
├── outputs/                   # 任务产物，按 outputs/<task_id>/ 隔离
├── trash/                     # 回收站：删除的文档与任务产物
└── logs/                      # 运行日志（含调度器巡检流水）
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
  - 参数占位符：`{prompt}`、`{output_dir}`、`{workspace_root}`、`{context_file}`、`{task_id}`、`{title}`、`{work_dir}`；未知占位符会在保存时报错。
  - 额度类型：`window_limit`（5 小时请求数）、`daily_limit`（每日请求数）、`token_billing`（月度预算美元）。
  - `usage_format`：`json` / `text` / 留空自动识别，用于声明 token 与费用的输出格式；无法解析时流水标记为「未取到」。
  - `usage_aggregate`：`last`（默认，取最后一条累计值）/ `sum`（逐条累加，适合 Codex 等每轮输出增量的工具）。
  - 保存前会做字段级校验：`mode`、`quota.type`、阈值、可执行文件、占位符、MCP 端口与调度参数等错误会一次性汇总并标明字段路径。
- 桌面工具与 MCP 客户端无法采集本地用量，流水标记为「不适用」，不会计入「未取到用量」告警；可在监控页对额度流水做人工校准。

## 数据库升级

数据库通过 `PRAGMA user_version` 管理 schema 版本，应用启动时自动执行增量迁移：

- 迁移前自动把数据库复制为 `data/work_assistant.db.bak-<时间戳>`，只保留最近 3 份。
- 每个版本的迁移与版本号写入在同一事务中执行，失败会整体回滚到迁移前状态。
- 迁移失败会写入 `logs/app.log` 并弹出原生错误对话框，提示可用备份文件恢复。

当前 schema 版本为 **5**：v1 基线、v2 审核/搜索/用量字段与 `queued` 状态清理、v3 文档历史版本表、v4 任务标签（`tasks.tags` JSON 数组 + `tags` 标签注册表）、v5 任务本地工作目录（`tasks.work_dir` 与索引）。

## MCP 集成

应用启动后会开启本地 MCP Server：

- Streamable HTTP：`http://127.0.0.1:18765/mcp`
- 健康检查：`http://127.0.0.1:18765/health`

提供的工具：

| 工具 | 说明 |
| --- | --- |
| `list_pending_tasks` | 列出待领取任务 |
| `read_workspace_doc` | 按相对路径读取工作区文档 |
| `claim_task` | 原子领取任务，返回 `claimToken` 并创建产物目录与上下文文件 |
| `report_progress` | 携带 `claim_token` 上报 5–95% 执行进度与过程说明 |
| `complete_task` | 携带 `claim_token` 回传摘要并标记完成；摘要与产物至少有一项非空 |
| `fail_task` | 携带 `claim_token` 上报失败原因并结束执行记录 |

`claim_task` 使用带状态条件的原子更新，同一任务只会被一个客户端领取；`claimToken` 对应该次执行记录，任务重新领取后旧 token 自动失效。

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

## 质量与回归

- CI（`.github/workflows/ci.yml`）在 Windows 上执行：ESLint、Vitest、前端构建、`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test`。
- Rust 测试覆盖：数据库迁移（全新库 / 旧版 v0 含 `queued` / 迁移失败回滚 / v3 版本表 / v4 标签字段回填 / v5 工作目录字段）、任务编辑保全字段、任务分页与关键词搜索（含 `%` `_` 转义）、任务标签的规范化/去重/上限校验与增删计数、任务本地工作目录的写入与派发校验、MCP `claim → progress → complete / fail` 闭环与 claimToken 失效、配置字段级校验、文档路径越权防护、重命名不覆盖、标签改写、历史版本保留上限。
- 前端 Vitest 覆盖 `utils` 的标签解析、frontmatter 剥离、错误文本与金额格式化，以及任务状态过滤与分页去重。
- CSP 回归清单（发布前手动验证一次）：
  1. 浅色 / 深色主题切换正常，状态徽章、审核备注与提示条颜色可读。
  2. 知识库 / 会议正文搜索能命中正文并显示上下文片段。
  3. Markdown 渲染（表格、代码块、任务列表、链接）正常。
  4. 任务派发、日志流、产物预览（文本 / 图片）、审核与执行历史可用。
  5. MCP 健康检查 `GET /health` 正常，`claim_task` → `complete_task` 闭环成功；带外部 `Origin` 的跨域请求被 403 拒绝。
  6. 重复双击启动图标时不再新开进程，而是聚焦已有窗口。

## 数据与隐私

所有任务、文档、日志与产物都保存在本地工作区，应用不会主动上传任何数据。MCP Server 仅监听环回地址，并强制将通配 / 局域网地址回退为 `127.0.0.1`；带 `Origin` 头的跨域请求只接受 `127.0.0.1` / `localhost` / `[::1]`，其他来源一律 403，避免本机任意网页通过浏览器调用任务接口。

## 许可证

[MIT](LICENSE) © 2026 Jeas-Code
