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

- **任务工作台**：创建任务、挂载知识文档作为上下文（关联面板支持「从本地目录导入」，导入后自动勾选新文档），一键派发给 CLI / 桌面 AI 工具；支持任务编辑与多次执行历史（token 用量与费用估算在「额度与工具监控」页按执行记录核对）。详情抽屉分「产物 / 附件 / 执行历史 / 运行日志」四个页签，运行日志实时流式刷新并按轮次追加分隔线。任务列表支持关键词搜索（匹配标题、描述与所分配的工具）、状态筛选与分页加载（每页 50 条，未加载完时提示「剩余 N 条」并提供「加载更多」，不会静默截断）。
- **任务状态与进度**：状态固定为待办（`todo`）→ 执行中（`running`）→ 待审核（`waiting_review`）→ 已完成（`done`）或失败（`failed`），审核打回会退回待办并保留上次的审核备注。筛选栏展示各状态数量，存在失败任务时角标标红。CLI 输出百分比时优先采用，未输出时按运行时长渐进到 92%，收尾才置 100%，进度条不会长时间停在起点。应用异常退出后重启，会把遗留的执行中任务复位为失败并结束未收尾的执行记录，不会一直卡在「执行中」。
- **任务自动执行开关**：新建 / 编辑任务时可勾选「允许主动巡检自动执行」，只有勾选且分配到 CLI 工具的任务会被巡检领走；桌面工具与未勾选的任务只在手动派发时运行，避免误触发消耗额度。
- **任务附件**：新建/编辑任务时可以把文件**拖进描述框**、**直接粘贴截图**，或点「添加附件」选择本地文件；附件会复制进工作区 `data/attachments/<任务 ID>/`，重名自动加后缀，单个文件上限 50MB。详情页「附件」页签可按列表预览（图片直接显示、文本看原文、其他类型提示不可预览）。任务执行中不允许增删附件，避免派发内容与磁盘不一致。
- **附件带进 CLI / AI 客户端**：派发桌面工具时，除 prompt 外还会把附件真实路径写入系统剪贴板（Windows 下同时放「文件（CF_HDROP）」与路径文本，macOS / Linux 退化为路径文本），在 Codex / Claude Desktop / Trae 等客户端的对话框里直接 `Ctrl+V` 就能带出文件本体或路径；产物目录的上下文文件也会列出「任务附件」清单（名称、类型、大小、绝对路径），AI 可直接读取。任务卡片与详情页另有「复制附件」按钮，可随时重新复制。
- **本地工作目录**：可为任务指定一个本地项目目录，CLI 工具直接以该目录为工作根目录运行，AI 可按任务要求检索资料并修改其中的代码；产物仍隔离写入 `outputs/<task_id>/`。未指定时回退到产物目录，不会误伤工作区。选过或手输过的目录会进入「历史」下拉（保留最近 8 个，可单独移除，仅存本机），下次新建任务一键复用；macOS 上桌面工具按 `.app` 包唤起，CLI 工具会补查 Homebrew、`~/.local/bin` 等常见路径，从 Finder 启动也能找到命令。
- **任务分组与标签**：列表可按「创建日期」按天分组（今天 / 昨天 / 近一周显示星期几 / 具体日期，同一天的任务归入同一组）、按本地工作目录分组（未指定目录的任务归入「未指定目录」），也可按自定义分类标签分组展示，未打标签的任务归入「未分类」，挂多个标签的任务归入它的第一个标签。标签在新建/编辑任务时可直接输入创建（单个任务最多 6 个、名称最长 16 字符，超出会被前后端同时拦下），颜色由名称哈希决定，无需额外配置；删除标签会同时从所有任务上移除。
- **产物管理**：产物按 `outputs/<task_id>/` 隔离，清单最多递归 3 层、500 个文件，超限时明确提示「还有更多」而不是假装列全；`RESULT.md` 固定置顶，`run.log`、`AGENTS.md` 等内部文件不混入产物列表。应用内可预览 Markdown / 文本 / 图片（图片 5MB、文本 2MB 上限，超出时提示到目录查看），也可直接打开产物目录。
- **产物审核闭环**：执行结束后在应用内预览产物（Markdown / 文本 / 图片），支持「通过」或「打回待办」并记录审核备注。桌面工具派发后进度先落在 10%（等待接手），本次执行的 `claimToken` 会写入上下文文件，桌面 AI 可据此通过 MCP `report_progress` 回传真实阶段；未回传时产物落盘会把进度自动推进到 80% / 90%。执行完毕后用「标记桌面执行完成」主动收尾（生成 `RESULT.md` 并转入待审核），不必等 30 分钟的监听窗口超时。
- **主动巡检调度器**：按设定间隔自动派发待办任务，可配置开关、轮询间隔与并发数；桌面工具同样占用并发位，不会被重复派发。设置页展示上次巡检、派发数量、跳过原因与下次巡检时间。
- **知识库**：以 Markdown + YAML Frontmatter 沉淀资料，支持标签筛选与标题/正文全文搜索、文档重命名、标签编辑、保存历史版本（保留最近 20 份，可先预览再一键恢复）、系统编辑器打开；编辑器提供「编辑 / 分屏 / 预览」三种视图，有未保存修改时切换文档、重命名或恢复版本都会先确认。工具栏的「导入文件 / 导入目录」可把本地资料批量导入（md / txt / csv / Word / Excel 自动转成 Markdown）。
- **会议中心**：记录会议纪要，一键把 `- [ ]` 待办项转为任务，并自动关联会议文档作为上下文；同样支持「导入文件 / 导入目录」批量导入已有纪要。`data/meetings/` 目录还会被实时监听，直接往里面放 Markdown 文件也会自动入库并弹出通知。
- **额度与工具监控**：内置 Codex CLI、Claude Code、Antigravity CLI、Codex Desktop、Antigravity IDE、Claude Desktop、Gemini Desktop、WorkBuddy、TRAE CN 九个工具预设；按系统 PATH 探测可执行文件路径与版本并显示在线状态。统计近 5 小时 / 今日 / 本月的调用量与月度 Token、费用，按阈值分为「正常 / 接近上限（默认 80%）/ 已超限」，超限后派发会被拒绝；结构化用量解析失败时显式标注「未取到」，达到阈值触发系统通知。支持人工校准 Token 与费用、重置单个或全部工具统计，并按条查看最近 120 条消耗流水。
- **本地 MCP Server**：在 `127.0.0.1:18765` 提供 Streamable HTTP MCP，支持任务领取、进度上报、完成回传与失败上报；附带 stdio 桥接器，兼容仅支持 stdio 的客户端。设置页可一键重启服务、复制 JSON / CLI 接入命令，并自动探测 Claude Desktop（含 Claude-3p）与 Antigravity 的配置文件后把 `worksinan` 条目合并进 `mcpServers`（写入前备份为 `*.json.bak`）。跨域请求仅接受本机回环来源，其他 Origin 直接拒绝。
- **回收站**：删除的知识库 / 会议文档与任务产物会先移入 `trash/` 并记下原始路径；设置页可逐项恢复（原位置已有同名文件时不覆盖）或一键清空，误删可挽回。
- **桌面体验**：单实例运行（重复启动只聚焦已有窗口）、系统托盘、原生通知、剪贴板复制、浅色 / 深色 / 跟随系统主题、记忆窗口大小与位置；关闭窗口只是隐藏到托盘，调度器与 MCP 服务继续运行，需从托盘菜单「退出 WorkSinan」才真正退出；可在设置页开启开机自启（macOS 走 LaunchAgent，Windows 写注册表）。

