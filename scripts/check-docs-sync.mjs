#!/usr/bin/env node
/**
 * WorkSinan 文档同步与代码一致性门禁脚本（跨平台，零外部依赖）
 *
 * 用法：
 *   node scripts/check-docs-sync.mjs --facts
 *     仅校验代码硬事实与 README.md / 示例配置的一致性（DB 版本、MCP 工具、导航入口、主题数等）
 *
 *   node scripts/check-docs-sync.mjs --staged [--commit-msg-file <path>]
 *     校验硬事实 + 校验本次 git staged 改动是否需要同步更新文档
 *
 *   node scripts/check-docs-sync.mjs --range <base..head> [--pr-body-file <path>]
 *     校验硬事实 + 校验指定提交范围内的功能改动是否同步更新文档（用于 CI PR 检查）
 *
 * 环境变量：
 *   SKIP_DOCS_CHECK=1  仅跳过「变更联动提示/拦截」，不跳过硬事实一致性校验。
 */

import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const ROOT = path.resolve(__dirname, "..");

const DOC_FILES = [
  "README.md",
  "config/tools.example.yaml",
  "config/tools.macos.example.yaml",
];

// 改动以下路径通常意味着用户可见功能、交互流程或架构变化，需同步检查 README.md
const FEATURE_RULES = [
  {
    pattern: /^app\/src\/App\.tsx$/,
    hint: "README.md「界面导览」「桌面体验」",
    structural: true,
  },
  {
    pattern: /^app\/src\/views\//,
    hint: "README.md「功能特性」「界面导览」「项目结构」",
    structural: false,
  },
  {
    pattern: /^app\/src\/(lib\/theme\.ts|lib\/wallpaperDb\.ts|components\/Theme.*\.tsx)$/,
    hint: "README.md「多主题外观、自定义壁纸与桌面体验」「数据与隐私」",
    structural: true,
  },
  {
    pattern: /^app\/src-tauri\/src\/db\/migrations\.rs$/,
    hint: "README.md「数据库升级」（当前 schema 版本与迁移明细）",
    structural: true,
  },
  {
    pattern: /^app\/src-tauri\/src\/mcp\//,
    hint: "README.md「MCP 与 Webhook 集成」（工具数量、工具清单与接口说明）",
    structural: true,
  },
  {
    pattern: /^app\/src-tauri\/src\/config\.rs$/,
    hint: "README.md「配置说明」「内置工具预设」与 config/tools*.example.yaml",
    structural: true,
  },
  {
    pattern: /^app\/src-tauri\/src\/(commands|runner|import)\//,
    hint: "README.md 对应「功能特性」「配置说明」「项目结构」",
    structural: false,
  },
  {
    pattern: /^app\/src-tauri\/src\/(advisor|attachments|chat_orchestrator|cloud_llm|memory|scheduler|task_io|watch_folders|workspace)\.rs$/,
    hint: "README.md 对应「功能特性」「工作区结构」「项目结构」",
    structural: false,
  },
  {
    pattern: /^(start\.bat|start\.command)$/,
    hint: "README.md「一键打包并启动」",
    structural: true,
  },
];

function readText(relPath) {
  return fs.readFileSync(path.join(ROOT, relPath), "utf8");
}

