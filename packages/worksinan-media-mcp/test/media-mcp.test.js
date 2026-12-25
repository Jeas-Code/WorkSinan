import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { Writable } from "node:stream";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  endpointUrl,
  loadMediaConfig,
  summarizeConfigForHealth,
} from "../lib/config.js";
import { composeVideo, computeSampleTimestamps } from "../lib/ffmpeg.js";
import {
  extractJsonValue,
  generateImage,
  generateVideoClip,
  synthesizeSpeech,
} from "../lib/providers.js";
import { evaluateTechnicalChecks, inspectVideo } from "../lib/qa.js";
import { handleJsonRpcMessage, TOOL_DEFINITIONS } from "../server.js";
import { runVideoVerifyCli } from "../verify-video.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SERVER_PATH = path.resolve(__dirname, "..", "server.js");
const LOCAL_SCHEME = ["http", "://"].join("");

function localUrl(port, pathname = "") {
  return `${LOCAL_SCHEME}127.0.0.1:${port}${pathname}`;
}

function createTempDir(prefix = "worksinan-media-test-") {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

function createBufferStream() {
  let content = "";
  const stream = new Writable({
    write(chunk, _enc, cb) {
      content += chunk.toString("utf8");
      cb();
    },
  });
  return {
    stream,
    read: () => content,
  };
}

/**
 * 构造不依赖本机 ffmpeg 二进制的确定性 execFile mock，用于覆盖合成与抽帧全链路。
 */
function createMockFfmpegExec({
  durationSec = 12.5,
  width = 1280,
  height = 720,
  hasAudio = true,
} = {}) {
  const calls = [];
  const execFileImpl = async (bin, args) => {
    calls.push({ bin, args });
    if (args.includes("-version")) {
      return { stdout: `${bin} version 7.1-mock\n`, stderr: "" };
    }
    if (bin.includes("ffprobe")) {
      const streams = [
        {
          codec_type: "video",
          codec_name: "h264",
          width,
          height,
          avg_frame_rate: "30/1",
        },
      ];
      if (hasAudio) {
        streams.push({ codec_type: "audio", codec_name: "aac" });
      }
      return {
        stdout: JSON.stringify({
          format: { duration: String(durationSec), bit_rate: "2400000" },
          streams,
        }),
        stderr: "",
      };
    }
    const outPath = args[args.length - 1];
    if (outPath && !outPath.startsWith("-")) {
      fs.mkdirSync(path.dirname(outPath), { recursive: true });
      fs.writeFileSync(outPath, Buffer.from("MOCK_MEDIA_BYTES_0123456789"));
    }
    return { stdout: "", stderr: "" };
  };
  return { execFileImpl, calls };
}

test("config loads env overrides, cloud_llm fallback, and masks secrets in health summary", () => {
  const tmp = createTempDir();
  try {
    const cfgDir = path.join(tmp, "config");
    fs.mkdirSync(cfgDir, { recursive: true });
    fs.writeFileSync(
      path.join(cfgDir, "cloud_llm.json"),
      JSON.stringify({
        baseUrl: localUrl(19001, "/v1/"),
        apiKey: "sk-cloud-secret",
        model: "gpt-4o-mini",
      }),
    );

    const cfg = loadMediaConfig({
      WORKSINAN_WORKSPACE_ROOT: tmp,
      MEDIA_TTS_MODEL: "tts-1-hd",
    });

    assert.equal(cfg.tts.baseUrl, localUrl(19001, "/v1"));
    assert.equal(cfg.tts.apiKey, "sk-cloud-secret");
    assert.equal(cfg.tts.model, "tts-1-hd");
    assert.equal(cfg.vlm.model, "gpt-4o-mini");
    assert.equal(cfg.usedCloudFallback, true);

    const health = summarizeConfigForHealth(cfg);
    assert.equal(health.tts.configured, true);
    assert.equal(health.video.configured, false);
    assert.ok(!JSON.stringify(health).includes("sk-cloud-secret"));
    assert.equal(
      endpointUrl(localUrl(19002, "/v1/chat/completions/"), "chat/completions"),
      localUrl(19002, "/v1/chat/completions"),
    );
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test("providers: TTS, Image, async Video adapter, composeVideo, and VLM QA work end-to-end", async () => {
  const tmp = createTempDir();
  let pollCount = 0;

  const baseUrl = localUrl(19100, "/v1");
  const fakeDownloadUrl = localUrl(19100, "/downloads/clip.mp4");

  const mockResponse = ({ status = 200, contentType = "application/json", body }) => {
    const buf = Buffer.isBuffer(body)
      ? body
      : Buffer.from(typeof body === "string" ? body : JSON.stringify(body));
    return {
      ok: status >= 200 && status < 300,
      status,
      headers: {
        get: (name) => (name.toLowerCase() === "content-type" ? contentType : null),
      },
      async arrayBuffer() {
        return buf.buffer.slice(buf.byteOffset, buf.byteOffset + buf.byteLength);
      },
      async json() {
        return JSON.parse(buf.toString("utf8"));
      },
      async text() {
        return buf.toString("utf8");
      },
    };
  };

  const fetchImpl = async (url, opts = {}) => {
    const method = (opts.method || "GET").toUpperCase();
    const headers = opts.headers || {};
    const bodyText = typeof opts.body === "string" ? opts.body : "";

    if (url === `${baseUrl}/audio/speech` && method === "POST") {
      const payload = JSON.parse(bodyText);
      assert.equal(payload.model, "tts-1");
      assert.equal(headers.Authorization, "Bearer test-key");
      return mockResponse({ contentType: "audio/mpeg", body: Buffer.from("FAKE_MP3_DATA") });
    }

    if (url === `${baseUrl}/images/generations` && method === "POST") {
      return mockResponse({
        body: { data: [{ b64_json: Buffer.from("FAKE_PNG_DATA").toString("base64") }] },
      });
    }

    if (url === `${baseUrl}/videos` && method === "POST") {
      return mockResponse({ body: { task_id: "vid-job-42", status: "queued" } });
    }

    if (url === `${baseUrl}/videos/vid-job-42` && method === "GET") {
      pollCount += 1;
      if (pollCount < 2) {
        return mockResponse({ body: { task_id: "vid-job-42", status: "processing" } });
      }
      return mockResponse({
        body: { task_id: "vid-job-42", status: "succeeded", video_url: fakeDownloadUrl },
      });
    }

    if (url === fakeDownloadUrl && method === "GET") {
      return mockResponse({ contentType: "video/mp4", body: Buffer.from("FAKE_MP4_STREAM") });
    }

    if (url === `${baseUrl}/chat/completions` && method === "POST") {
      const payload = JSON.parse(bodyText);
      const userParts = payload.messages[1].content;
      const imageParts = userParts.filter((p) => p.type === "image_url");
      assert.ok(imageParts.length >= 2, "VLM 请求应携带多张 base64 抽帧图片");
      return mockResponse({
        body: {
          choices: [
            {
              message: {
                content:
                  '```json\n{"passed":true,"score":88,"summary":"画面清晰、字幕可读","frame_findings":[{"frame_index":1,"timestamp_sec":2.1,"status":"ok","note":"开场标题清晰"}],"rework_suggestions":[]}\n```',
              },
            },
          ],
          usage: { total_tokens: 420 },
        },
      });
    }

    return mockResponse({ status: 404, contentType: "text/plain", body: `not found: ${url}` });
  };

  try {
    const config = loadMediaConfig(
      {
        MEDIA_API_BASE_URL: baseUrl,
        MEDIA_API_KEY: "test-key",
        MEDIA_VIDEO_API_URL: `${baseUrl}/videos`,
      },
      { disableCloudFallback: true },
    );

    const ttsOut = path.join(tmp, "voice.mp3");
    const ttsRes = await synthesizeSpeech({
      text: "欢迎使用司南多模态媒体工具链",
      outputPath: ttsOut,
      config,
      fetchImpl,
    });
    assert.equal(fs.readFileSync(ttsOut, "utf8"), "FAKE_MP3_DATA");
    assert.equal(ttsRes.sizeBytes, 13);

    const imgOut = path.join(tmp, "scene1.png");
    const imgRes = await generateImage({
      prompt: "极简科技风产品发布会主视觉",
      outputPath: imgOut,
      config,
      fetchImpl,
    });
    assert.equal(fs.readFileSync(imgOut, "utf8"), "FAKE_PNG_DATA");
    assert.equal(imgRes.sizeBytes, 13);

    const vidOut = path.join(tmp, "clip1.mp4");
    const vidRes = await generateVideoClip({
      prompt: "缓慢推镜展示产品界面",
      outputPath: vidOut,
      pollIntervalMs: 10,
      maxPollMs: 5000,
      config,
      fetchImpl,
    });
    assert.equal(vidRes.taskId, "vid-job-42");
    assert.equal(fs.readFileSync(vidOut, "utf8"), "FAKE_MP4_STREAM");
    assert.ok(pollCount >= 2);

    const mock = createMockFfmpegExec({ durationSec: 12, hasAudio: true });
    const composedOut = path.join(tmp, "final.mp4");
    const composedRes = await composeVideo(
      {
        scenes: [
          { path: imgOut, duration_sec: 4 },
          { path: vidOut, trim_start: 0, trim_end: 5 },
        ],
        audioPath: ttsOut,
        outputPath: composedOut,
      },
      { execFileImpl: mock.execFileImpl },
    );
    assert.equal(composedRes.sceneCount, 2);
    assert.equal(composedRes.hasAudio, true);
    assert.ok(fs.existsSync(composedOut));

    const reportPath = path.join(tmp, "qa.md");
    const qaRes = await inspectVideo({
      videoPath: composedOut,
      brief: "产品宣传视频",
      frameCount: 3,
      minScore: 75,
      requireAudio: true,
      reportPath,
      config,
      execFileImpl: mock.execFileImpl,
      fetchImpl,
    });

    assert.equal(qaRes.passed, true);
    assert.equal(qaRes.vlm.score, 88);
    assert.equal(qaRes.frames.length, 3);
    assert.ok(fs.existsSync(reportPath));
    assert.ok(fs.readFileSync(reportPath, "utf8").includes("通过 (PASS)"));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test("qa & verify-video CLI gate enforces exit code 0 on pass and 1 on fail", async () => {
  const tmp = createTempDir();
  try {
    const videoFile = path.join(tmp, "final.mp4");
    fs.writeFileSync(videoFile, Buffer.from("MOCK_VIDEO_CONTENT"));

    const mock = createMockFfmpegExec({ durationSec: 10, hasAudio: false });
    const cfg = loadMediaConfig(
      { MEDIA_API_KEY: "k", MEDIA_API_BASE_URL: localUrl(9, "/v1") },
      { disableCloudFallback: true },
    );

    const out1 = createBufferStream();
    const err1 = createBufferStream();
    const code1 = await runVideoVerifyCli(
      ["--dir", tmp, "--require-audio", "--skip-vlm", "--frames", "2"],
      {
        configOverride: cfg,
        execFileImpl: mock.execFileImpl,
        stdout: out1.stream,
        stderr: err1.stream,
      },
    );
    assert.equal(code1, 1);
    assert.ok(err1.read().includes("缺少音频轨道"));

    const out2 = createBufferStream();
    const err2 = createBufferStream();
    const code2 = await runVideoVerifyCli(["--dir", tmp, "--skip-vlm", "--frames", "2"], {
      configOverride: cfg,
      execFileImpl: mock.execFileImpl,
      stdout: out2.stream,
      stderr: err2.stream,
    });
    assert.equal(code2, 0);
    assert.ok(out2.read().includes("验收通过 (PASS)"));
    assert.ok(fs.existsSync(path.join(tmp, "video-qa-report.md")));

    const emptyDir = createTempDir();
    try {
      const err3 = createBufferStream();
      const code3 = await runVideoVerifyCli(["--dir", emptyDir, "--skip-vlm"], {
        configOverride: cfg,
        execFileImpl: mock.execFileImpl,
        stdout: createBufferStream().stream,
        stderr: err3.stream,
      });
      assert.equal(code3, 1);
      assert.ok(err3.read().includes("未找到可验收的视频产物"));
    } finally {
      fs.rmSync(emptyDir, { recursive: true, force: true });
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test("helpers: sample timestamps, technical checks, and JSON extraction", () => {
  const ts = computeSampleTimestamps(10, 4);
  assert.deepEqual(ts, [1.25, 3.75, 6.25, 8.75]);

  const tech = evaluateTechnicalChecks(
    { hasVideo: true, durationSec: 0.2, width: 200, height: 100, hasAudio: false },
    { requireAudio: true, minDurationSec: 1, minWidth: 320, minHeight: 240 },
  );
  assert.equal(tech.passed, false);
  assert.equal(tech.issues.length, 3);

  const extracted = extractJsonValue('结果如下：{"passed": false, "score": 45}');
  assert.equal(extracted.passed, false);
  assert.equal(extracted.score, 45);
});

test("MCP JSON-RPC handler and real stdio server process handshake", async () => {
  const initRes = await handleJsonRpcMessage({
    jsonrpc: "2.0",
    id: 1,
    method: "initialize",
    params: {},
  });
  assert.equal(initRes.result.serverInfo.name, "worksinan-media-mcp");

  const listRes = await handleJsonRpcMessage({
    jsonrpc: "2.0",
    id: 2,
    method: "tools/list",
    params: {},
  });
  assert.equal(listRes.result.tools.length, TOOL_DEFINITIONS.length);

  const child = spawn(process.execPath, [SERVER_PATH], {
    stdio: ["pipe", "pipe", "pipe"],
    env: {
      ...process.env,
      FFMPEG_BIN: "__nonexistent_ffmpeg_for_test__",
      FFPROBE_BIN: "__nonexistent_ffprobe_for_test__",
    },
  });

  const responsesById = new Map();
  let buf = "";
  const ready = new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("stdio MCP 响应超时")), 10000);
    const cleanup = () => {
      clearTimeout(timer);
      child.stdout.off("data", onData);
      child.off("error", onError);
      child.off("exit", onExit);
    };
    const onError = (err) => {
      cleanup();
      reject(err);
    };
    const onExit = (code) => {
      if (responsesById.size < 3) {
        cleanup();
        reject(new Error(`stdio MCP 进程提前退出 (code=${code})`));
      }
    };
    const onData = (chunk) => {
      buf += chunk.toString("utf8");
      const lines = buf.split(/\r?\n/);
      buf = lines.pop() || "";
      for (const line of lines) {
        if (line.trim()) {
          const msg = JSON.parse(line);
          responsesById.set(msg.id, msg);
        }
      }
      if (responsesById.size >= 3) {
        cleanup();
        resolve();
      }
    };
    child.stdout.on("data", onData);
    child.on("error", onError);
    child.on("exit", onExit);
  });

  try {
    child.stdin.write(
      `${JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: {} })}\n`,
    );
    child.stdin.write(
      `${JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized", params: {} })}\n`,
    );
    child.stdin.write(
      `${JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/list", params: {} })}\n`,
    );
    child.stdin.write(
      `${JSON.stringify({
        jsonrpc: "2.0",
        id: 3,
        method: "tools/call",
        params: { name: "media_health_check", arguments: {} },
      })}\n`,
    );

    await ready;
    assert.equal(responsesById.get(1).result.serverInfo.name, "worksinan-media-mcp");
    assert.equal(responsesById.get(2).result.tools.length, 6);
    assert.equal(responsesById.get(3).result.isError, false);
    const healthPayload = JSON.parse(responsesById.get(3).result.content[0].text);
    assert.equal(healthPayload.server.name, "worksinan-media-mcp");
  } finally {
    child.kill();
  }
});
