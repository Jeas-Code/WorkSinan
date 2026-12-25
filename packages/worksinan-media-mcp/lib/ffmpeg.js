import { execFile as nodeExecFile } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { promisify } from "node:util";

const execFileAsync = promisify(nodeExecFile);

const IMAGE_EXTENSIONS = new Set([".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif"]);
const VIDEO_EXTENSIONS = new Set([".mp4", ".mov", ".mkv", ".webm", ".avi", ".m4v"]);

/**
 * 默认子进程执行器（基于 execFile，不经过 shell，避免命令注入）。
 */
export async function defaultExecFile(bin, args, options = {}) {
  return execFileAsync(bin, args, {
    maxBuffer: 20 * 1024 * 1024,
    windowsHide: true,
    ...options,
  });
}

function parseFrameRate(raw) {
  if (!raw || typeof raw !== "string") return 0;
  const trimmed = raw.trim();
  if (trimmed.includes("/")) {
    const [num, den] = trimmed.split("/").map(Number);
    if (Number.isFinite(num) && Number.isFinite(den) && den > 0) {
      return Number((num / den).toFixed(3));
    }
    return 0;
  }
  const parsed = Number(trimmed);
  return Number.isFinite(parsed) ? Number(parsed.toFixed(3)) : 0;
}

/**
 * 检测本机 ffmpeg 与 ffprobe 是否可用。
 */
export async function detectFfmpegTools({
  ffmpegBin = "ffmpeg",
  ffprobeBin = "ffprobe",
  execFileImpl = defaultExecFile,
} = {}) {
  async function checkOne(bin) {
    try {
      const { stdout } = await execFileImpl(bin, ["-version"], { timeout: 10_000 });
      const firstLine = String(stdout || "").split(/\r?\n/)[0]?.trim() || "available";
      return { available: true, bin, version: firstLine };
    } catch (err) {
      return {
        available: false,
        bin,
        error: err?.code === "ENOENT" ? `未在 PATH 中找到 ${bin}` : String(err?.message || err),
      };
    }
  }

  const [ffmpeg, ffprobe] = await Promise.all([checkOne(ffmpegBin), checkOne(ffprobeBin)]);
  return { ffmpeg, ffprobe };
}

/**
 * 使用 ffprobe 提取音视频元信息。
 */
export async function probeMedia(
  filePath,
  { ffprobeBin = "ffprobe", execFileImpl = defaultExecFile } = {},
) {
  if (!filePath || !fs.existsSync(filePath)) {
    throw new Error(`媒体文件不存在: ${filePath}`);
  }
  const stat = fs.statSync(filePath);
  if (!stat.isFile() || stat.size === 0) {
    throw new Error(`媒体文件为空或不是普通文件: ${filePath}`);
  }

  let stdout;
  try {
    const res = await execFileImpl(
      ffprobeBin,
      [
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        filePath,
      ],
      { timeout: 30_000 },
    );
    stdout = res.stdout;
  } catch (err) {
    if (err?.code === "ENOENT") {
      throw new Error(
        `未检测到 ${ffprobeBin}，请先安装 FFmpeg（macOS: brew install ffmpeg；Windows: winget install Gyan.FFmpeg）`,
      );
    }
    throw new Error(`ffprobe 解析失败: ${err?.stderr || err?.message || err}`);
  }

  let parsed;
  try {
    parsed = JSON.parse(String(stdout || "{}"));
  } catch (err) {
    throw new Error(`ffprobe 返回非合法 JSON: ${err.message}`);
  }

  const streams = Array.isArray(parsed.streams) ? parsed.streams : [];
  const format = parsed.format || {};
  const videoStream = streams.find((s) => s.codec_type === "video") || null;
  const audioStream = streams.find((s) => s.codec_type === "audio") || null;

  const durationSec = Number(
    format.duration ?? videoStream?.duration ?? audioStream?.duration ?? 0,
  );
  const bitrate = Number(format.bit_rate ?? 0);

  return {
    path: filePath,
    sizeBytes: stat.size,
    durationSec: Number.isFinite(durationSec) ? Number(durationSec.toFixed(3)) : 0,
    width: videoStream ? Number(videoStream.width || 0) : 0,
    height: videoStream ? Number(videoStream.height || 0) : 0,
    fps: videoStream
      ? parseFrameRate(videoStream.avg_frame_rate || videoStream.r_frame_rate)
      : 0,
    videoCodec: videoStream?.codec_name || null,
    audioCodec: audioStream?.codec_name || null,
    hasVideo: Boolean(videoStream),
    hasAudio: Boolean(audioStream),
    bitrate: Number.isFinite(bitrate) ? bitrate : 0,
  };
}

/**
 * 推断场景素材类型（image 或 video）。
 */