## 界面导览

左侧导航固定五个入口，覆盖从沉淀到交付的完整链路：

| 页面 | 主要用途 |
| --- | --- |
| 任务工作台 | 新建待办、关联知识 / 会议文档与附件、指定本地工作目录、派发执行、查看进度与日志、审核产物 |
| 知识库 | 维护 Markdown 资料：全文搜索、标签筛选、历史版本、批量导入 |
| 会议中心 | 记录会议纪要、把 `- [ ]` 待办转成任务、批量导入已有纪要 |
| 额度与工具监控 | 查看工具在线状态、额度等级、Token / 费用与消耗流水 |
| 系统设置 | 切换工作区、回收站、主题、开机自启、巡检参数、`tools.yaml` 与 MCP 接入 |

任务围绕五个状态流转：

| 状态 | 含义 | 进入方式 |
| --- | --- | --- |
| `todo` 待办 | 等待派发 | 新建任务、审核打回、执行失败后重跑 |
| `running` 执行中 | CLI 进程或外部 AI 正在处理 | 手动派发或巡检自动派发 |
| `waiting_review` 待审核 | 已产出结果，等待人工确认 | CLI 正常结束、桌面「标记完成」、MCP `complete_task` |
| `done` 已完成 | 审核通过 | 详情页「通过」 |
| `failed` 失败 | 执行异常或手动中止 | 进程非零退出、`fail_task`、中止任务 |

