#!/usr/bin/env node
/**
 * WorkSinan 视频多模态抽帧验收门禁 CLI（供任务 verify_cmd 直接调用）
 *
 * 退出码约定：
 *   0 — 视频技术参数与多模态抽帧质检全部通过（WorkSinan 放行进入自动验收或待审核）
 *   1 — 未找到视频产物或质检未通过（WorkSinan 捕获 stderr 返工建议并触发自动重试/返工）
 *
 * 示例：
 *   node packages/worksinan-media-mcp/verify-video.js \
 *     --dir . --min-score 75 --require-audio --brief "产品 30 秒宣传片，含字幕与清晰结尾"
 */

import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

import { loadMediaConfig } from "./lib/config.js";
import { inspectVideo } from "./lib/qa.js";

const VIDEO_EXTS = new Set([".mp4", ".mov", ".mkv", ".webm"]);

export function parseCliArgs(argv) {
  const opts = {
    video: "",
    dir: ".",
    brief: "",
    checklist: [],
    frames: 6,
    minScore: 70,
    minDuration: 0.5,
    maxDuration: 0,
    requireAudio: false,
    skipVlm: false,
    report: "",
    keepFramesDir: "",
    vlmModel: "",
    help: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    switch (arg) {
      case "--help":
      case "-h":
        opts.help = true;
        break;
      case "--video":
        opts.video = argv[++i] || "";
        break;
      case "--dir":
        opts.dir = argv[++i] || ".";
        break;
      case "--brief":
        opts.brief = argv[++i] || "";
        break;
      case "--check":
        if (argv[i + 1]) opts.checklist.push(argv[++i]);
        break;
      case "--frames":
        opts.frames = Number(argv[++i] || 6);
        break;
      case "--min-score":
        opts.minScore = Number(argv[++i] || 70);
        break;
      case "--min-duration":
        opts.minDuration = Number(argv[++i] || 0.5);
        break;
      case "--max-duration":
        opts.maxDuration = Number(argv[++i] || 0);
        break;
      case "--require-audio":
        opts.requireAudio = true;
        break;
      case "--skip-vlm":
        opts.skipVlm = true;
        break;
      case "--report":
        opts.report = argv[++i] || "";
        break;
      case "--keep-frames":
        opts.keepFramesDir = argv[++i] || "";
        break;
      case "--vlm-model":
        opts.vlmModel = argv[++i] || "";
        break;
      default:
        if (!arg.startsWith("-") && !opts.video) {
          opts.video = arg;
        }
        break;
    }
  }
  return opts;
}

/**
 * 在指定目录（最多向下扫描 2 层）自动查找最新修改的视频文件。
 */
export function findLatestVideo(rootDir, maxDepth = 2) {
  const absRoot = path.resolve(rootDir);
  if (!fs.existsSync(absRoot)) return null;
  const candidates = [];

  function walk(dir, depth) {
    if (depth > maxDepth) return;
    let entries;
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      if (entry.name.startsWith(".")) continue;
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        walk(full, depth + 1);
      } else if (entry.isFile()) {
        const ext = path.extname(entry.name).toLowerCase();
        if (VIDEO_EXTS.has(ext)) {
          try {
            const st = fs.statSync(full);
            if (st.size > 0) {
              candidates.push({ path: full, mtimeMs: st.mtimeMs });
            }
          } catch {
            // ignore
          }
        }
      }
    }
  }

  walk(absRoot, 0);
  if (candidates.length === 0) return null;
  candidates.sort((a, b) => b.mtimeMs - a.mtimeMs);
  return candidates[0].path;
}

export async function runVideoVerifyCli(
  argv,
  { env = process.env, configOverride, execFileImpl, fetchImpl, stdout = process.stdout, stderr = process.stderr } = {},
) {
  const opts = parseCliArgs(argv);
  if (opts.help) {
    stdout.write(
      [
        "用法: worksinan-video-qa [--video <file> | --dir <dir>] [选项]",
        "",
        "选项:",
        "  --video <path>         指定待验收视频路径",
        "  --dir <path>           未指定 --video 时，在该目录自动查找最新视频（默认当前目录）",
        "  --brief <text>         预期脚本/主题说明（传给 VLM 质检）",
        "  --check <item>         添加自定义质检清单项（可多次传入）",
        "  --frames <n>           均匀抽帧数量（1~20，默认 6）",
        "  --min-score <n>        多模态模型最低通过分（0~100，默认 70）",
        "  --min-duration <sec>   最短允许时长（默认 0.5）",
        "  --max-duration <sec>   最长允许时长（默认 0 不限）",
        "  --require-audio        强制要求包含音轨",
        "  --skip-vlm             仅执行本地技术与抽帧检查，不调用 VLM",
        "  --report <path>        Markdown 质检报告输出路径（默认在视频同目录写入 video-qa-report.md）",
        "  --keep-frames <dir>    保留抽帧图片到指定目录",
        "  --vlm-model <name>     覆盖默认 VLM 模型名称",
        "",
      ].join("\n"),
    );
    return 0;
  }

  const targetVideo = opts.video ? path.resolve(opts.video) : findLatestVideo(opts.dir);
  if (!targetVideo || !fs.existsSync(targetVideo)) {
    stderr.write(
      `[video-qa] 未找到可验收的视频产物（搜索目录：${path.resolve(opts.dir)}）。请确认成片已输出为 .mp4/.mov/.mkv/.webm。\n`,
    );
    return 1;
  }

  const reportPath =
    opts.report || path.join(path.dirname(targetVideo), "video-qa-report.md");
  const config = configOverride || loadMediaConfig(env);

  try {
    const result = await inspectVideo({
      videoPath: targetVideo,
      brief: opts.brief,
      checklist: opts.checklist,
      frameCount: opts.frames,
      minScore: opts.minScore,
      requireAudio: opts.requireAudio,
      minDurationSec: opts.minDuration,
      maxDurationSec: opts.maxDuration,
      skipVlm: opts.skipVlm,
      reportPath,
      keepFramesDir: opts.keepFramesDir || undefined,
      vlmModel: opts.vlmModel || undefined,
      config,
      execFileImpl,
      fetchImpl,
    });

    stdout.write(
      `[video-qa] 目标视频: ${result.videoPath} (${result.probe.width}x${result.probe.height}, ${result.probe.durationSec}s, 音轨=${result.probe.hasAudio ? "有" : "无"})\n`,
    );
    stdout.write(`[video-qa] 已抽取 ${result.frames.length} 帧，报告已写入: ${result.reportPath}\n`);

    if (result.vlm) {
      stdout.write(
        `[video-qa] 多模态质检评分: ${result.vlm.score}/100（阈值 ${result.minScore}）— ${result.vlm.summary}\n`,
      );
    }

    if (result.passed) {
      stdout.write("[video-qa] 验收通过 (PASS)\n");
      return 0;
    }

    stderr.write("[video-qa] 验收未通过 (FAIL)，返工建议：\n");
    for (const item of result.reworkSuggestions) {
      stderr.write(`  - ${item}\n`);
    }
    return 1;
  } catch (err) {
    stderr.write(`[video-qa] 质检执行异常: ${err?.message || String(err)}\n`);
    return 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  runVideoVerifyCli(process.argv.slice(2)).then((code) => {
    process.exit(code);
  });
}
