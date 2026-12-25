#!/usr/bin/env node
/**
 * WorkSinan 多模态媒体工具链外部 MCP Server（Stdio JSON-RPC 2.0，零外部依赖）
 *
 * 按需挂载到 WorkSinan `config/tools.yaml` 的 `external_mcp_servers` 后，
 * 工具将以 `ext__<server_id>__<tool_name>` 暴露给所有数字员工与本地 CLI。
 */

import readline from "node:readline";
import { pathToFileURL } from "node:url";

import {
  loadMediaConfig,
  resolveOutputPath,
  summarizeConfigForHealth,
} from "./lib/config.js";
import { composeVideo, detectFfmpegTools, probeMedia } from "./lib/ffmpeg.js";
import { generateImage, generateVideoClip, synthesizeSpeech } from "./lib/providers.js";
import { inspectVideo } from "./lib/qa.js";

const SERVER_INFO = {
  name: "worksinan-media-mcp",
  version: "0.4.0",
};

const PROTOCOL_VERSION = "2025-03-26";

export const TOOL_DEFINITIONS = [
  {
    name: "media_health_check",
    description:
      "检查多模态媒体工具链环境状态：本机 ffmpeg/ffprobe 是否可用，以及 TTS/生图/视频生成/VLM 质检端点与模型配置概况（密钥已脱敏）。",
    inputSchema: {
      type: "object",
      properties: {},
      additionalProperties: false,
    },
  },
  {
    name: "synthesize_speech",
    description:
      "调用 OpenAI 兼容语音合成接口（/audio/speech）将口播文案生成音频文件（mp3/wav/opus 等），返回输出路径、字节数与时长。",
    inputSchema: {
      type: "object",
      properties: {
        text: { type: "string", description: "要合成的口播文本内容" },
        output_path: {
          type: "string",
          description: "音频输出路径（绝对路径或相对当前工作目录，例如 ./narration.mp3）",
        },
        voice: { type: "string", description: "音色名称（可选，默认读取 MEDIA_TTS_VOICE 或 alloy）" },
        model: { type: "string", description: "TTS 模型名（可选，默认读取 MEDIA_TTS_MODEL）" },
        format: {
          type: "string",
          enum: ["mp3", "wav", "opus", "aac", "flac"],
          description: "音频封装格式（默认 mp3）",
        },
        speed: { type: "number", description: "语速倍率（0.25~4.0，默认 1.0）" },
      },
      required: ["text", "output_path"],
    },
  },
  {
    name: "generate_image",
    description:
      "调用 OpenAI 兼容图像生成接口（/images/generations）生成分镜画面或封面图并落盘到本地文件。",
    inputSchema: {
      type: "object",
      properties: {
        prompt: { type: "string", description: "画面提示词（描述主体、构图、光线与风格）" },
        output_path: { type: "string", description: "图片保存路径（例如 ./scene_01.png）" },
        size: { type: "string", description: "图片尺寸（默认 1280x720，也可传 1024x1024 / 1536x1024 等）" },
        quality: { type: "string", description: "画质参数（可选，例如 standard / hd / high）" },
        model: { type: "string", description: "生图模型名（可选，默认读取 MEDIA_IMAGE_MODEL）" },
      },
      required: ["prompt", "output_path"],
    },
  },
  {
    name: "generate_video_clip",
    description:
      "调用已配置的视频生成 API 适配器（MEDIA_VIDEO_API_URL）执行文生视频或图生视频，支持同步直出与异步任务轮询。",
    inputSchema: {
      type: "object",
      properties: {
        prompt: { type: "string", description: "视频镜头描述与运镜提示词" },
        output_path: { type: "string", description: "视频片段保存路径（例如 ./clip_01.mp4）" },
        image_path: { type: "string", description: "可选首帧参考图路径（用于图生视频）" },
        duration_sec: { type: "number", description: "目标镜头时长（秒，默认 5）" },
        aspect_ratio: { type: "string", description: "画面比例（默认 16:9）" },
        model: { type: "string", description: "视频生成模型名（可选，默认读取 MEDIA_VIDEO_MODEL）" },
      },
      required: ["prompt", "output_path"],
    },
  },
  {
    name: "compose_video",
    description:
      "使用本机 ffmpeg 将多段图片/视频分镜、配音音轨与可选 SRT 字幕合成为标准 H.264/AAC MP4 成片，并自动 ffprobe 校验参数。",
    inputSchema: {
      type: "object",
      properties: {
        scenes: {
          type: "array",
          description: "按播放顺序排列的分镜素材列表（支持图片与视频混排）",
          items: {
            type: "object",
            properties: {
              path: { type: "string", description: "分镜图片或视频文件的本地路径" },
              type: {
                type: "string",
                enum: ["image", "video"],
                description: "素材类型（可选，默认按文件扩展名自动推断）",
              },
              duration_sec: { type: "number", description: "图片停留时长或视频截取时长（秒，图片默认 4）" },
              trim_start: { type: "number", description: "视频素材起始裁剪时间（秒，可选）" },
              trim_end: { type: "number", description: "视频素材结束裁剪时间（秒，可选）" },
            },
            required: ["path"],
          },
        },
        output_path: { type: "string", description: "成片输出路径（例如 ./final.mp4）" },
        audio_path: { type: "string", description: "可选配音或背景音乐文件路径" },
        subtitle_path: { type: "string", description: "可选 SRT 字幕文件路径（将烧录到画面）" },
        width: { type: "number", description: "输出宽度（默认 1280）" },
        height: { type: "number", description: "输出高度（默认 720）" },
        fps: { type: "number", description: "输出帧率（默认 30）" },
        shortest: { type: "boolean", description: "是否在音视频较短者结束时截断（默认 false）" },
      },
      required: ["scenes", "output_path"],
    },
  },
  {
    name: "inspect_video_frames",
    description:
      "对成片视频执行技术校验（ffprobe）+ 均匀抽帧（ffmpeg）+ 多模态大模型（VLM）视觉质检，输出通过结论、0-100 评分、逐帧问题与返工建议，并可选写入 Markdown 质检报告。",
    inputSchema: {
      type: "object",
      properties: {
        video_path: { type: "string", description: "待验收的视频文件路径" },
        brief: { type: "string", description: "预期脚本、主题或视觉验收标准说明" },
        checklist: {
          type: "array",
          items: { type: "string" },
          description: "自定义质检清单项（可选）",
        },
        frame_count: { type: "number", description: "均匀抽取的关键帧数（1~20，默认 6）" },
        min_score: { type: "number", description: "VLM 视觉验收最低通过分数（0~100，默认 70）" },
        require_audio: { type: "boolean", description: "是否强制要求视频包含音轨（默认 false）" },
        min_duration_sec: { type: "number", description: "最短允许时长（秒，默认 0.5）" },
        max_duration_sec: { type: "number", description: "最长允许时长（秒，0 表示不限）" },
        skip_vlm: { type: "boolean", description: "是否仅执行本地技术与抽帧检查、跳过 VLM 调用（默认 false）" },
        report_path: { type: "string", description: "可选：保存 Markdown 质检报告的文件路径" },
        keep_frames_dir: { type: "string", description: "可选：保留抽帧图片的目录路径（留空则检查完自动清理）" },
        vlm_model: { type: "string", description: "可选：覆盖默认 VLM 模型名称" },
      },
      required: ["video_path"],
    },
  },
];

