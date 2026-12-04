#!/usr/bin/env node
/**
 * WorkSinan 内置链路测试 Agent
 * 真实执行：读取派发时生成的上下文文件，输出过程日志，落盘产物并汇报 token 用量。
 * 用法：node test_agent.js <output_dir>
 */
const fs = require("fs");
const path = require("path");

const outputDir = process.argv[2] || process.cwd();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function log(msg) {
  process.stdout.write(`[test-agent] ${msg}\n`);
}

async function main() {
  log(`工作目录: ${outputDir}`);
  const contextPath = path.join(outputDir, "AGENTS.md");
  if (fs.existsSync(contextPath)) {
    const content = fs.readFileSync(contextPath, "utf8");
    log(`已读取上下文文件 AGENTS.md（${content.length} 字符）`);
  } else {
    log("未找到 AGENTS.md，使用当前目录作为上下文");
  }

  const steps = [
    "解析任务目标与约束",
    "整理输入文档要点",
    "生成交付物草稿",
    "自检并写入产物",
  ];
  for (let i = 0; i < steps.length; i++) {
    await sleep(600);
    const pct = Math.round(((i + 1) / steps.length) * 90);
    log(`${steps[i]}...  进度 ${pct}%`);
  }

  const now = new Date().toISOString();
  const product = [
    "# 任务产物",
    "",
    `生成时间：${now}`,
    `工作目录：${outputDir}`,
    "",
    "## 交付说明",
    "",
    "本文件由 WorkSinan 内置链路测试 Agent 真实生成，用于验证任务派发、日志流、产物落盘与额度统计的完整链路。",
    "",
    "## 已完成事项",
    "",
    "- 读取派发上下文（AGENTS.md）",
    "- 模拟四步执行流程并输出实时日志",
    "- 写入产物文件 PRODUCT.md",
    "- 写入完成摘要 RESULT.md",
    "- 汇报 token 用量与预估费用",
    "",
  ].join("\n");
  fs.writeFileSync(path.join(outputDir, "PRODUCT.md"), product, "utf8");
  log("产物已写入 PRODUCT.md");

  const result = [
    "# 任务完成摘要",
    "",
    "本任务由内置链路测试 Agent 执行，已完成上下文读取、过程日志输出与产物落盘，",
    "用于验证任务派发、日志流、产物审核与额度统计的完整链路。",
    "",
    `完成时间：${now}`,
    "",
  ].join("\n");
  fs.writeFileSync(path.join(outputDir, "RESULT.md"), result, "utf8");
  log("完成摘要已写入 RESULT.md");

  const usage = {
    event: "usage",
    input_tokens: 1280,
    output_tokens: 640,
    estimated_cost_usd: 0.0125,
  };
  process.stdout.write(JSON.stringify(usage) + "\n");
  log("任务完成");
}

main().catch((err) => {
  process.stderr.write(`[test-agent] 执行失败: ${err && err.stack ? err.stack : err}\n`);
  process.exit(1);
});