export function inferSceneType(scene) {
  if (scene.type === "image" || scene.type === "video") {
    return scene.type;
  }
  const ext = path.extname(String(scene.path || "")).toLowerCase();
  if (IMAGE_EXTENSIONS.has(ext)) return "image";
  if (VIDEO_EXTENSIONS.has(ext)) return "video";
  throw new Error(`无法根据扩展名推断素材类型（请显式指定 type 为 image 或 video）: ${scene.path}`);
}

/**
 * 转义 concat list 文件路径（ffmpeg concat demuxer 要求单引号转义）。
 */
function escapeConcatPath(filePath) {
  return filePath.replace(/'/g, "'\\''");
}

/**
 * 转义 ffmpeg subtitles filter 路径。
 */
function escapeSubtitleFilterPath(filePath) {
  return filePath
    .replace(/\\/g, "/")
    .replace(/:/g, "\\:")
    .replace(/'/g, "\\'");
}

/**
 * 使用 ffmpeg 将多段静态画面/视频片段 + 配音音轨 + 可选字幕合成为标准 H.264/AAC MP4。
 */
export async function composeVideo(
  {
    scenes,
    audioPath,
    subtitlePath,
    outputPath,
    width = 1280,
    height = 720,
    fps = 30,
    shortest = false,
  },
  {
    ffmpegBin = "ffmpeg",
    ffprobeBin = "ffprobe",
    execFileImpl = defaultExecFile,
  } = {},
) {
  if (!Array.isArray(scenes) || scenes.length === 0) {
    throw new Error("scenes 不能为空，至少需要 1 个图片或视频片段");
  }
  if (!outputPath) {
    throw new Error("缺少 outputPath");
  }

  const targetW = Math.max(160, Math.min(3840, Math.round(Number(width) || 1280)));
  const targetH = Math.max(160, Math.min(2160, Math.round(Number(height) || 720)));
  // H.264 yuv420p 要求宽高为偶数
  const evenW = targetW % 2 === 0 ? targetW : targetW + 1;
  const evenH = targetH % 2 === 0 ? targetH : targetH + 1;
  const targetFps = Math.max(10, Math.min(60, Math.round(Number(fps) || 30)));

  if (audioPath && !fs.existsSync(audioPath)) {
    throw new Error(`音频文件不存在: ${audioPath}`);
  }
  if (subtitlePath && !fs.existsSync(subtitlePath)) {
    throw new Error(`字幕文件不存在: ${subtitlePath}`);
  }

  fs.mkdirSync(path.dirname(outputPath), { recursive: true });
  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), "worksinan-compose-"));

  try {
    const scaleFilter = `scale=${evenW}:${evenH}:force_original_aspect_ratio=decrease,pad=${evenW}:${evenH}:(ow-iw)/2:(oh-ih)/2:color=black,fps=${targetFps},format=yuv420p`;
    const segmentPaths = [];

    for (let i = 0; i < scenes.length; i += 1) {
      const scene = scenes[i];
      if (!scene || !scene.path || !fs.existsSync(scene.path)) {
        throw new Error(`第 ${i + 1} 个分镜素材不存在: ${scene?.path || "(空)"}`);
      }
      const type = inferSceneType(scene);
      const segPath = path.join(tempDir, `seg_${String(i).padStart(3, "0")}.mp4`);

      if (type === "image") {
        const dur = Number(scene.duration_sec ?? scene.durationSec ?? 4);
        if (!Number.isFinite(dur) || dur <= 0 || dur > 600) {
          throw new Error(`第 ${i + 1} 个图片分镜时长非法: ${dur}`);
        }
        await execFileImpl(
          ffmpegBin,
          [
            "-y",
            "-loop",
            "1",
            "-t",
            String(dur),
            "-i",
            scene.path,
            "-vf",
            scaleFilter,
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-an",
            segPath,
          ],
          { timeout: 180_000 },
        );
      } else {
        const args = ["-y"];
        const trimStart = Number(scene.trim_start ?? scene.trimStart);
        const trimEnd = Number(scene.trim_end ?? scene.trimEnd);
        const duration = Number(scene.duration_sec ?? scene.durationSec);
        if (Number.isFinite(trimStart) && trimStart > 0) {
          args.push("-ss", String(trimStart));
        }
        args.push("-i", scene.path);
        if (Number.isFinite(trimEnd) && trimEnd > 0) {
          const clipDur =
            Number.isFinite(trimStart) && trimStart > 0
              ? Math.max(0.1, trimEnd - trimStart)
              : trimEnd;
          args.push("-t", String(clipDur));
        } else if (Number.isFinite(duration) && duration > 0) {
          args.push("-t", String(duration));
        }
        args.push(
          "-vf",
          scaleFilter,
          "-c:v",
          "libx264",
          "-preset",
          "veryfast",
          "-pix_fmt",
          "yuv420p",
          "-an",
          segPath,
        );
        await execFileImpl(ffmpegBin, args, { timeout: 240_000 });
      }
      segmentPaths.push(segPath);
    }

    const concatListPath = path.join(tempDir, "concat.txt");
    const concatContent = segmentPaths
      .map((p) => `file '${escapeConcatPath(p)}'`)
      .join("\n");
    fs.writeFileSync(concatListPath, `${concatContent}\n`, "utf8");

    const finalArgs = ["-y", "-f", "concat", "-safe", "0", "-i", concatListPath];
    if (audioPath) {
      finalArgs.push("-i", audioPath);
    }

    if (subtitlePath) {
      finalArgs.push(
        "-vf",
        `subtitles='${escapeSubtitleFilterPath(subtitlePath)}'`,
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-pix_fmt",
        "yuv420p",
      );
    } else {
      finalArgs.push("-c:v", "copy");
    }

    if (audioPath) {
      finalArgs.push("-c:a", "aac", "-b:a", "192k", "-map", "0:v:0", "-map", "1:a:0");
      if (shortest) {
        finalArgs.push("-shortest");
      }
    } else {
      finalArgs.push("-an");
    }

    finalArgs.push("-movflags", "+faststart", outputPath);
    await execFileImpl(ffmpegBin, finalArgs, { timeout: 300_000 });

    const probe = await probeMedia(outputPath, { ffprobeBin, execFileImpl });
    return {
      outputPath,
      sceneCount: scenes.length,
      hasAudio: probe.hasAudio,
      subtitleBurned: Boolean(subtitlePath),
      probe,
    };
  } catch (err) {
    if (err?.code === "ENOENT") {
      throw new Error(
        `未检测到 ${ffmpegBin}，请先安装 FFmpeg（macOS: brew install ffmpeg；Windows: winget install Gyan.FFmpeg）`,
      );
    }
    throw err;
  } finally {
    fs.rmSync(tempDir, { recursive: true, force: true });
  }
}