function runGit(args) {
  return execFileSync("git", args, {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
}

/**
 * 1. 硬事实一致性校验（始终执行，零误报）
 */
function checkFacts() {
  const errors = [];
  const readme = readText("README.md");

  // 1.1 数据库 Schema 版本
  const migrationsRs = readText("app/src-tauri/src/db/migrations.rs");
  const verMatch = migrationsRs.match(/pub\s+const\s+LATEST_VERSION\s*:\s*i64\s*=\s*(\d+)\s*;/);
  if (verMatch) {
    const latestVer = verMatch[1];
    const readmeVerMatch = readme.match(/当前\s+schema\s+版本为\s+\*\*(\d+)\*\*/);
    if (!readmeVerMatch) {
      errors.push(`README.md 未找到「当前 schema 版本为 **${latestVer}**」说明`);
    } else if (readmeVerMatch[1] !== latestVer) {
      errors.push(
        `数据库 Schema 版本偏移：migrations.rs 为 v${latestVer}，但 README.md 仍写为 v${readmeVerMatch[1]}`,
      );
    }
    const treeVerMatch = readme.match(/migrations\(v(\d+)\)/);
    if (treeVerMatch && treeVerMatch[1] !== latestVer) {
      errors.push(
        `项目结构树中的数据库版本偏移：migrations.rs 为 v${latestVer}，但 README.md 写为 migrations(v${treeVerMatch[1]})`,
      );
    }
  }

  // 1.2 MCP 工具数量与工具名清单
  const protocolRs = readText("app/src-tauri/src/mcp/protocol.rs");
  const toolListStart = protocolRs.indexOf("fn tool_list()");
  const toolListEnd = protocolRs.indexOf("const CLOUD_ASSISTANT_TOOLS");
  if (toolListStart !== -1 && toolListEnd !== -1) {
    const block = protocolRs.slice(toolListStart, toolListEnd);
    const toolNames = [...block.matchAll(/"name"\s*:\s*"([a-z0-9_]+)"/g)].map((m) => m[1]);
    const toolCount = toolNames.length;

    const countPatterns = [
      { regex: /提供\s+\*\*(\d+)\s*个工具\*\*/, label: "功能特性中的 MCP 工具总数" },
      { regex: /提供的工具（共\s*(\d+)\s*个）/, label: "MCP 章节中的工具总数" },
      { regex: /(\d+)\s*个\s*tools/, label: "项目结构树中的 MCP tools 数量" },
    ];
    for (const { regex, label } of countPatterns) {
      const m = readme.match(regex);
      if (m && Number(m[1]) !== toolCount) {
        errors.push(`${label}偏移：protocol.rs 定义了 ${toolCount} 个工具，但 README.md 写为 ${m[1]} 个`);
      }
    }

    const missingTools = toolNames.filter((name) => !readme.includes(`\`${name}\``));
    if (missingTools.length > 0) {
      errors.push(`README.md 缺少以下 MCP 工具说明：${missingTools.join("、")}`);
    }
  }

  // 1.3 前端左侧导航入口数量与名称
  const appTsx = readText("app/src/App.tsx");
  const navBlockMatch = appTsx.match(/const\s+NAV_ITEMS[\s\S]*?=\s*\[([\s\S]*?)\];/);
  if (navBlockMatch) {
    const labels = [...navBlockMatch[1].matchAll(/label\s*:\s*"([^"]+)"/g)].map((m) => m[1]);
    const missingNav = labels.filter((label) => !readme.includes(`| ${label} |`));
    if (missingNav.length > 0) {
      errors.push(`README.md「界面导览」表格缺少左侧导航入口：${missingNav.join("、")}`);
    }
  }

  // 1.4 主题皮肤数量
  const themeTs = readText("app/src/lib/theme.ts");
  const skinsBlockMatch = themeTs.match(/export\s+const\s+THEME_SKINS[\s\S]*?=\s*\[([\s\S]*?)\n\];/);
  if (skinsBlockMatch) {
    const skinCount = [...skinsBlockMatch[1].matchAll(/key\s*:\s*"([^"]+)"/g)].length;
    const readmeSkinMatch = readme.match(/\*\*(\d+)\s*套主题皮肤\*\*/);
    if (readmeSkinMatch && Number(readmeSkinMatch[1]) !== skinCount) {
      errors.push(
        `主题皮肤数量偏移：theme.ts 定义了 ${skinCount} 套，但 README.md 写为 ${readmeSkinMatch[1]} 套`,
      );
    }
  }

  // 1.5 默认 Codex 参数与示例配置注释一致性
  const configRs = readText("app/src-tauri/src/config.rs");
  if (configRs.includes("--dangerously-bypass-approvals-and-sandbox")) {
    for (const file of DOC_FILES) {
      const content = readText(file);
      if (content.includes("danger-full-access")) {
        errors.push(`${file} 仍残留已过时的 danger-full-access 参数或注释`);
      }
    }
  }

  return errors;
}

/**
 * 2. 变更联动检查：判断改动的功能代码是否同步更新了文档
 */
function checkDiffSync({ changedFiles, commitMessages, skipFlagText, mode }) {
  const matchedRules = [];
  const touchedFeatureFiles = [];
  let hasStructuralChange = false;

  for (const rawFile of changedFiles) {
    const file = rawFile.replace(/\\/g, "/");
    for (const rule of FEATURE_RULES) {
      if (rule.pattern.test(file)) {
        touchedFeatureFiles.push(file);
        if (!matchedRules.includes(rule.hint)) {
          matchedRules.push(rule.hint);
        }
        if (rule.structural) {
          hasStructuralChange = true;
        }
        break;
      }
    }
  }

  if (touchedFeatureFiles.length === 0) {
    return { status: "ok" };
  }

  const normalizedChanged = changedFiles.map((f) => f.replace(/\\/g, "/"));
  const docsUpdated = normalizedChanged.some((f) => DOC_FILES.includes(f));
  if (docsUpdated) {
    return { status: "ok" };
  }

  const combinedText = `${commitMessages || ""}\n${skipFlagText || ""}`;
  const explicitlySkipped =
    process.env.SKIP_DOCS_CHECK === "1" ||
    /\[skip-docs\]/i.test(combinedText) ||
    /docs:\s*none/i.test(combinedText);

  if (explicitlySkipped) {
    return { status: "skipped", touchedFeatureFiles };
  }

  const hasFeatCommit = /(^|\n)\s*feat(\([^)]+\))?:/i.test(commitMessages || "");

  // 触发强制阻断的条件：
  // 1) 提交类型为 feat:，或
  // 2) 修改了结构性入口文件（migrations.rs / mcp/ / App.tsx / config.rs / theme.ts / 启动脚本）
  const shouldBlock =
    mode === "commit-msg" || mode === "range"
      ? hasFeatCommit || hasStructuralChange
      : false;

  return {
    status: shouldBlock ? "error" : "warn",
    touchedFeatureFiles,
    matchedRules,
    hasFeatCommit,
    hasStructuralChange,
  };
}

function parseArgs(argv) {
  const opts = {
    factsOnly: false,
    staged: false,
    range: null,
    commitMsgFile: null,
    prBodyFile: null,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--facts") opts.factsOnly = true;
    else if (arg === "--staged") opts.staged = true;
    else if (arg === "--range") opts.range = argv[++i];
    else if (arg === "--commit-msg-file") opts.commitMsgFile = argv[++i];
    else if (arg === "--pr-body-file") opts.prBodyFile = argv[++i];
  }
  return opts;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));

  // 第一阶段：始终执行硬事实一致性强校验
  const factErrors = checkFacts();
  if (factErrors.length > 0) {
    console.error("\n[docs-sync] 检测到代码与文档硬事实不一致，请先修正：");
    for (const err of factErrors) {
      console.error(`  - ${err}`);
    }
    console.error("\n提示：参考 AGENTS.md 中的「文档同步核对清单」完成同步后重试。\n");
    process.exit(1);
  }

  if (opts.factsOnly || (!opts.staged && !opts.range)) {
    console.log("[docs-sync] 代码与文档硬事实校验通过");
    process.exit(0);
  }

  // 第二阶段：变更联动校验
  let changedFiles = [];
  let commitMessages = "";
  let skipFlagText = "";
  let mode = "staged";

  if (opts.staged) {
    const out = runGit(["diff", "--cached", "--name-only", "--diff-filter=ACMR"]);
    changedFiles = out ? out.split(/\r?\n/).filter(Boolean) : [];
    if (opts.commitMsgFile && fs.existsSync(opts.commitMsgFile)) {
      commitMessages = fs.readFileSync(opts.commitMsgFile, "utf8");
      mode = "commit-msg";
    }
  } else if (opts.range) {
    mode = "range";
    const out = runGit(["diff", "--name-only", "--diff-filter=ACMR", opts.range]);
    changedFiles = out ? out.split(/\r?\n/).filter(Boolean) : [];
    try {
      commitMessages = runGit(["log", "--format=%s%n%b", opts.range]);
    } catch {
      commitMessages = "";
    }
    if (opts.prBodyFile && fs.existsSync(opts.prBodyFile)) {
      skipFlagText = fs.readFileSync(opts.prBodyFile, "utf8");
    } else if (process.env.PR_BODY) {
      skipFlagText = process.env.PR_BODY;
    }
  }

  const result = checkDiffSync({ changedFiles, commitMessages, skipFlagText, mode });

  if (result.status === "ok") {
    console.log("[docs-sync] 文档同步门禁检查通过");
    process.exit(0);
  }

  if (result.status === "skipped") {
    console.log("[docs-sync] 已声明 [skip-docs] / SKIP_DOCS_CHECK=1，跳过本次变更联动拦截");
    process.exit(0);
  }

  const previewFiles = result.touchedFeatureFiles.slice(0, 8);
  const moreCount = result.touchedFeatureFiles.length - previewFiles.length;

  if (result.status === "warn") {
    console.warn("\n[docs-sync] 提醒：本次修改了功能/流程代码，但未同步更新 README.md：");
    for (const f of previewFiles) console.warn(`  - ${f}`);
    if (moreCount > 0) console.warn(`  - … 另有 ${moreCount} 个文件`);
    console.warn("  建议核对以下章节是否有行为或流程变更：");
    for (const hint of result.matchedRules) console.warn(`  * ${hint}`);
    console.warn("  （如属纯内部重构/缺陷修复且无用户可见变化，可忽略本提醒）\n");
    process.exit(0);
  }

  console.error("\n[docs-sync] 文档同步门禁未通过：本次包含新特性（feat）或结构性功能改动，但未同步更新文档！");
  console.error("  涉及代码文件：");
  for (const f of previewFiles) console.error(`  - ${f}`);
  if (moreCount > 0) console.error(`  - … 另有 ${moreCount} 个文件`);
  console.error("  请同步核对并更新：");
  for (const hint of result.matchedRules) console.error(`  * ${hint}`);
  console.error(
    "\n  如确认本次改动完全不涉及文档描述（纯内部实现调整），请在提交信息或 PR 描述中加入 [skip-docs]，或临时执行 SKIP_DOCS_CHECK=1 git commit ...\n",
  );
  process.exit(1);
}

main();
