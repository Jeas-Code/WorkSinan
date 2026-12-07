export type ExecutionPhase = "init" | "thinking" | "executing" | "waiting" | "finishing";

export type ExecutionStepKind =
  | "status"
  | "thinking"
  | "command"
  | "tool"
  | "search"
  | "file"
  | "message"
  | "task"
  | "error";

export type ExecutionStepStatus = "running" | "done" | "error";

export interface ChatChunkEvent {
  groupId: string;
  messageId: string;
  line: string;
  phase?: ExecutionPhase;
  kind?: ExecutionStepKind;
  status?: ExecutionStepStatus;
  stepId?: string;
  detail?: string;
  progress?: number;
}

export interface ExecutionStep {
  id: string;
  phase: ExecutionPhase;
  kind: ExecutionStepKind;
  status: ExecutionStepStatus;
  title: string;
  detail?: string;
  startedAt: number;
  finishedAt?: number;
}

export interface ExecutionProgressState {
  startedAt: number;
  updatedAt: number;
  phase: ExecutionPhase;
  headline: string;
  percent: number;
  steps: ExecutionStep[];
}

export const EXECUTION_STAGES: ReadonlyArray<{
  key: "init" | "thinking" | "executing" | "finishing";
  label: string;
}> = [
  { key: "init", label: "准备" },
  { key: "thinking", label: "分析" },
  { key: "executing", label: "执行" },
  { key: "finishing", label: "生成" },
];

export const PHASE_META: Record<
  ExecutionPhase,
  { label: string; stageIndex: number; basePercent: number }
> = {
  init: { label: "准备上下文", stageIndex: 0, basePercent: 14 },
  thinking: { label: "分析规划", stageIndex: 1, basePercent: 30 },
  executing: { label: "执行操作", stageIndex: 2, basePercent: 52 },
  waiting: { label: "排队等待", stageIndex: 2, basePercent: 44 },
  finishing: { label: "整理回复", stageIndex: 3, basePercent: 90 },
};

const MAX_EXECUTION_STEPS = 40;

function clipLine(text: string, maxChars: number): string {
  const single = text
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean)
    .join(" ");
  if (single.length <= maxChars) return single;
  return `${single.slice(0, maxChars)}…`;
}