function toolSuccess(payload) {
  return {
    content: [
      {
        type: "text",
        text: typeof payload === "string" ? payload : JSON.stringify(payload, null, 2),
      },
    ],
    isError: false,
  };
}

function toolError(message) {
  return {
    content: [{ type: "text", text: String(message || "未知错误") }],
    isError: true,
  };
}

/**
 * 执行单个 MCP 工具调用（抽离为纯函数以便单元测试直接调用）。
 */
export async function handleToolCall(
  name,
  args = {},
  { env = process.env, configOverride, execFileImpl, fetchImpl } = {},
) {
  const config = configOverride || loadMediaConfig(env);

  try {
    switch (name) {
      case "media_health_check": {
        const ffmpegStatus = await detectFfmpegTools({
          ffmpegBin: config.ffmpegBin,
          ffprobeBin: config.ffprobeBin,
          execFileImpl,
        });
        return toolSuccess({
          server: SERVER_INFO,
          ffmpeg: ffmpegStatus.ffmpeg,
          ffprobe: ffmpegStatus.ffprobe,
          providers: summarizeConfigForHealth(config),
        });
      }

      case "synthesize_speech": {
        const outputPath = resolveOutputPath(
          args.output_path,
          `speech_${Date.now()}.${args.format || "mp3"}`,
          config.defaultOutputDir,
        );
        const res = await synthesizeSpeech({
          text: args.text,
          outputPath,
          voice: args.voice,
          model: args.model,
          format: args.format,
          speed: args.speed,
          config,
          fetchImpl,
        });
        let durationSec = null;
        try {
          const probe = await probeMedia(outputPath, {
            ffprobeBin: config.ffprobeBin,
            execFileImpl,
          });
          durationSec = probe.durationSec;
        } catch {
          // 未安装 ffprobe 时不阻断 TTS 成功返回
        }
        return toolSuccess({ ...res, durationSec });
      }

      case "generate_image": {
        const outputPath = resolveOutputPath(
          args.output_path,
          `image_${Date.now()}.png`,
          config.defaultOutputDir,
        );
        const res = await generateImage({
          prompt: args.prompt,
          outputPath,
          size: args.size,
          quality: args.quality,
          model: args.model,
          config,
          fetchImpl,
        });
        return toolSuccess(res);
      }

      case "generate_video_clip": {
        const outputPath = resolveOutputPath(
          args.output_path,
          `clip_${Date.now()}.mp4`,
          config.defaultOutputDir,
        );
        const res = await generateVideoClip({
          prompt: args.prompt,
          imagePath: args.image_path,
          durationSec: args.duration_sec,
          aspectRatio: args.aspect_ratio,
          outputPath,
          model: args.model,
          config,
          fetchImpl,
        });
        return toolSuccess(res);
      }

      case "compose_video": {
        const outputPath = resolveOutputPath(
          args.output_path,
          `final_${Date.now()}.mp4`,
          config.defaultOutputDir,
        );
        const res = await composeVideo(
          {
            scenes: args.scenes,
            audioPath: args.audio_path,
            subtitlePath: args.subtitle_path,
            outputPath,
            width: args.width,
            height: args.height,
            fps: args.fps,
            shortest: Boolean(args.shortest),
          },
          {
            ffmpegBin: config.ffmpegBin,
            ffprobeBin: config.ffprobeBin,
            execFileImpl,
          },
        );
        return toolSuccess(res);
      }

      case "inspect_video_frames": {
        const res = await inspectVideo({
          videoPath: args.video_path,
          brief: args.brief,
          checklist: args.checklist,
          frameCount: args.frame_count,
          minScore: args.min_score,
          requireAudio: Boolean(args.require_audio),
          minDurationSec: args.min_duration_sec,
          maxDurationSec: args.max_duration_sec,
          skipVlm: Boolean(args.skip_vlm),
          reportPath: args.report_path,
          keepFramesDir: args.keep_frames_dir,
          vlmModel: args.vlm_model,
          config,
          execFileImpl,
          fetchImpl,
        });
        return toolSuccess(res);
      }

      default:
        return toolError(`未知工具: ${name}`);
    }
  } catch (err) {
    return toolError(err?.message || String(err));
  }
}

