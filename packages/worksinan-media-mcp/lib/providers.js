import fs from "node:fs";
import path from "node:path";

import { endpointUrl } from "./config.js";

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function createAbortSignal(timeoutMs) {
  if (typeof AbortSignal !== "undefined" && typeof AbortSignal.timeout === "function") {
    return AbortSignal.timeout(timeoutMs);
  }
  const controller = new AbortController();
  setTimeout(() => controller.abort(), timeoutMs);
  return controller.signal;
}

/**
 * 从模型回复中稳健提取 JSON（兼容 ```json ... ``` 代码块或前后附带文字）。
 * @param {string} raw
 */
export function extractJsonValue(raw) {
  const trimmed = String(raw || "").trim();
  if (!trimmed) {
    throw new Error("多模态模型返回空内容");
  }
  try {
    return JSON.parse(trimmed);
  } catch {
    // fallthrough
  }
  const fenceMatch = trimmed.match(/```(?:json)?\s*([\s\S]*?)```/i);
  if (fenceMatch && fenceMatch[1]) {
    try {
      return JSON.parse(fenceMatch[1].trim());
    } catch {
      // fallthrough
    }
  }
  const start = trimmed.indexOf("{");
  const end = trimmed.lastIndexOf("}");
  if (start !== -1 && end > start) {
    try {
      return JSON.parse(trimmed.slice(start, end + 1));
    } catch {
      // fallthrough
    }
  }
  throw new Error(`多模态质检返回内容无法解析为合法 JSON: ${trimmed.slice(0, 200)}`);
}

/**
 * 语音合成（OpenAI 兼容 POST /audio/speech）。
 */
export async function synthesizeSpeech({
  text,
  outputPath,
  voice,
  model,
  format = "mp3",
  speed = 1.0,
  config,
  fetchImpl = globalThis.fetch,
}) {
  const cleanText = String(text || "").trim();
  if (!cleanText) {
    throw new Error("text 不能为空");
  }
  if (!config?.tts?.apiKey) {
    throw new Error(
      "未配置语音合成 API Key（请设置 MEDIA_TTS_API_KEY / MEDIA_API_KEY / OPENAI_API_KEY 或在 WorkSinan 中配置云端大模型）",
    );
  }

  const url = endpointUrl(config.tts.baseUrl, "audio/speech");
  const chosenModel = model || config.tts.model || "tts-1";
  const chosenVoice = voice || config.tts.voice || "alloy";
  const chosenFormat = String(format || "mp3").toLowerCase();
  const clampedSpeed = Math.max(0.25, Math.min(4.0, Number(speed) || 1.0));

  const resp = await fetchImpl(url, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${config.tts.apiKey}`,
    },
    body: JSON.stringify({
      model: chosenModel,
      voice: chosenVoice,
      input: cleanText,
      response_format: chosenFormat,
      speed: clampedSpeed,
    }),
    signal: createAbortSignal(config.httpTimeoutMs || 120_000),
  });

  if (!resp.ok) {
    const errBody = await resp.text().catch(() => "");
    throw new Error(`语音合成接口返回 HTTP ${resp.status}: ${errBody.slice(0, 260)}`);
  }

  const arrayBuf = await resp.arrayBuffer();
  const buffer = Buffer.from(arrayBuf);
  if (buffer.length === 0) {
    throw new Error("语音合成接口返回空音频数据");
  }
  fs.mkdirSync(path.dirname(outputPath), { recursive: true });
  fs.writeFileSync(outputPath, buffer);

  return {
    outputPath,
    sizeBytes: buffer.length,
    model: chosenModel,
    voice: chosenVoice,
    format: chosenFormat,
  };
}

/**
 * 画面生成（OpenAI 兼容 POST /images/generations）。
 */
export async function generateImage({
  prompt,
  outputPath,
  size = "1280x720",
  quality,
  model,
  config,
  fetchImpl = globalThis.fetch,
}) {
  const cleanPrompt = String(prompt || "").trim();
  if (!cleanPrompt) {
    throw new Error("prompt 不能为空");
  }
  if (!config?.image?.apiKey) {
    throw new Error(
      "未配置图像生成 API Key（请设置 MEDIA_IMAGE_API_KEY / MEDIA_API_KEY / OPENAI_API_KEY）",
    );
  }

  const url = endpointUrl(config.image.baseUrl, "images/generations");
  const chosenModel = model || config.image.model || "gpt-image-1";
  const payload = {
    model: chosenModel,
    prompt: cleanPrompt,
    size,
    n: 1,
  };
  if (quality) {
    payload.quality = quality;
  }

  const resp = await fetchImpl(url, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${config.image.apiKey}`,
    },
    body: JSON.stringify(payload),
    signal: createAbortSignal(config.httpTimeoutMs || 120_000),
  });

  if (!resp.ok) {
    const errBody = await resp.text().catch(() => "");
    throw new Error(`图像生成接口返回 HTTP ${resp.status}: ${errBody.slice(0, 260)}`);
  }

  const data = await resp.json();
  const first = Array.isArray(data?.data) ? data.data[0] : null;
  if (!first) {
    throw new Error("图像生成接口响应缺少 data[0]");
  }

  let buffer;
  if (first.b64_json) {
    buffer = Buffer.from(first.b64_json, "base64");
  } else if (first.url) {
    const dl = await fetchImpl(first.url, {
      signal: createAbortSignal(config.httpTimeoutMs || 120_000),
    });
    if (!dl.ok) {
      throw new Error(`下载生成图片失败 HTTP ${dl.status}`);
    }
    buffer = Buffer.from(await dl.arrayBuffer());
  } else {
    throw new Error("图像生成响应既无 b64_json 也无 url");
  }

  fs.mkdirSync(path.dirname(outputPath), { recursive: true });
  fs.writeFileSync(outputPath, buffer);

  return {
    outputPath,
    sizeBytes: buffer.length,
    model: chosenModel,
    size,
    revisedPrompt: first.revised_prompt || null,
  };
}