/**
 * 计算均匀抽帧时间点（避开 0 秒和尾帧黑屏边界）。
 * @param {number} durationSec
 * @param {number} frameCount
 * @returns {number[]}
 */
export function computeSampleTimestamps(durationSec, frameCount = 6) {
  const count = Math.max(1, Math.min(20, Math.round(Number(frameCount) || 6)));
  if (!Number.isFinite(durationSec) || durationSec <= 0.4) {
    return [0];
  }
  const timestamps = [];
  for (let i = 0; i < count; i += 1) {
    const ratio = (i + 0.5) / count;
    const ts = Number((durationSec * ratio).toFixed(2));
    timestamps.push(Math.max(0, Math.min(durationSec - 0.05, ts)));
  }
  return timestamps;
}

/**
 * 对视频均匀抽帧（JPEG）并返回帧文件列表与视频技术元数据。
 */
export async function extractKeyframes(
  videoPath,
  {
    frameCount = 6,
    framesDir,
    ffmpegBin = "ffmpeg",
    ffprobeBin = "ffprobe",
    execFileImpl = defaultExecFile,
  } = {},
) {
  const probe = await probeMedia(videoPath, { ffprobeBin, execFileImpl });
  if (!probe.hasVideo) {
    throw new Error(`文件不包含有效视频轨道: ${videoPath}`);
  }

  const timestamps = computeSampleTimestamps(probe.durationSec, frameCount);
  const ownedTempDir = !framesDir;
  const outDir = framesDir
    ? path.resolve(framesDir)
    : fs.mkdtempSync(path.join(os.tmpdir(), "worksinan-frames-"));
  fs.mkdirSync(outDir, { recursive: true });

  const frames = [];
  try {
    for (let i = 0; i < timestamps.length; i += 1) {
      const ts = timestamps[i];
      const framePath = path.join(outDir, `frame_${String(i + 1).padStart(2, "0")}.jpg`);
      await execFileImpl(
        ffmpegBin,
        [
          "-y",
          "-ss",
          String(ts),
          "-i",
          videoPath,
          "-frames:v",
          "1",
          "-q:v",
          "3",
          "-vf",
          "scale='min(1280,iw)':-2",
          framePath,
        ],
        { timeout: 60_000 },
      );
      const sizeBytes = fs.existsSync(framePath) ? fs.statSync(framePath).size : 0;
      if (sizeBytes > 0) {
        frames.push({
          index: i + 1,
          timestampSec: ts,
          path: framePath,
          sizeBytes,
        });
      }
    }
  } catch (err) {
    if (ownedTempDir) {
      fs.rmSync(outDir, { recursive: true, force: true });
    }
    if (err?.code === "ENOENT") {
      throw new Error(
        `未检测到 ${ffmpegBin}，请先安装 FFmpeg（macOS: brew install ffmpeg；Windows: winget install Gyan.FFmpeg）`,
      );
    }
    throw err;
  }

  return {
    probe,
    frames,
    framesDir: outDir,
    cleanup() {
      if (ownedTempDir) {
        fs.rmSync(outDir, { recursive: true, force: true });
      }
    },
  };
}
