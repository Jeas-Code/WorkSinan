import { describe, expect, it } from "vitest";
import type { ChatMessage } from "./types";
import {
  clearGroupUnread,
  formatUnreadBadge,
  getGroupUnreadCount,
  getTotalUnreadCount,
  pruneDeletedGroups,
  recordUnreadMessage,
  removeUnreadMessage,
} from "./chatUnread";

function makeMsg(overrides: Partial<ChatMessage>): ChatMessage {
  return {
    id: overrides.id ?? "m1",
    groupId: overrides.groupId ?? "g1",
    senderType: overrides.senderType ?? "employee",
    senderId: overrides.senderId ?? "emp-1",
    content: overrides.content ?? "已完成",
    mentions: [],
    linkedTaskIds: [],
    toolCallsLog: [],
    status: overrides.status ?? "done",
    createdAt: "2026-12-07 00:00:00",
    updatedAt: "2026-12-07 00:00:00",
    ...overrides,
  };
}

describe("chatUnread", () => {
  it("ignores running placeholders, user/system messages, and cancelled replies", () => {
    const ctx = { isViewingChat: false, activeGroupId: null };
    let map = {};
    map = recordUnreadMessage(map, makeMsg({ id: "u1", senderType: "user" }), ctx);
    map = recordUnreadMessage(map, makeMsg({ id: "s1", senderType: "system" }), ctx);
    map = recordUnreadMessage(map, makeMsg({ id: "r1", status: "running" }), ctx);
    map = recordUnreadMessage(map, makeMsg({ id: "r2", status: "streaming" }), ctx);
    map = recordUnreadMessage(map, makeMsg({ id: "c1", status: "cancelled" }), ctx);
    expect(getTotalUnreadCount(map)).toBe(0);
  });

  it("counts done and failed employee replies for non-active groups or when away from chat view", () => {
    let map = {};
    // 正在聊天页查看 g1：g1 不计未读，g2 计未读
    map = recordUnreadMessage(map, makeMsg({ id: "m1", groupId: "g1", status: "done" }), {
      isViewingChat: true,
      activeGroupId: "g1",
    });
    expect(getGroupUnreadCount(map, "g1")).toBe(0);

    map = recordUnreadMessage(map, makeMsg({ id: "m2", groupId: "g2", status: "done" }), {
      isViewingChat: true,
      activeGroupId: "g1",
    });
    map = recordUnreadMessage(map, makeMsg({ id: "m3", groupId: "g2", status: "failed" }), {
      isViewingChat: true,
      activeGroupId: "g1",
    });
    expect(getGroupUnreadCount(map, "g2")).toBe(2);

    // 离开聊天页（如在任务工作台）：即使是之前激活的 g1 也会计未读
    map = recordUnreadMessage(map, makeMsg({ id: "m4", groupId: "g1", status: "done" }), {
      isViewingChat: false,
      activeGroupId: "g1",
    });
    expect(getGroupUnreadCount(map, "g1")).toBe(1);
    expect(getTotalUnreadCount(map)).toBe(3);
  });

  it("deduplicates repeated updates for the same message ID", () => {
    const ctx = { isViewingChat: false, activeGroupId: null };
    let map = {};
    map = recordUnreadMessage(map, makeMsg({ id: "m1", groupId: "g1" }), ctx);
    map = recordUnreadMessage(map, makeMsg({ id: "m1", groupId: "g1", content: "更新后" }), ctx);
    expect(getGroupUnreadCount(map, "g1")).toBe(1);
  });

  it("clears unread on read, message deletion, cancellation, and group pruning", () => {
    const ctx = { isViewingChat: false, activeGroupId: null };
    let map = {};
    map = recordUnreadMessage(map, makeMsg({ id: "m1", groupId: "g1" }), ctx);
    map = recordUnreadMessage(map, makeMsg({ id: "m2", groupId: "g1" }), ctx);
    map = recordUnreadMessage(map, makeMsg({ id: "m3", groupId: "g2" }), ctx);

    map = removeUnreadMessage(map, "g1", "m1");
    expect(getGroupUnreadCount(map, "g1")).toBe(1);

    map = recordUnreadMessage(map, makeMsg({ id: "m2", groupId: "g1", status: "cancelled" }), ctx);
    expect(getGroupUnreadCount(map, "g1")).toBe(0);

    map = recordUnreadMessage(map, makeMsg({ id: "m4", groupId: "g3" }), ctx);
    map = pruneDeletedGroups(map, ["g1", "g2"]);
    expect(getGroupUnreadCount(map, "g3")).toBe(0);
    expect(getGroupUnreadCount(map, "g2")).toBe(1);

    map = clearGroupUnread(map, "g2");
    expect(getTotalUnreadCount(map)).toBe(0);
  });

  it("formats unread badge like WeChat (1..99, 99+)", () => {
    expect(formatUnreadBadge(0)).toBe("");
    expect(formatUnreadBadge(1)).toBe("1");
    expect(formatUnreadBadge(99)).toBe("99");
    expect(formatUnreadBadge(100)).toBe("99+");
  });
});
