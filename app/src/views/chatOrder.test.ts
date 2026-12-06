import { describe, expect, it } from "vitest";
import type { ChatMessage } from "../lib/types";
import { orderChatMessages } from "./chatOrder";

function makeMsg(
  id: string,
  senderType: ChatMessage["senderType"],
  replyToId: string | null = null,
): ChatMessage {
  return {
    id,
    groupId: "g1",
    senderType,
    senderId: senderType === "user" ? "user" : "emp-1",
    content: id,
    mentions: [],
    replyToId,
    linkedTaskIds: [],
    toolCallsLog: [],
    attachments: [],
    status: "done",
    createdAt: "2026-12-07 00:00:00",
    updatedAt: "2026-12-07 00:00:00",
  };
}

describe("orderChatMessages", () => {
  it("并行指令乱序返回回复时，仍严格按用户发送顺序锚定展示", () => {
    const input = [
      makeMsg("u1", "user"),
      makeMsg("u2", "user"),
      makeMsg("u3", "user"),
      // 假设任务 2 最先完成、任务 3 其次、任务 1 最后完成
      makeMsg("r2", "employee", "u2"),
      makeMsg("r3", "employee", "u3"),
      makeMsg("r1", "employee", "u1"),
    ];
    const result = orderChatMessages(input).map((m) => m.id);
    expect(result).toEqual(["u1", "r1", "u2", "r2", "u3", "r3"]);
  });

  it("同一条消息触发多员工接力与系统提示时，保持接力内部顺序", () => {
    const input = [
      makeMsg("u1", "user"),
      makeMsg("u2", "user"),
      makeMsg("r2", "employee", "u2"),
      makeMsg("r1-a", "employee", "u1"),
      makeMsg("r1-b", "employee", "u1"),
      makeMsg("sys-1", "system", "u1"),
    ];
    const result = orderChatMessages(input).map((m) => m.id);
    expect(result).toEqual(["u1", "r1-a", "r1-b", "sys-1", "u2", "r2"]);
  });

  it("保留无 replyToId 的独立消息以及分页窗口外的孤立回复", () => {
    const input = [
      makeMsg("orphan-reply", "employee", "older-u0"),
      makeMsg("u1", "user"),
      makeMsg("standalone-sys", "system", null),
      makeMsg("r1", "employee", "u1"),
    ];
    const result = orderChatMessages(input).map((m) => m.id);
    expect(result).toEqual(["orphan-reply", "u1", "r1", "standalone-sys"]);
  });
});
