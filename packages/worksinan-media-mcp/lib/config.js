import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/**
 * 拼接 OpenAI 兼容接口地址，避免重复追加路径后缀。
 * @param {string} baseUrl
 * @param {string} suffix
 * @returns {string}
 */
export function endpointUrl(baseUrl, suffix) {
  const trimmed = String(baseUrl || "").trim().replace(/\/+$/, "");
  const cleanSuffix = String(suffix || "").trim().replace(/^\/+/, "");
  if (!trimmed) return "";
  if (trimmed.endsWith(`/${cleanSuffix}`)) {
    return trimmed;
  }
  return `${trimmed}/${cleanSuffix}`;
}

/**
 * 尝试读取 WorkSinan 工作区的 cloud_llm.json 作为默认 OpenAI 兼容回退配置。
 * 仅在对应环境变量未显式设置时作为回退使用。
 * @param {NodeJS.ProcessEnv} env
 * @returns {{ baseUrl: string, apiKey: string, model: string } | null}
 */
export function loadWorkSinanCloudFallback(env = process.env) {
  const workspaceRoot =
    (env.WORKSINAN_WORKSPACE_ROOT || "").trim() ||
    path.join(os.homedir(), "WorkSinan");
  const cloudPath = path.join(workspaceRoot, "config", "cloud_llm.json");
  try {
    if (!fs.existsSync(cloudPath)) return null;
    const raw = fs.readFileSync(cloudPath, "utf8");
    const parsed = JSON.parse(raw);
    const baseUrl = String(parsed.baseUrl || "").trim().replace(/\/+$/, "");
    const apiKey = String(parsed.apiKey || "").trim();
    const model = String(parsed.model || "").trim();
    if (!baseUrl && !apiKey && !model) return null;
    return { baseUrl, apiKey, model };
  } catch {
    return null;
  }
}

function firstNonEmpty(...values) {
  for (const val of values) {
    if (typeof val === "string" && val.trim().length > 0) {
      return val.trim();
    }
  }
  return "";
}

/**
 * 从环境变量（及可选 WorkSinan cloud_llm.json 回退）加载多模态媒体工具链配置。
 * @param {NodeJS.ProcessEnv} env
 * @param {{ disableCloudFallback?: boolean }} [opts]
 */