/**
 * 处理单条 JSON-RPC 2.0 请求并返回响应对象（通知消息返回 null）。
 */
export async function handleJsonRpcMessage(msg, runtimeOpts = {}) {
  if (!msg || typeof msg !== "object") {
    return {
      jsonrpc: "2.0",
      id: null,
      error: { code: -32600, message: "Invalid Request" },
    };
  }

  const hasId = Object.prototype.hasOwnProperty.call(msg, "id") && msg.id !== undefined;
  const method = msg.method;

  if (method === "notifications/initialized" || method === "notifications/cancelled") {
    return null;
  }

  if (method === "initialize") {
    return {
      jsonrpc: "2.0",
      id: msg.id,
      result: {
        protocolVersion: PROTOCOL_VERSION,
        capabilities: { tools: {} },
        serverInfo: SERVER_INFO,
      },
    };
  }

  if (method === "ping") {
    return hasId ? { jsonrpc: "2.0", id: msg.id, result: {} } : null;
  }

  if (method === "tools/list") {
    return {
      jsonrpc: "2.0",
      id: msg.id,
      result: {
        tools: TOOL_DEFINITIONS,
      },
    };
  }

  if (method === "tools/call") {
    const toolName = msg.params?.name;
    const toolArgs = msg.params?.arguments || {};
    const result = await handleToolCall(toolName, toolArgs, runtimeOpts);
    return {
      jsonrpc: "2.0",
      id: msg.id,
      result,
    };
  }

  if (!hasId) {
    return null;
  }

  return {
    jsonrpc: "2.0",
    id: msg.id,
    error: {
      code: -32601,
      message: `Method not found: ${method}`,
    },
  };
}

export function startStdioServer() {
  const rl = readline.createInterface({
    input: process.stdin,
    crlfDelay: Infinity,
  });

  rl.on("line", async (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    let parsed;
    try {
      parsed = JSON.parse(trimmed);
    } catch {
      process.stderr.write(`[worksinan-media-mcp] 忽略非 JSON 输入行\n`);
      return;
    }

    try {
      const response = await handleJsonRpcMessage(parsed);
      if (response) {
        process.stdout.write(`${JSON.stringify(response)}\n`);
      }
    } catch (err) {
      if (parsed && parsed.id !== undefined) {
        process.stdout.write(
          `${JSON.stringify({
            jsonrpc: "2.0",
            id: parsed.id,
            error: { code: -32603, message: err?.message || String(err) },
          })}\n`,
        );
      }
    }
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  startStdioServer();
}