典型流程：先在知识库 / 会议中心沉淀资料并把待办转成任务，再在任务工作台补全描述、附件与本地工作目录，派发给合适的 AI 工具；执行过程中看实时日志与进度，结束后在产物页签审核，通过或打回。开启主动巡检后，勾选了「自动执行」的 CLI 任务会在额度与并发允许时自动开跑。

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
- 至少一个可用的 AI 工具：CLI（Codex CLI / Claude Code / Antigravity CLI）用于后台自动执行，或桌面客户端（Codex Desktop / Antigravity IDE / Claude Desktop / Gemini Desktop / WorkBuddy / TRAE CN）用于一键唤起；首次启动会生成这九个工具的预设，按需调整可执行文件路径即可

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

### 一键打包并启动

仓库根目录为两个平台各提供了一个一键脚本，都会先检查依赖与前端是否已嵌入，再启动：macOS 脚本每次重新打包并覆盖安装到 `/Applications`，Windows 脚本默认直接启动，需要重建时加 `/rebuild`。**不要用 `cargo build --release` 代替打包**——那样只编译 Rust，程序里没有前端资源，窗口会显示 `ERR_CONNECTION_REFUSED` 或白屏。

| 平台 | 入口 | 行为 |
| --- | --- | --- |
| Windows | 双击 `start.bat`，或执行 `start.bat /rebuild` | 默认只做启动：先确认 `release/worksinan.exe` 里确实嵌入了 `assets/index-*.js`，再拉起程序，不比对时间戳也不自动重建；`/rebuild` 会先结束正在运行的实例，提示 `app/dist/index.html` 与 exe 的时间戳新旧（仅作提示），再执行 `npx tauri build --no-bundle` 并校验嵌入结果后启动 |
| macOS | 双击 `start.command`，或在终端执行 `./start.command` | `npx tauri build --bundles app` 生成 `WorkSinan.app`，校验后覆盖安装到 `/Applications`（先复制到临时目录再替换，失败时保留已安装版本并退回从构建目录启动），最后 `open` 启动 |