export function loadMediaConfig(env = process.env, opts = {}) {
  const cloud = opts.disableCloudFallback ? null : loadWorkSinanCloudFallback(env);

  const sharedBaseUrl = firstNonEmpty(
    env.MEDIA_API_BASE_URL,
    env.OPENAI_BASE_URL,
    cloud?.baseUrl,
    "https://api.openai.com/v1",
  ).replace(/\/+$/, "");

  const sharedApiKey = firstNonEmpty(
    env.MEDIA_API_KEY,
    env.OPENAI_API_KEY,
    cloud?.apiKey,
  );

  const ttsBaseUrl = firstNonEmpty(env.MEDIA_TTS_BASE_URL, sharedBaseUrl).replace(/\/+$/, "");
  const ttsApiKey = firstNonEmpty(env.MEDIA_TTS_API_KEY, sharedApiKey);
  const ttsModel = firstNonEmpty(env.MEDIA_TTS_MODEL, "tts-1");
  const ttsVoice = firstNonEmpty(env.MEDIA_TTS_VOICE, "alloy");

  const imageBaseUrl = firstNonEmpty(env.MEDIA_IMAGE_BASE_URL, sharedBaseUrl).replace(/\/+$/, "");
  const imageApiKey = firstNonEmpty(env.MEDIA_IMAGE_API_KEY, sharedApiKey);
  const imageModel = firstNonEmpty(env.MEDIA_IMAGE_MODEL, "gpt-image-1");

  const videoEndpoint = firstNonEmpty(env.MEDIA_VIDEO_API_URL);
  const videoStatusEndpoint = firstNonEmpty(env.MEDIA_VIDEO_STATUS_URL);
  const videoApiKey = firstNonEmpty(env.MEDIA_VIDEO_API_KEY, sharedApiKey);
  const videoModel = firstNonEmpty(env.MEDIA_VIDEO_MODEL, "video-1");
  const videoProvider = firstNonEmpty(env.MEDIA_VIDEO_PROVIDER, "openai_compatible");

  const vlmBaseUrl = firstNonEmpty(
    env.MEDIA_VLM_BASE_URL,
    env.MEDIA_API_BASE_URL,
    env.OPENAI_BASE_URL,
    cloud?.baseUrl,
    "https://api.openai.com/v1",
  ).replace(/\/+$/, "");
  const vlmApiKey = firstNonEmpty(env.MEDIA_VLM_API_KEY, sharedApiKey);
  const vlmModel = firstNonEmpty(env.MEDIA_VLM_MODEL, cloud?.model, "gpt-4o-mini");

  const ffmpegBin = firstNonEmpty(env.FFMPEG_BIN, "ffmpeg");
  const ffprobeBin = firstNonEmpty(env.FFPROBE_BIN, "ffprobe");
  const defaultOutputDir = firstNonEmpty(env.MEDIA_OUTPUT_DIR, process.cwd());

  const timeoutMsRaw = Number(env.MEDIA_HTTP_TIMEOUT_MS);
  const httpTimeoutMs =
    Number.isFinite(timeoutMsRaw) && timeoutMsRaw >= 5000
      ? Math.min(timeoutMsRaw, 600_000)
      : 120_000;

  return {
    tts: {
      baseUrl: ttsBaseUrl,
      apiKey: ttsApiKey,
      model: ttsModel,
      voice: ttsVoice,
    },
    image: {
      baseUrl: imageBaseUrl,
      apiKey: imageApiKey,
      model: imageModel,
    },
    video: {
      provider: videoProvider,
      endpoint: videoEndpoint,
      statusEndpoint: videoStatusEndpoint,
      apiKey: videoApiKey,
      model: videoModel,
    },
    vlm: {
      baseUrl: vlmBaseUrl,
      apiKey: vlmApiKey,
      model: vlmModel,
    },
    ffmpegBin,
    ffprobeBin,
    defaultOutputDir,
    httpTimeoutMs,
    usedCloudFallback: Boolean(cloud && !env.MEDIA_API_KEY && !env.OPENAI_API_KEY),
  };
}

/**
 * 解析并确保输出文件的父目录存在。
 * @param {string | undefined} rawPath
 * @param {string} defaultName
 * @param {string} baseDir
 * @returns {string}
 */
export function resolveOutputPath(rawPath, defaultName, baseDir = process.cwd()) {
  const candidate =
    typeof rawPath === "string" && rawPath.trim().length > 0
      ? rawPath.trim()
      : path.join(baseDir, defaultName);
  const resolved = path.isAbsolute(candidate)
    ? candidate
    : path.resolve(baseDir, candidate);
  fs.mkdirSync(path.dirname(resolved), { recursive: true });
  return resolved;
}

/**
 * 脱敏展示配置摘要（绝不输出明文 API Key）。
 * @param {ReturnType<typeof loadMediaConfig>} cfg
 */
export function summarizeConfigForHealth(cfg) {
  return {
    tts: {
      configured: Boolean(cfg.tts.baseUrl && cfg.tts.apiKey),
      baseUrl: cfg.tts.baseUrl,
      model: cfg.tts.model,
      defaultVoice: cfg.tts.voice,
    },
    image: {
      configured: Boolean(cfg.image.baseUrl && cfg.image.apiKey),
      baseUrl: cfg.image.baseUrl,
      model: cfg.image.model,
    },
    video: {
      configured: Boolean(cfg.video.endpoint && cfg.video.apiKey),
      provider: cfg.video.provider,
      endpoint: cfg.video.endpoint || "(未配置 MEDIA_VIDEO_API_URL，将仅使用生图+ffmpeg 合成)",
      model: cfg.video.model,
    },
    vlm: {
      configured: Boolean(cfg.vlm.baseUrl && cfg.vlm.apiKey),
      baseUrl: cfg.vlm.baseUrl,
      model: cfg.vlm.model,
    },
    usedCloudFallback: cfg.usedCloudFallback,
  };
}
