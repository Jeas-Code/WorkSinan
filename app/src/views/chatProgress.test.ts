import { describe, expect, it } from "vitest";
import {
  applyChunkToExecutionState,
  formatElapsedTime,
  parseRawChunkFallback,
} from "./chatProgress";

describe("chatProgress", () => {
  it("parses Codex raw JSONL lines into readable Chinese without leaking JSON", () => {
    const start = parseRawChunkFallback('{"type":"turn.started"}');
    expect(start).not.toBeNull();
    expect(start?.phase).toBe("thinking");
    expect(start?.title).not.toContain("{");

    const msg = parseRawChunkFallback(
      '{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"我先读取群聊上下文，确认天气查询需求"}}',
    );
    expect(msg?.kind).toBe("message");
    expect(msg?.title).toContain("我先读取群聊上下文");

    const cmd = parseRawChunkFallback(
      '{"type":"item.started","item":{"id":"item_1","type":"command_execution","command":"pwsh -Command \\"Get-Content CHAT_CONTEXT.md\\""}}',
    );
    expect(cmd?.kind).toBe("command");
    expect(cmd?.status).toBe("running");
    expect(cmd?.title).toContain("读取群聊上下文");
    expect(cmd?.detail).toContain("CHAT_CONTEXT.md");

    const unknown = parseRawChunkFallback('{"type":"unknown.meta","foo":1}');
    expect(unknown).toBeNull();
  });

  it("merges step updates by stepId and advances percent monotonically", () => {
    let state = applyChunkToExecutionState(
      undefined,
      {
        groupId: "g1",
        messageId: "m1",
        line: "已启动 Codex CLI，准备读取群聊上下文…",
        phase: "init",
        kind: "status",
        status: "done",
        stepId: "cli:init",
        progress: 12,
      },
      1000,
    );
    expect(state.percent).toBe(12);
    expect(state.steps).toHaveLength(1);

    state = applyChunkToExecutionState(
      state,
      {
        groupId: "g1",
        messageId: "m1",
        line: "正在读取群聊上下文…",
        phase: "executing",
        kind: "command",
        status: "running",
        stepId: "codex:item_1",
        detail: "Get-Content CHAT_CONTEXT.md",
      },
      2000,
    );
    expect(state.steps).toHaveLength(2);
    expect(state.steps[1].status).toBe("running");
    const midPercent = state.percent;
    expect(midPercent).toBeGreaterThan(12);

    // Same stepId completes in place rather than duplicating
    state = applyChunkToExecutionState(
      state,
      {
        groupId: "g1",
        messageId: "m1",
        line: "已完成：读取群聊上下文",
        phase: "executing",
        kind: "command",
        status: "done",
        stepId: "codex:item_1",
      },
      4500,
    );
    expect(state.steps).toHaveLength(2);
    expect(state.steps[1].status).toBe("done");
    expect(state.steps[1].detail).toBe("Get-Content CHAT_CONTEXT.md");
    expect(state.steps[1].finishedAt).toBe(4500);
    expect(state.percent).toBeGreaterThanOrEqual(midPercent);
  });

  it("formats elapsed timer as MM:SS", () => {
    expect(formatElapsedTime(0)).toBe("00:00");
    expect(formatElapsedTime(9_200)).toBe("00:09");
    expect(formatElapsedTime(75_000)).toBe("01:15");
  });
});