function simplifyCommandFallback(raw: string): { intent: string; detail: string } {
  let cmd = raw.trim();
  if (
    (cmd.startsWith('"') && cmd.endsWith('"')) ||
    (cmd.startsWith("'") && cmd.endsWith("'"))
  ) {
    cmd = cmd.slice(1, -1);
  }
  cmd = cmd.replace(/\\"/g, '"').replace(/\\\\/g, "\\");
  const lower = cmd.toLowerCase();
  for (const marker of [" -command ", " -c ", " -lc ", " /c ", " /k "]) {
    const idx = lower.indexOf(marker);
    if (idx !== -1) {
      const inner = cmd.slice(idx + marker.length).trim().replace(/^['"]|['"]$/g, "").trim();
      if (inner) {
        cmd = inner;
        break;
      }
    }
  }
  const detail = clipLine(cmd, 140);
  const lc = detail.toLowerCase();
  let intent: string;
  if (lc.includes("chat_context.md")) intent = "读取群聊上下文";
  else if (lc.includes("reply.md")) intent = "写入最终回复文件";
  else if (
    lc.includes("curl ") ||
    lc.includes("invoke-restmethod") ||
    lc.includes("invoke-webrequest") ||
    lc.includes("http://") ||
    lc.includes("https://")
  ) {
    intent = "发起网络请求获取信息";
  } else if (lc.startsWith("git ") || lc.includes(" git ")) {
    intent = "执行 Git 仓库操作";
  } else if (lc.includes("test") || lc.includes("vitest") || lc.includes("pytest")) {
    intent = "运行自动化测试";
  } else {
    intent = `执行命令：${clipLine(detail, 42)}`;
  }
  return { intent, detail };
}

interface ParsedChunk {
  phase: ExecutionPhase;
  kind: ExecutionStepKind;
  status: ExecutionStepStatus;
  title: string;
  stepId?: string;
  detail?: string;
  progress?: number;
}

/**
 * 兜底解析原始 JSONL 或旧格式纯文本日志，确保即使后端未附带结构化字段，
 * 聊天界面也绝不会暴露 `{"type":"item.completed",...}` 类原始 JSON。
 */
export function parseRawChunkFallback(line: string): ParsedChunk | null {
  const trimmed = line.trim();
  if (!trimmed) return null;

  if (trimmed.startsWith("{")) {
    try {
      const v = JSON.parse(trimmed) as Record<string, unknown>;
      const type = typeof v.type === "string" ? v.type : "";
      if (type === "thread.started") {
        return {
          phase: "init",
          kind: "status",
          status: "done",
          title: "已建立会话环境，准备读取上下文",
          stepId: "codex:thread",
          progress: 15,
        };
      }
      if (type === "turn.started") {
        return {
          phase: "thinking",
          kind: "thinking",
          status: "running",
          title: "正在理解需求并规划执行步骤…",
          stepId: "codex:turn",
          progress: 25,
        };
      }
      if (type === "turn.completed") {
        return {
          phase: "finishing",
          kind: "status",
          status: "done",
          title: "执行步骤已完成，正在整理最终回复…",
          stepId: "codex:turn",
          progress: 92,
        };
      }
      if (type === "item.started" || type === "item.updated" || type === "item.completed") {
        const item = v.item as Record<string, unknown> | undefined;
        if (!item) return null;
        const itemType = typeof item.type === "string" ? item.type : "";
        const itemId = typeof item.id === "string" ? `codex:${item.id}` : undefined;
        const done = type === "item.completed";
        if (itemType === "agent_message" && typeof item.text === "string" && item.text.trim()) {
          return {
            phase: "thinking",
            kind: "message",
            status: done ? "done" : "running",
            title: clipLine(item.text, 96),
            stepId: itemId,
          };
        }
        if (itemType === "command_execution") {
          const rawCmd = typeof item.command === "string" ? item.command : "";
          const { intent, detail } = simplifyCommandFallback(rawCmd);
          const exitCode = typeof item.exit_code === "number" ? item.exit_code : null;
          const failed = done && exitCode !== null && exitCode !== 0;
          return {
            phase: "executing",
            kind: "command",
            status: !done ? "running" : failed ? "error" : "done",
            title: !done
              ? `正在${intent}…`
              : failed
                ? `${intent}失败（退出码 ${exitCode}）`
                : `已完成：${intent}`,
            stepId: itemId,
            detail: detail || undefined,
          };
        }
        if (itemType === "reasoning") {
          const text = typeof item.text === "string" ? clipLine(item.text, 84) : "";
          return {
            phase: "thinking",
            kind: "thinking",
            status: done ? "done" : "running",
            title: text || "正在深度推理分析…",
            stepId: itemId,
          };
        }
        if (itemType === "web_search") {
          const q = typeof item.query === "string" ? clipLine(item.query, 48) : "";
          return {
            phase: "executing",
            kind: "search",
            status: done ? "done" : "running",
            title: q ? `${done ? "已完成" : "正在"}联网检索：「${q}」` : done ? "已完成联网检索" : "正在联网检索…",
            stepId: itemId,
          };
        }
        return null;
      }
      // 其他未知 JSON 直接忽略，避免原始 JSON 刷屏
      return null;
    } catch {
      // 不是合法 JSON，按普通文本处理
    }
  }

  // 解析旧格式后台任务进度文本中的百分比
  const bgMatch = trimmed.match(/进度\s*(\d{1,3})%/);
  if (bgMatch) {
    const pct = Math.min(100, Math.max(0, Number(bgMatch[1])));
    return {
      phase: "executing",
      kind: "task",
      status: pct >= 100 ? "done" : "running",
      title: clipLine(trimmed, 96),
      progress: Math.min(88, Math.round(35 + pct * 0.5)),
    };
  }

  return {
    phase: "executing",
    kind: "status",
    status: "done",
    title: clipLine(trimmed, 100),
  };
}

export function createInitialExecutionState(nowMs = Date.now()): ExecutionProgressState {
  return {
    startedAt: nowMs,
    updatedAt: nowMs,
    phase: "init",
    headline: "正在连接数字员工并准备上下文…",
    percent: 10,
    steps: [],
  };
}

export function applyChunkToExecutionState(
  prev: ExecutionProgressState | undefined,
  chunk: ChatChunkEvent,
  nowMs = Date.now(),
): ExecutionProgressState {
  const base = prev ?? createInitialExecutionState(nowMs);

  let parsed: ParsedChunk | null;
  if (chunk.phase && chunk.kind && chunk.status) {
    parsed = {
      phase: chunk.phase,
      kind: chunk.kind,
      status: chunk.status,
      title: clipLine(chunk.line, 110),
      stepId: chunk.stepId,
      detail: chunk.detail,
      progress: chunk.progress,
    };
  } else {
    parsed = parseRawChunkFallback(chunk.line);
  }

  if (!parsed || !parsed.title) {
    return base;
  }

  const nextSteps = [...base.steps];
  const stepKey = parsed.stepId;
  const existingIdx = stepKey ? nextSteps.findIndex((s) => s.id === stepKey) : -1;

  if (existingIdx !== -1) {
    const existing = nextSteps[existingIdx];
    nextSteps[existingIdx] = {
      ...existing,
      phase: parsed.phase,
      kind: parsed.kind,
      status: parsed.status,
      title: parsed.title,
      detail: parsed.detail ?? existing.detail,
      finishedAt: parsed.status === "running" ? undefined : nowMs,
    };
  } else {
    // 避免连续写入完全相同的无 ID 进度行
    const last = nextSteps[nextSteps.length - 1];
    if (!last || last.title !== parsed.title || last.status !== parsed.status) {
      nextSteps.push({
        id: stepKey ?? `step-${nextSteps.length}-${nowMs}`,
        phase: parsed.phase,
        kind: parsed.kind,
        status: parsed.status,
        title: parsed.title,
        detail: parsed.detail,
        startedAt: nowMs,
        finishedAt: parsed.status === "running" ? undefined : nowMs,
      });
    }
  }

  const trimmedSteps =
    nextSteps.length > MAX_EXECUTION_STEPS
      ? nextSteps.slice(nextSteps.length - MAX_EXECUTION_STEPS)
      : nextSteps;

  const doneCount = trimmedSteps.filter((s) => s.status === "done").length;
  const phaseBase = PHASE_META[parsed.phase].basePercent;
  const stepBoost = Math.min(36, doneCount * 6);
  const heuristicPercent =
    parsed.phase === "finishing"
      ? Math.max(88, Math.min(96, 88 + Math.min(8, doneCount)))
      : Math.min(86, phaseBase + stepBoost);

  const candidatePercent =
    typeof parsed.progress === "number"
      ? Math.max(8, Math.min(96, Math.round(parsed.progress)))
      : heuristicPercent;

  // 进度条保持单调平滑前进，不因后续步骤回跳
  const nextPercent = Math.max(base.percent, candidatePercent);

  return {
    startedAt: base.startedAt,
    updatedAt: nowMs,
    phase: parsed.phase,
    headline: parsed.title,
    percent: nextPercent,
    steps: trimmedSteps,
  };
}

export function formatElapsedTime(elapsedMs: number): string {
  const totalSec = Math.max(0, Math.floor(elapsedMs / 1000));
  const min = Math.floor(totalSec / 60);
  const sec = totalSec % 60;
  return `${String(min).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
}

export function formatStepDuration(step: ExecutionStep, nowMs: number): string | null {
  const end = step.finishedAt ?? (step.status === "running" ? nowMs : undefined);
  if (end === undefined) return null;
  const ms = Math.max(0, end - step.startedAt);
  if (ms < 1000) return "<1s";
  const sec = ms / 1000;
  if (sec < 60) return `${sec.toFixed(sec < 10 ? 1 : 0)}s`;
  const m = Math.floor(sec / 60);
  const s = Math.round(sec % 60);
  return `${m}m${s}s`;
}