macOS 脚本每次都会重新打包并覆盖安装，所以 `/Applications` 里的版本始终与本次构建一致；只有构建失败时才保留旧版本，方便继续使用。Windows 的 `/rebuild` 使用 `--no-bundle`，只更新 release 目录下的 exe，不生成安装包。macOS 首次双击若提示无法打开，右键选择「打开」或先执行 `chmod +x start.command`。macOS 需要 DMG 安装包时执行 `npm run tauri build`，产物在 `bundle/dmg/`。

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
│   ├── tools.example.yaml       # 工具与调度配置示例（Windows）
│   ├── tools.macos.example.yaml # macOS 工具配置示例（含 .app 可执行路径写法）
│   └── mcp_stdio_bridge.js      # MCP stdio ↔ HTTP 桥接器
├── data/                      # 本地数据：knowledge/ 与 meetings/ 的 Markdown 原文、work_assistant.db、attachments/<task_id>/
├── outputs/                   # 任务产物，按 outputs/<task_id>/ 隔离（run.log 按轮次追加）
├── trash/                     # 回收站：删除的文档与任务产物，保留原始路径供恢复
└── logs/                      # 运行日志（app.log 含巡检流水，超过 5MB 轮转为 app.log.1）
```

`data/`、`outputs/`、`logs/`、`config/tools.yaml` 属于本地运行数据，已在 `.gitignore` 中排除。

知识库与会议文档以 Markdown 原文存放在 `data/knowledge/`、`data/meetings/`，SQLite 只做索引与元数据：外部编辑知识库文件后重启应用或点「重新扫描」即可同步，会议目录另有实时监听会自动入库。任务执行日志写在产物目录的 `run.log`（不进入产物清单），应用级日志与调度流水写在 `logs/app.log`。

### 从 WorkAssistant 升级

首次启动 WorkSinan 时，客户端会自动读取旧版 `WorkAssistant/client.json` 客户端配置并迁移到 `WorkSinan/client.json`，原工作区与数据库保持原位，不会丢失已有数据。

## 配置说明

首次启动会自动生成 `config/tools.yaml`，可在「系统设置」页直接编辑；字段说明参考 [config/tools.example.yaml](config/tools.example.yaml)，macOS 可参考 [config/tools.macos.example.yaml](config/tools.macos.example.yaml)。

主要配置项：

- `workspace_root`：当前工作区绝对路径，建议通过设置页「切换工作区」修改。
- `scheduler`：`enabled`、`interval_seconds`、`max_concurrency` 控制主动巡检。
- `mcp_server`：`host` 仅允许环回地址（其他地址会回退为 `127.0.0.1`）与 `port`。
- `tools`：每个 AI 工具的名称、模式（`cli` / `desktop`）、可执行文件、参数模板、上下文文件与额度规则。
  - 参数占位符：`{prompt}`、`{output_dir}`、`{workspace_root}`、`{context_file}`、`{task_id}`、`{title}`、`{work_dir}`；未知占位符会在保存时报错。
  - 额度类型：`window_limit`（5 小时请求数）、`daily_limit`（每日请求数）、`token_billing`（月度预算美元）。
  - `usage_format`：`json`（只解析结构化 JSON 事件）/ `text`（只匹配文本中的 token、cost 关键字）/ `auto` 或留空（默认，先 JSON 后文本），用于声明 token 与费用的输出格式；无法解析时流水标记为「未取到」。
  - `usage_aggregate`：`last`（默认，取最后一条累计值）/ `sum`（逐条累加，适合 Codex 等每轮输出增量的工具）。
  - 保存前会做字段级校验：`mode`、`quota.type`、阈值、可执行文件、占位符、MCP 端口与调度参数等错误会一次性汇总并标明字段路径。
- 桌面工具与 MCP 客户端无法采集本地用量，流水标记为「不适用」，不会计入「未取到用量」告警；可在监控页对额度流水做人工校准。

### 内置工具预设

首次启动生成的 `tools.yaml` 已带好以下预设，可在设置页按需改路径、调参数或删除：

| key | 名称 | 模式 | 默认行为 |
| --- | --- | --- | --- |
| `codex_cli` | Codex CLI | `cli` | `codex exec --json`，按增量累加 Token，5 小时 50 次上限 |
| `claude_cli` | Claude Code | `cli` | `claude -p --output-format stream-json`，月度预算 100 美元 |
| `antigravity_cli` | Antigravity CLI | `cli` | `agy run --prompt`，每日 200 次上限 |
| `codex_desktop` | Codex Desktop | `desktop` | `codex app <工作目录>` 唤起桌面端（未安装时打开安装包），Prompt 与附件进剪贴板 |
| `antigravity_desktop` | Antigravity IDE | `desktop` | 唤起 IDE（可带本地工作目录），Prompt 与附件进剪贴板 |
| `claude_desktop` | Claude Desktop | `desktop` | 无 CLI 参数，Prompt 与附件进剪贴板，可配合 MCP 回传进度 |
| `gemini_desktop` | Gemini Desktop | `desktop` | 无 CLI 参数，Prompt 与附件进剪贴板 |
| `workbuddy_desktop` | WorkBuddy | `desktop` | 无 CLI 参数，Prompt 与附件进剪贴板 |
| `trae_cn_desktop` | TRAE CN | `desktop` | 以本地工作目录唤起 |

> 默认 Codex 预设带 `-s danger-full-access`（关闭沙箱，可读写任意路径并联网），只在信任任务来源时使用；需要收紧时把参数改成 `-s workspace-write`。桌面模式在 macOS 上既支持 `.app` 内的绝对路径，也可以只写应用名，由客户端用 `open -a` 解析。

### 用量与额度

- 额度规则写在 `tools[].quota`：`window_limit` 看 5 小时请求数、`daily_limit` 看当日请求数、`token_billing` 看月度费用（美元）。
- `warn_threshold` 默认 0.8，达到后监控页标为「接近上限」并弹一次通知；超过上限标为「已超限」，手动派发与巡检都会拒绝，需更换工具或在监控页重置 / 校准。
- 每条流水的 `usage_source` 区分 `json` / `text`（从工具输出解析）、`manual`（人工校准）、`unavailable`（CLI 未输出可解析用量）与 `not_applicable`（桌面 / MCP 客户端）；只有 `unavailable` 计入「未取到用量」告警。

## 附件与批量导入

### 任务附件

- **入口**：新建或编辑任务时，可把文件**拖进描述框**、在描述框里**粘贴截图**（自动成为附件），或点「添加附件」选择本地文件；附件随任务一起保存，编辑任务不会丢失。
- **存储**：附件本体复制到 `data/attachments/<task_id>/`，数据库只在 `tasks.attachments` 里存清单（id、名称、相对路径、大小、类型）。同名文件自动追加 `-2`、`-3` 后缀。
- **限制**：单个文件 ≤ 50MB；预览另有上限（图片 12MB、文本 2MB），超出时提示直接到工作区附件目录查看；任务处于执行中（`running`）时不允许增删附件。
- **预览与删除**：详情页「附件」页签列出全部附件，图片直接显示、文本显示原文、其他类型提示不可预览；删除附件会同时移除磁盘文件（文件被占用时只更新清单，不阻断操作）。
- **带进 AI 客户端**：派发时附件绝对路径会写入上下文文件的「任务附件」段，并自动写入系统剪贴板（Windows 下同时放 `CF_HDROP` 文件与 `CF_UNICODETEXT` 路径文本），在 CLI / 桌面 AI 客户端的对话框里 `Ctrl+V` 即可带出文件本体；非 Windows 平台暂不支持复制文件，会退化为复制路径文本。

### 批量导入

知识库与会议中心共用同一套导入逻辑：工具栏「导入文件」「导入目录」；待办里的关联知识库面板也有「从本地目录导入」，导入后自动勾选新文档。

| 来源格式 | 处理方式 |
| --- | --- |
| `.md` / `.markdown` | 解析已有 frontmatter，保留标题、标签与摘要，正文重写为统一格式 |
| `.txt` | 正文按原文收录（压缩连续空行），标题取文件名 |
| `.csv` | 转为 Markdown 表格（引号、逗号按 CSV 规则转义） |
| `.docx` | 解析 `word/document.xml`，保留段落与表格（同一行的单元格用竖线拼接） |
| `.xlsx` | 读取共享字符串与各工作表，每张表输出一张 Markdown 表格，多张表加二级标题区分 |
| `.doc` / `.xls` | 不做解析，导入结果中提示「另存为 .docx / .xlsx 后重试」 |

- 每个文件写入带 `title`、`tags`、`summary`、`source`、`importedAt` 的 frontmatter；文件名取文档标题，**重名自动加后缀，不覆盖已有文档**。
- 目录会递归扫描，跳过 `.git`、`.svn`、`node_modules`、`target`、`dist`、`__pycache__`、`.idea`、`.vscode`、`trash` 以及所有点开头的目录。
- 保护性上限：单文件 20MB、单次最多 300 个文件、递归 8 层、正文最多约 40 万字符（超出截断并注明）。
- 导入结束返回「成功 N 个 / 跳过 M 个」以及前几条跳过原因；新文档通过 `documents-changed` 事件立即出现在列表中。

## 数据库升级

数据库通过 `PRAGMA user_version` 管理 schema 版本，应用启动时自动执行增量迁移：

- 迁移前自动把数据库复制为 `data/work_assistant.db.bak-<时间戳>`，只保留最近 3 份。
- 每个版本的迁移与版本号写入在同一事务中执行，失败会整体回滚到迁移前状态。
- 迁移失败会写入 `logs/app.log` 并弹出原生错误对话框，提示可用备份文件恢复。

当前 schema 版本为 **6**：v1 基线、v2 审核/搜索/用量字段与 `queued` 状态清理、v3 文档历史版本表、v4 任务标签（`tasks.tags` JSON 数组 + `tags` 标签注册表）、v5 任务本地工作目录（`tasks.work_dir` 与索引）、v6 任务附件（`tasks.attachments` JSON 数组，附件本体存 `data/attachments/<task_id>/`）。

## MCP 集成

应用启动后会开启本地 MCP Server：

- Streamable HTTP：`http://127.0.0.1:18765/mcp`
- 健康检查：`http://127.0.0.1:18765/health`

