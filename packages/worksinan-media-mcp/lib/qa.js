import fs from "node:fs";
import path from "node:path";

import { extractKeyframes } from "./ffmpeg.js";
import { inspectFramesWithVlm } from "./providers.js";

/**
 * 执行视频技术指标校验（纯本地确定性门禁，不消耗模型 Token）。
 */
export function evaluateTechnicalChecks(
  probe,
  {
    requireAudio = false,
    minDurationSec = 0.5,
    maxDurationSec = 0,
    minWidth = 320,
    minHeight = 240,
  } = {},
) {
  const issues = [];
  if (!probe.hasVideo) {
    issues.push("缺少有效视频轨道");
  }
  if (probe.durationSec < minDurationSec) {
    issues.push(`视频时长过短（当前 ${probe.durationSec}s，要求 >= ${minDurationSec}s）`);
  }
  if (maxDurationSec > 0 && probe.durationSec > maxDurationSec) {
    issues.push(`视频时长超限（当前 ${probe.durationSec}s，要求 <= ${maxDurationSec}s）`);
  }
  if (probe.width < minWidth || probe.height < minHeight) {
    issues.push(
      `视频分辨率不足（当前 ${probe.width}x${probe.height}，要求 >= ${minWidth}x${minHeight}）`,
    );
  }
  if (requireAudio && !probe.hasAudio) {
    issues.push("缺少音频轨道（当前要求包含配音或音轨）");
  }
  return {
    passed: issues.length === 0,
    issues,
  };
}

/**
 * 将质检结果渲染为可读 Markdown 报告，供 WorkSinan 产物目录或人工审核查看。
 */
export function formatQaMarkdownReport(result) {
  const lines = [
    "# 视频多模态抽帧质检报告",
    "",
    `- **结论**：${result.passed ? "通过 (PASS)" : "未通过 (FAIL)"}`,
    `- **视频文件**：\`${result.videoPath}\``,
    `- **综合评分**：${result.vlm ? `${result.vlm.score} / 100（阈值 ${result.minScore}）` : "仅执行技术校验（跳过 VLM）"}`,
    `- **技术参数**：${result.probe.width}x${result.probe.height} · ${result.probe.durationSec}s · ${result.probe.fps}fps · 视频编码 \`${result.probe.videoCodec || "无"}\` · 音轨 \`${result.probe.hasAudio ? result.probe.audioCodec : "无"}\``,
    `- **抽帧数量**：${result.frames.length} 帧`,
    "",
  ];

  lines.push("## 技术门禁校验", "");
  if (result.technical.passed) {
    lines.push("- 全部技术指标通过。");
  } else {
    for (const issue of result.technical.issues) {
      lines.push(`- [FAIL] ${issue}`);
    }
  }
  lines.push("");

  if (result.vlm) {
    lines.push("## 多模态模型抽帧评审", "");
    lines.push(`- **模型**：\`${result.vlm.model}\``);
    lines.push(`- **总评**：${result.vlm.summary}`);
    lines.push("");
    if (result.vlm.frameFindings.length > 0) {
      lines.push("| 帧序号 | 时间点 | 状态 | 观察说明 |");
      lines.push("| --- | --- | --- | --- |");
      for (const f of result.vlm.frameFindings) {
        const idx = f.frame_index ?? "-";
        const ts = f.timestamp_sec !== undefined ? `${f.timestamp_sec}s` : "-";
        const status = f.status || "ok";
        const note = String(f.note || "").replace(/\|/g, "\\|").replace(/\r?\n/g, " ");
        lines.push(`| ${idx} | ${ts} | ${status} | ${note} |`);
      }
      lines.push("");
    }
  }

  if (result.reworkSuggestions.length > 0) {
    lines.push("## 返工修改建议", "");
    for (const suggestion of result.reworkSuggestions) {
      lines.push(`- ${suggestion}`);
    }
    lines.push("");
  }

  return lines.join("\n");
}

/**
 * 完整视频抽帧质检流程：ffprobe 技术检查 -> ffmpeg 均匀抽帧 -> 可选 VLM 视觉评审 -> 输出结构化结果与报告。
 */
export async function inspectVideo({
  videoPath,
  brief = "",
  checklist = [],
  frameCount = 6,
  minScore = 70,
  requireAudio = false,
  minDurationSec = 0.5,
  maxDurationSec = 0,
  minWidth = 320,
  minHeight = 240,
  skipVlm = false,
  keepFramesDir,
  reportPath,
  vlmModel,
  config,
  execFileImpl,
  fetchImpl,
}) {
  const absVideoPath = path.resolve(videoPath);
  const extracted = await extractKeyframes(absVideoPath, {
    frameCount,
    framesDir: keepFramesDir,
    ffmpegBin: config?.ffmpegBin || "ffmpeg",
    ffprobeBin: config?.ffprobeBin || "ffprobe",
    execFileImpl,
  });

  try {
    const technical = evaluateTechnicalChecks(extracted.probe, {
      requireAudio,
      minDurationSec,
      maxDurationSec,
      minWidth,
      minHeight,
    });

    if (extracted.frames.length === 0) {
      technical.passed = false;
      technical.issues.push("未能从视频中成功抽取任何关键帧");
    }

    let vlm = null;
    if (!skipVlm && extracted.frames.length > 0) {
      vlm = await inspectFramesWithVlm({
        frames: extracted.frames,
        probe: extracted.probe,
        brief,
        checklist,
        model: vlmModel,
        config,
        fetchImpl,
      });
    }

    const scoreThreshold = Math.max(0, Math.min(100, Number(minScore) || 70));
    const vlmPassed = skipVlm ? true : Boolean(vlm && vlm.passed && vlm.score >= scoreThreshold);
    const passed = technical.passed && vlmPassed;

    const reworkSuggestions = [
      ...technical.issues,
      ...(vlm?.reworkSuggestions || []),
    ];
    if (!skipVlm && vlm && vlm.score < scoreThreshold && reworkSuggestions.length === 0) {
      reworkSuggestions.push(`多模态视觉评分 ${vlm.score} 低于验收阈值 ${scoreThreshold}，请优化画面与字幕后重新合成`);
    }

    const result = {
      passed,
      minScore: scoreThreshold,
      videoPath: absVideoPath,
      probe: extracted.probe,
      technical,
      frames: extracted.frames.map((f) => ({
        index: f.index,
        timestampSec: f.timestampSec,
        sizeBytes: f.sizeBytes,
        ...(keepFramesDir ? { path: f.path } : {}),
      })),
      vlm,
      reworkSuggestions,
      reportPath: null,
    };

    if (reportPath) {
      const absReport = path.resolve(reportPath);
      fs.mkdirSync(path.dirname(absReport), { recursive: true });
      fs.writeFileSync(absReport, formatQaMarkdownReport(result), "utf8");
      result.reportPath = absReport;
    }

    return result;
  } finally {
    extracted.cleanup();
  }
}
