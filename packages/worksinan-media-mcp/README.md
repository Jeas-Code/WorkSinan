# `@jeas-code/worksinan-media-mcp`

面向 WorkSinan 视频生产场景的**按需挂载多模态媒体工具链 MCP Server** 与 **`verify_cmd` 抽帧验收门禁**（零外部 npm 依赖，Node.js >= 18）。

封装完整闭环：
1. **语音合成（TTS）**：OpenAI 兼容 `/audio/speech`；
2. **画面 / 视频生成**：OpenAI 兼容 `/images/generations` + 可插拔 HTTP 视频生成 API 适配器（兼容同步直出与异步任务轮询）；
3. **成片合成**：本机 `ffmpeg` 多分镜（图片/视频混排）+ 配音 + SRT 字幕烧录合成标准 H.264/AAC MP4；
4. **多模态模型抽帧质检**：`ffprobe` 技术校验 + `ffmpeg` 均匀抽帧 + OpenAI 兼容多模态大模型（VLM）逐帧打分评审，既可作为 MCP 工具按需调用，也可直接作为 WorkSinan 任务的 `verify_cmd` 门禁触发自动验收或自愈返工。

## 前置依赖

- Node.js >= 18
- 本机安装 `ffmpeg` 与 `ffprobe`：
  - macOS：`brew install ffmpeg`
  - Windows：`winget install Gyan.FFmpeg`

## 1. 在 WorkSinan 中按需挂载（`config/tools.yaml`）

在工作区 `config/tools.yaml` 的 `external_mcp_servers` 中加入以下配置，然后在「系统设置 → MCP 与接入」点击 **重载外部 MCP**：

```yaml
external_mcp_servers:
  media:
    enabled: true
    transport: "stdio"
    command: "node"
    args: ["/绝对路径/WorkSinan/packages/worksinan-media-mcp/server.js"]
    env:
      # 通用 OpenAI 兼容端点与密钥（留空时会自动尝试回退读取 WorkSinan 的 config/cloud_llm.json）
      MEDIA_API_BASE_URL: "${MEDIA_API_BASE_URL}"
      MEDIA_API_KEY: "${MEDIA_API_KEY}"
      MEDIA_TTS_MODEL: "tts-1"
      MEDIA_TTS_VOICE: "alloy"
      MEDIA_IMAGE_MODEL: "gpt-image-1"
      MEDIA_VLM_MODEL: "gpt-4o-mini"
      # 可选：接入文生视频 / 图生视频 API 适配器
      # MEDIA_VIDEO_API_URL: "${MEDIA_VIDEO_API_URL}"
      # MEDIA_VIDEO_STATUS_URL: "${MEDIA_VIDEO_STATUS_URL}"
      # MEDIA_VIDEO_MODEL: "video-1"
    timeout_seconds: 180
    readonly_safe: false
```

连接成功后，数字员工与本地 CLI 将自动获得以下 6 个工具：

| 聚合工具名 | 用途 |
| --- | --- |
| `ext__media__media_health_check` | 检查 `ffmpeg`/`ffprobe` 及各媒体 API 配置状态（密钥脱敏） |
| `ext__media__synthesize_speech` | 口播文案转音频（`/audio/speech`） |
| `ext__media__generate_image` | 生成分镜画面或封面图（`/images/generations`） |
| `ext__media__generate_video_clip` | 调用外部视频生成 API 适配器（同步 / 异步轮询） |
| `ext__media__compose_video` | 使用 `ffmpeg` 将多段画面/视频 + 配音 + 字幕合成为 MP4 |
| `ext__media__inspect_video_frames` | `ffprobe` 技术校验 + `ffmpeg` 均匀抽帧 + VLM 视觉质检与报告输出 |

## 2. 接入任务验收门禁（`verify_cmd`）

在 WorkSinan 创建视频生产任务或 Playbook 模板时，将 `verify_cmd` 设为：

```bash
node "/绝对路径/WorkSinan/packages/worksinan-media-mcp/verify-video.js" --dir . --min-score 75 --require-audio --brief "30 秒产品演示视频，包含开场标题、核心功能画面与清晰中文字幕"
```

- 门禁会自动查找产物目录下最新生成的 `.mp4/.mov/.mkv/.webm`，执行 `ffprobe` 技术检查、`ffmpeg` 均匀抽帧与 VLM 视觉打分，并在同目录生成 `video-qa-report.md`；
- **通过（退出码 0）**：WorkSinan 自动放行进入「已完成（auto_approve）」或「待审核」；
- **未通过（退出码 1）**：stderr 输出结构化返工建议，WorkSinan 自动记录失败原因并在配置了 `max_retries > 0` 时触发自愈重跑。

## 环境变量说明

| 变量名 | 说明 | 默认值 |
| --- | --- | --- |
| `MEDIA_API_BASE_URL` / `OPENAI_BASE_URL` | 通用 OpenAI 兼容服务地址 | `cloud_llm.json` 或 `https://api.openai.com/v1` |
| `MEDIA_API_KEY` / `OPENAI_API_KEY` | 通用访问密钥 | `cloud_llm.json` |
| `MEDIA_TTS_BASE_URL` / `MEDIA_TTS_API_KEY` / `MEDIA_TTS_MODEL` / `MEDIA_TTS_VOICE` | 语音合成专用覆盖配置 | 回退通用配置 / `tts-1` / `alloy` |
| `MEDIA_IMAGE_BASE_URL` / `MEDIA_IMAGE_API_KEY` / `MEDIA_IMAGE_MODEL` | 图像生成专用覆盖配置 | 回退通用配置 / `gpt-image-1` |
| `MEDIA_VIDEO_API_URL` / `MEDIA_VIDEO_STATUS_URL` / `MEDIA_VIDEO_API_KEY` / `MEDIA_VIDEO_MODEL` | 外部视频生成 API 适配器配置（`STATUS_URL` 支持 `{task_id}` 占位符） | 未启用（可选） |
| `MEDIA_VLM_BASE_URL` / `MEDIA_VLM_API_KEY` / `MEDIA_VLM_MODEL` | 多模态抽帧质检模型配置 | 回退通用配置 / `gpt-4o-mini` |
| `FFMPEG_BIN` / `FFPROBE_BIN` | 自定义 `ffmpeg`/`ffprobe` 可执行文件路径 | `ffmpeg` / `ffprobe` |
| `WORKSINAN_WORKSPACE_ROOT` | WorkSinan 工作区根目录（用于回退读取 `config/cloud_llm.json`） | `~/WorkSinan` |

## 运行单元测试

```bash
npm test
```
