# WorkSinan 发布与端到端验收矩阵

每次对外发布新版本（`vX.Y.Z`）前，需按本清单在 **macOS** 与 **Windows** 两个目标平台上完成最小端到端验收，并保留测试记录。

## 1. 打包与签名检查
- [ ] `app/package.json`、`app/src-tauri/Cargo.toml`、`app/src-tauri/tauri.conf.json` 三处版本号一致
- [ ] `npm run build && npm test` 全量通过
- [ ] `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test` 全量通过
- [ ] GitHub Actions `release.yml` 产出 macOS（arm64 / x64）与 Windows（NSIS / MSI）安装包
- [ ] 如开启自动更新：确认 `latest.json` 与 `.sig` 签名文件已生成且与设置页公钥匹配
- [ ] 正式发布已配置 `TAURI_SIGNING_PRIVATE_KEY`、`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`，缺少签名密钥时发布工作流应主动失败

## 2. 安装、首次启动与基础驻留
- [ ] 全新安装包安装无报错，首次启动后自动初始化工作区目录与 SQLite 数据库
- [ ] 单实例保护：重复启动应用时聚焦已有主窗口，不产生双进程锁库
- [ ] 托盘驻留：关闭主窗口后程序驻留系统托盘，点击托盘菜单可恢复主窗口或呼出悬浮助手
- [ ] 全局快捷键悬浮助手（默认 `⌘/Ctrl+Shift+Space`）：在外部软件中按快捷键可正常呼出，支持粘贴截图/附件并自由调整窗口大小与输入框高度

## 3. 核心执行路径冒烟
- [ ] **本地 CLI 路径**（如 Claude Code / Codex）：创建任务或悬浮窗直连提问，能实时流式输出并正常终止
- [ ] **桌面 AI 应用路径**（如 Cursor / Trae）：正确复制上下文并唤起目标应用
- [ ] **云端大模型路径**：配置 OpenAI 兼容模型后，悬浮窗直连对话（含贴图）、知识库跨文档问答正常返回结果与原文引用
- [ ] **MCP 外部客户端连接**：本地 `/mcp` 端点可被外部客户端读取工具清单并执行任务查询/创建

## 4. 安全、同步与灾难恢复
- [ ] **密钥隔离验证**：执行 Git 同步与导出「文档与脱敏配置快照」后，检查 `.gitignore` 与快照 ZIP 内不含 `cloud_llm.json`、不含 `webhook_token` / `im_push.secret`
- [ ] **Git 冲突回退**：模拟远端冲突触发同步失败后，点击「一键中止并回退」能完整恢复至同步前状态
- [ ] **外部 IM 回调默认安全**：未配置密钥时拒绝开启 Cloudflare 公网隧道，且 `/webhook/im/{feishu,dingtalk,wecom}` 返回 `403 Forbidden`；点击「撤销全部外部回调凭据」后所有 Token/密钥清空且隧道停止
- [ ] **数据库升级兼容**：使用上一版本遗留的 `work_assistant.db` 启动新版本，验证自动备份 `.bak-*` 与迁移成功，历史任务/群聊/数字员工数据完整

## 5. 在线升级与版本回滚
- [ ] 低版本开启「启动时自动检查更新」后，自动检测到 Draft/Formal 更新清单并在顶部弹出升级提示条
- [ ] 点击「立即下载并重启安装」，验签下载完成并自动重启到新版本
- [ ] **回滚预案**：若新版本发现严重回归，撤回或回指 `latest.json` 至上一稳定版本，并保留用户工作区 `.bak-*` 数据库备份以便降级恢复
