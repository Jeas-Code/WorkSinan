## 变更摘要

<!-- 简述本次修改的背景、核心改动与影响范围 -->

## 变更类型

- [ ] 新特性（`feat`）
- [ ] 缺陷修复（`fix`）
- [ ] 重构 / 性能优化（`refactor` / `perf`）
- [ ] 文档 / 配置 / 工程化（`docs` / `chore` / `ci`）

## 文档同步核对清单（必检）

> 依据 `AGENTS.md` 规范：凡涉及功能、交互流程、默认配置、数据库 Schema、MCP/Webhook 接口或项目结构变更，须在本次 PR 中同步更新文档。

- [ ] 已运行 `node scripts/check-docs-sync.mjs --facts`（或 `cd app && npm run check:docs`）并通过硬事实一致性校验
- [ ] 已同步更新 `README.md` 相关章节（功能特性 / 界面导览 / 配置说明 / 数据库升级 / MCP 与 Webhook / 项目结构 / 数据与隐私）
- [ ] 若修改了默认工具预设或配置字段，已同步更新 `config/tools.example.yaml` 与 `config/tools.macos.example.yaml`
- [ ] 若本次为纯内部实现调整且确认无需更新文档，已在此勾选并在 PR 描述中保留 `[skip-docs]` 标记

## 测试与验证

- [ ] `cd app && npm run lint && npm run test && npm run build`
- [ ] `cd app/src-tauri && cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test`