提供的工具：

| 工具 | 说明 |
| --- | --- |
| `list_pending_tasks` | 列出待领取任务（默认 20 条，可传 `limit`） |
| `read_workspace_doc` | 按相对路径读取知识库 / 会议 Markdown（只允许 `knowledge/`、`meetings/` 下的 `.md`，越权路径直接拒绝） |
| `claim_task` | 原子领取任务，返回 `claimToken` 并创建产物目录与上下文文件 |
| `report_progress` | 携带 `claim_token` 上报 5–95% 执行进度与过程说明 |
| `complete_task` | 携带 `claim_token` 回传摘要并标记完成；摘要与产物至少有一项非空 |
| `fail_task` | 携带 `claim_token` 上报失败原因并结束执行记录 |

`claim_task` 使用带状态条件的原子更新，同一任务只会被一个客户端领取；`claimToken` 对应该次执行记录，任务重新领取后旧 token 自动失效。

服务端按客户端请求的 `protocolVersion` 完成初始化握手，除 tools 外还会响应 `resources/list`、`resources/templates/list`、`prompts/list`（均为空列表）而不是返回「未知方法」，便于 Codex 等会探测完整能力的客户端接入。

设置页「本地 MCP Server」会探测本机 Claude Desktop（含 Claude-3p）与 Antigravity 的配置文件，点「写入」即把 `worksinan` 条目合并进 `mcpServers`，原文件先备份为 `*.json.bak`；其中 Claude Desktop 只接受 stdio 命令，写入的是「node + `config/mcp_stdio_bridge.js`」桥接配置，Antigravity 则直接写 `serverUrl`。也可以只复制 JSON / CLI 命令手动接入。