function pickVideoUrl(obj) {
  return (
    obj?.video_url ||
    obj?.videoUrl ||
    obj?.url ||
    obj?.output?.video_url ||
    obj?.output?.url ||
    obj?.result?.video_url ||
    (Array.isArray(obj?.data) ? obj.data[0]?.url || obj.data[0]?.video_url : null) ||
    null
  );
}

/**
 * 视频片段生成适配器（预留可插拔 HTTP 视频生成 API，兼容同步直出与异步任务轮询）。
 */
export async function generateVideoClip({
  prompt,
  imagePath,
  durationSec = 5,
  aspectRatio = "16:9",
  outputPath,
  model,
  pollIntervalMs = 3000,
  maxPollMs = 300_000,
  config,
  fetchImpl = globalThis.fetch,
}) {
  const cleanPrompt = String(prompt || "").trim();
  if (!cleanPrompt) {
    throw new Error("prompt 不能为空");
  }
  if (!config?.video?.endpoint) {
    throw new Error(
      "尚未配置外部视频生成 API 端点（MEDIA_VIDEO_API_URL）。若暂未接入文生视频服务，可改用 generate_image 生成分镜图后调用 compose_video 合成视频。",
    );
  }
  if (!config?.video?.apiKey) {
    throw new Error("未配置视频生成 API Key（请设置 MEDIA_VIDEO_API_KEY 或 MEDIA_API_KEY）");
  }

  const chosenModel = model || config.video.model || "video-1";
  const body = {
    model: chosenModel,
    prompt: cleanPrompt,
    duration: Number(durationSec) || 5,
    aspect_ratio: aspectRatio,
  };

  if (imagePath) {
    if (!fs.existsSync(imagePath)) {
      throw new Error(`参考图不存在: ${imagePath}`);
    }
    const ext = path.extname(imagePath).toLowerCase();
    const mime =
      ext === ".png" ? "image/png" : ext === ".webp" ? "image/webp" : "image/jpeg";
    const b64 = fs.readFileSync(imagePath).toString("base64");
    body.image_url = `data:${mime};base64,${b64}`;
  }

  const resp = await fetchImpl(config.video.endpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${config.video.apiKey}`,
    },
    body: JSON.stringify(body),
    signal: createAbortSignal(config.httpTimeoutMs || 120_000),
  });

  if (!resp.ok) {
    const errBody = await resp.text().catch(() => "");
    throw new Error(`视频生成接口返回 HTTP ${resp.status}: ${errBody.slice(0, 260)}`);
  }

  const contentType = String(resp.headers?.get?.("content-type") || "").toLowerCase();
  let videoBuffer = null;
  let videoUrl = null;
  let taskId = null;

  if (contentType.startsWith("video/") || contentType.includes("octet-stream")) {
    videoBuffer = Buffer.from(await resp.arrayBuffer());
  } else {
    const json = await resp.json();
    videoUrl = pickVideoUrl(json);
    taskId = json?.id || json?.task_id || json?.taskId || null;

    if (!videoUrl && taskId) {
      const statusUrl =
        json?.status_url ||
        (config.video.statusEndpoint
          ? config.video.statusEndpoint.replace(/\{task_id\}/g, encodeURIComponent(String(taskId)))
          : `${config.video.endpoint.replace(/\/+$/, "")}/${encodeURIComponent(String(taskId))}`);

      const deadline = Date.now() + maxPollMs;
      while (Date.now() < deadline) {
        await sleep(pollIntervalMs);
        const pollResp = await fetchImpl(statusUrl, {
          method: "GET",
          headers: {
            Authorization: `Bearer ${config.video.apiKey}`,
          },
          signal: createAbortSignal(Math.min(config.httpTimeoutMs || 120_000, 60_000)),
        });
        if (!pollResp.ok) {
          const pollErr = await pollResp.text().catch(() => "");
          throw new Error(`轮询视频任务状态失败 HTTP ${pollResp.status}: ${pollErr.slice(0, 200)}`);
        }
        const pollJson = await pollResp.json();
        const status = String(pollJson?.status || pollJson?.state || "").toLowerCase();
        videoUrl = pickVideoUrl(pollJson);
        if (videoUrl || ["succeeded", "completed", "done", "success"].includes(status)) {
          if (!videoUrl) {
            throw new Error(`视频生成任务 ${taskId} 已完成但未返回 video_url`);
          }
          break;
        }
        if (["failed", "error", "cancelled", "canceled"].includes(status)) {
          throw new Error(
            `视频生成任务 ${taskId} 失败: ${pollJson?.error?.message || pollJson?.error || status}`,
          );
        }
      }
      if (!videoUrl) {
        throw new Error(`视频生成任务 ${taskId} 轮询超时（>${Math.round(maxPollMs / 1000)}s）`);
      }
    }
  }

  if (!videoBuffer) {
    if (!videoUrl) {
      throw new Error("视频生成接口未返回视频二进制流、video_url 或可轮询的 task_id");
    }
    const dl = await fetchImpl(videoUrl, {
      signal: createAbortSignal(config.httpTimeoutMs || 120_000),
    });
    if (!dl.ok) {
      throw new Error(`下载生成视频失败 HTTP ${dl.status}`);
    }
    videoBuffer = Buffer.from(await dl.arrayBuffer());
  }

  fs.mkdirSync(path.dirname(outputPath), { recursive: true });
  fs.writeFileSync(outputPath, videoBuffer);

  return {
    outputPath,
    sizeBytes: videoBuffer.length,
    model: chosenModel,
    taskId,
    sourceUrl: videoUrl,
  };
}

/**
 * 调用 OpenAI 兼容多模态大模型（VLM）对抽帧图片执行视觉验收质检。
 */
export async function inspectFramesWithVlm({
  frames,
  probe,
  brief = "",
  checklist = [],
  model,
  config,
  fetchImpl = globalThis.fetch,
}) {
  if (!Array.isArray(frames) || frames.length === 0) {
    throw new Error("没有可供质检的抽帧图片");
  }
  if (!config?.vlm?.apiKey) {
    throw new Error(
      "未配置多模态质检模型 API Key（请设置 MEDIA_VLM_API_KEY / MEDIA_API_KEY / OPENAI_API_KEY 或在 WorkSinan 中配置云端大模型）",
    );
  }

  const chosenModel = model || config.vlm.model || "gpt-4o-mini";
  const url = endpointUrl(config.vlm.baseUrl, "chat/completions");

  const checklistText =
    Array.isArray(checklist) && checklist.length > 0
      ? checklist.map((item, idx) => `${idx + 1}. ${item}`).join("\n")
      : [
          "1. 画面是否清晰完整，无黑屏、纯色废帧、严重花屏或错位遮挡",
          "2. 若包含字幕或文字，排版是否可读、无乱码或明显裁切",
          "3. 画面内容与镜头节奏是否符合预期脚本/主题要求",
        ].join("\n");

  const systemPrompt = [
    "你是严谨的视频交付质检评审员。你将看到按时间顺序抽取的视频关键帧与技术参数。",
    "请仅输出一个合法 JSON 对象（不要输出多余解释），结构如下：",
    '{',
    '  "passed": true,',
    '  "score": 85,',
    '  "summary": "一句话总结视频整体视觉质量与达标情况",',
    '  "frame_findings": [',
    '    { "frame_index": 1, "timestamp_sec": 1.2, "status": "ok|warn|fail", "note": "画面观察" }',
    '  ],',
    '  "rework_suggestions": ["若不通过或有瑕疵，给出可直接执行的返工修改建议"]',
    '}',
  ].join("\n");

  const introText = [
    `视频技术信息：分辨率 ${probe.width}x${probe.height}，时长 ${probe.durationSec}s，帧率 ${probe.fps}fps，音轨 ${probe.hasAudio ? probe.audioCodec : "无"}。`,
    brief ? `预期内容与目标：${brief}` : "预期内容与目标：通用商业/演示视频成片验收。",
    `验收清单：\n${checklistText}`,
    `以下按时间顺序附带 ${frames.length} 张抽帧画面：`,
  ].join("\n\n");

  const userContent = [{ type: "text", text: introText }];
  for (const frame of frames) {
    const b64 = fs.readFileSync(frame.path).toString("base64");
    userContent.push({
      type: "text",
      text: `第 ${frame.index} 帧（时间点 ${frame.timestampSec}s）：`,
    });
    userContent.push({
      type: "image_url",
      image_url: {
        url: `data:image/jpeg;base64,${b64}`,
        detail: "low",
      },
    });
  }

  const resp = await fetchImpl(url, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${config.vlm.apiKey}`,
    },
    body: JSON.stringify({
      model: chosenModel,
      temperature: 0.1,
      messages: [
        { role: "system", content: systemPrompt },
        { role: "user", content: userContent },
      ],
    }),
    signal: createAbortSignal(config.httpTimeoutMs || 120_000),
  });

  if (!resp.ok) {
    const errBody = await resp.text().catch(() => "");
    throw new Error(`多模态质检接口返回 HTTP ${resp.status}: ${errBody.slice(0, 260)}`);
  }

  const parsed = await resp.json();
  const rawContent = parsed?.choices?.[0]?.message?.content;
  const textContent =
    typeof rawContent === "string"
      ? rawContent
      : Array.isArray(rawContent)
        ? rawContent.map((p) => p?.text || "").join("\n")
        : "";

  const verdict = extractJsonValue(textContent);
  const score = Math.max(0, Math.min(100, Math.round(Number(verdict.score ?? 0))));
  const passed = Boolean(verdict.passed);
  const summary = String(verdict.summary || "").trim() || (passed ? "视觉质检通过" : "视觉质检未通过");
  const frameFindings = Array.isArray(verdict.frame_findings) ? verdict.frame_findings : [];
  const reworkSuggestions = Array.isArray(verdict.rework_suggestions)
    ? verdict.rework_suggestions.map((s) => String(s).trim()).filter(Boolean)
    : [];

  return {
    passed,
    score,
    summary,
    frameFindings,
    reworkSuggestions,
    model: chosenModel,
    totalTokens: Number(parsed?.usage?.total_tokens || 0),
  };
}
