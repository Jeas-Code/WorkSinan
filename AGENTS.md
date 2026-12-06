# WorkSinan 开发与代码审查规范（AGENTS.md）

本文件适用于所有人工贡献者及 AI 编程助手 / 数字员工（Codex CLI、Claude Code、Antigravity、Jase、晓诗等）。

## 一、核心原则：代码与文档同步（强制）

**凡是修改用户可见功能、交互流程、默认配置、数据库结构、MCP 工具、Webhook 接口或项目结构，必须在同一提交 / PR 中同步修正与补充相关文档，禁止将文档更新留到后续处理。**

### 必须同步核对的文档

| 代码改动范围 | 必须同步核对/更新的文档位置 |
| --- | --- |
| 新增或调整页面、导航入口（`app/src/App.tsx`、`app/src/views/**`） | `README.md`「功能特性」「界面导览」「项目结构」「CSP 回归清单」 |
| 修改外观主题、壁纸或本地存储（`app/src/lib/theme.ts`、`wallpaperDb.ts`） | `README.md`「多主题外观、自定义壁纸与桌面体验」「数据与隐私」 |
| 新增数据库迁移（`app/src-tauri/src/db/migrations.rs`） | `README.md`「数据库升级」（更新最新 schema 版本号与版本明细）、「项目结构」 |
| 增删改 MCP 工具或 Webhook 接口（`app/src-tauri/src/mcp/**`） | `README.md`「MCP 与 Webhook 集成」（工具总数、工具清单、参数与接口说明） |
| 修改 `tools.yaml` 默认预设或字段校验（`app/src-tauri/src/config.rs`） | `README.md`「配置说明」「内置工具预设」以及 `config/tools.example.yaml`、`config/tools.macos.example.yaml` |
| 修改任务执行引擎、产物校验、群聊编排、外部监控目录、导入格式等核心流程 | `README.md` 对应「功能特性」「附件与批量导入」「质量与回归」 |
| 修改启动 / 打包脚本（`start.bat`、`start.command`）或 CI / Git 钩子 | `README.md`「一键打包并启动」「质量与回归」 |

## 二、代码审查（Code Review）文档核对清单

审查 PR 或提交（包括数字员工 `@晓诗` 执行审查）时，除逻辑、边界与测试外，必须逐项核对：

1. **硬事实零偏移**：数据库 `LATEST_VERSION`、MCP 工具总数与名称、左侧导航入口数、主题皮肤数、默认 CLI 参数与 `README.md` 及示例配置完全一致。
2. **新特性无遗漏**：新加的开关、配额/限制阈值、支持的格式、快捷键或交互闭环已在 `README.md` 准确描述。
3. **旧描述已清理**：被替换或废弃的参数、旧状态、旧限制已从文档与示例配置注释中移除。
4. **隐私与安全同步**：涉及新增本地存储（`localStorage` / `IndexedDB` / `config/*.json`）、外部目录读取或网络请求时，已同步更新「数据与隐私」。
5. **回归清单更新**：新增核心链路已在 `README.md`「质量与回归」中补充单测覆盖说明或 CSP 手动回归项。

## 三、自动化门禁与豁免规则

项目已内置跨平台文档同步门禁脚本 `scripts/check-docs-sync.mjs`，并在以下环节自动运行：

- **手动校验**：在 `app/` 目录下执行 `npm run check:docs`（或根目录执行 `node scripts/check-docs-sync.mjs --facts`）。
- **本地提交前（`.githooks/pre-commit` & `.githooks/commit-msg`）**：
  - 始终强校验硬事实一致性（有偏移直接拦截）；
  - 当提交类型为 `feat:` 或触及结构性入口（`migrations.rs`、`mcp/`、`App.tsx`、`config.rs`、`theme.ts`、启动脚本）但未同步修改文档时，强制拦截提交。
- **本地推送前（`.githooks/pre-push`）与 GitHub Actions CI（`.github/workflows/ci.yml`）**：
  - 始终强校验硬事实一致性；PR 阶段同时校验功能改动与文档同步。

### 豁免说明

- **硬事实一致性校验不可豁免**：若代码版本号、工具数量或导航入口与文档不符，必须修正文档。
- **纯内部重构 / 缺陷修复**：若确实不涉及任何用户可见行为或文档描述变更，可在提交信息或 PR 描述中显式注明 `[skip-docs]`（或临时设置 `SKIP_DOCS_CHECK=1`）跳过变更联动拦截。