桌面模式（`mode: desktop`）派发同样会创建执行记录，其 `run_id` 就是 claimToken，已写入产物目录上下文文件的「进度回传（MCP）」一节并随 prompt 复制到剪贴板。桌面 AI 可据此调用 `report_progress` 上报 5–95 的真实进度；它调用 `complete_task` 时会连同桌面占位一起释放，不会占着并发位。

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

桥接器源码位于仓库 `config/mcp_stdio_bridge.js`。安装版工作区不会自动生成该文件，使用 Claude Desktop 的「一键写入」前，请先把它复制到工作区的 `config/` 目录（写入的配置会指向该路径）；也可以按上面的示例手工指定任意绝对路径。

## 项目结构

```text
start.bat / start.command      # 一键打包并启动脚本（Windows / macOS）
app/src/                       # React 视图与 Tauri API 封装
app/src-tauri/src/
├── attachments.rs             # 任务附件：落盘、文件名净化、预览读取、写系统剪贴板（CF_HDROP）
├── config.rs                  # tools.yaml 加载、校验与工作区管理
├── db.rs                      # SQLite 任务 / 文档 / 额度数据访问
├── import.rs                  # 批量导入：目录遍历、docx/xlsx 解析转 Markdown
├── lib.rs                     # Tauri 应用装配：command 注册、托盘、单实例、共享状态
├── main.rs                    # 进程入口
├── mcp.rs                     # 本地 MCP Server（Axum）
├── runner.rs                  # AI 工具进程派发、日志流与产物处理
├── scheduler.rs               # 主动巡检调度器
└── workspace.rs               # Markdown 文档解析与同步
```

## 质量与回归

- CI（`.github/workflows/ci.yml`）在 Windows 上执行：ESLint、Vitest、前端构建、`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test`。
- Rust 测试覆盖：数据库迁移（全新库 / 旧版 v0 含 `queued` / 迁移失败回滚 / v3 版本表 / v4 标签字段回填 / v5 工作目录字段 / v6 附件字段）、任务编辑保全字段、任务分页与关键词搜索（含 `%` `_` 转义）、任务标签的规范化/去重/上限校验与增删计数、任务本地工作目录的写入与派发校验、任务附件（文件名净化与重名去重、base64 往返、图片预览、附件清单数据库往返）、批量导入（目录递归与 `.git`/构建目录跳过、不支持类型跳过、同名文档不覆盖、`.doc` 提示另存、`docx` 段落与表格、`xlsx` 多工作表与空单元格、`csv` 转表格）、MCP `claim → progress → complete / fail` 闭环与 claimToken 失效、配置字段级校验、文档路径越权防护、重命名不覆盖、标签改写、历史版本保留上限。
- 前端 Vitest 覆盖 `utils` 的标签解析、frontmatter 剥离、错误文本与金额格式化，以及任务状态过滤与分页去重。
- CSP 回归清单（发布前手动验证一次）：
  1. 浅色 / 深色主题切换正常，状态徽章、审核备注与提示条颜色可读。
  2. 知识库 / 会议正文搜索能命中正文并显示上下文片段。
  3. Markdown 渲染（表格、代码块、任务列表、链接）正常。
  4. 任务派发、日志流、产物预览（文本 / 图片）、审核与执行历史可用。
  5. MCP 健康检查 `GET /health` 正常，`claim_task` → `complete_task` 闭环成功；带外部 `Origin` 的跨域请求被 403 拒绝。
  6. 重复双击启动图标时不再新开进程，而是聚焦已有窗口。
  7. 待办描述框拖入图片 / 粘贴截图 / 「添加附件」三种方式都能落库；详情页「附件」页签可预览图片与文本。
  8. 派发桌面工具后在 AI 客户端对话框 `Ctrl+V` 能带出附件文件本体（或退回路径文本），任务卡片「复制附件」同样生效。
  9. 知识库与会议中心的「导入文件 / 导入目录」可批量导入 md、txt、csv、docx、xlsx，导入结果提示成功数与跳过原因，同名文档不被覆盖。
  10. 设置页「一键写入」后目标客户端配置出现 `worksinan` 条目、原文件生成 `*.json.bak`；「重启服务」后状态恢复为运行中。
  11. 任务表单「历史」下拉能选到最近用过的目录，移除后不再出现，重启应用后列表仍在。
  12. 关闭窗口后进程驻留托盘，托盘菜单「退出 WorkSinan」可完全退出；开启开机自启后重新登录会自动拉起。

## 数据与隐私

所有任务、文档、日志与产物都保存在本地工作区，应用不会主动上传任何数据。MCP Server 仅监听环回地址，并强制将通配 / 局域网地址回退为 `127.0.0.1`；带 `Origin` 头的跨域请求只接受 `127.0.0.1` / `localhost` / `[::1]`，其他来源一律 403，避免本机任意网页通过浏览器调用任务接口。界面偏好（主题、任务分组方式、最近使用的工作目录）只写入本机 `localStorage`；「一键写入 MCP 配置」只改本机客户端的配置文件，并先备份原文件。

## 许可证

[MIT](LICENSE) © 2026 Jeas-Code
