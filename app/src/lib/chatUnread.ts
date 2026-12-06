import type { ChatMessage } from "./types";

export const CHAT_UNREAD_STORAGE_KEY = "worksinan.chat.unread.v1";

/** key 为 groupId，value 为未读数字员工回复的 messageId 列表（去重保序） */
export type ChatUnreadMap = Record<string, string[]>;

export interface RecordUnreadContext {
  isViewingChat: boolean;
  activeGroupId: string | null;
}

/**
 * 仅统计数字员工已完成或执行失败的新回复；
 * 用户消息、系统提示、执行中占位（running/streaming）和已中止（cancelled）不计入未读。
 */
export function isTrackableEmployeeReply(msg: ChatMessage): boolean {
  if (msg.senderType !== "employee") return false;
  return msg.status === "done" || msg.status === "failed";
}

export function recordUnreadMessage(
  map: ChatUnreadMap,
  msg: ChatMessage,
  ctx: RecordUnreadContext,
): ChatUnreadMap {
  if (!msg.groupId || !msg.id) return map;

  if (!isTrackableEmployeeReply(msg)) {
    if (msg.status === "cancelled") {
      return removeUnreadMessage(map, msg.groupId, msg.id);
    }
    return map;
  }

  // 用户正在当前群组查看消息，直接视为已读
  if (ctx.isViewingChat && ctx.activeGroupId === msg.groupId) {
    return map;
  }

  const existing = map[msg.groupId];
  if (existing?.includes(msg.id)) {
    return map;
  }

  return {
    ...map,
    [msg.groupId]: existing ? [...existing, msg.id] : [msg.id],
  };
}

export function clearGroupUnread(map: ChatUnreadMap, groupId: string | null): ChatUnreadMap {
  if (!groupId || !(groupId in map)) return map;
  const next = { ...map };
  delete next[groupId];
  return next;
}

export function removeUnreadMessage(
  map: ChatUnreadMap,
  groupId: string,
  messageId: string,
): ChatUnreadMap {
  const existing = map[groupId];
  if (!existing || !existing.includes(messageId)) return map;
  const filtered = existing.filter((id) => id !== messageId);
  const next = { ...map };
  if (filtered.length === 0) {
    delete next[groupId];
  } else {
    next[groupId] = filtered;
  }
  return next;
}

export function pruneDeletedGroups(
  map: ChatUnreadMap,
  validGroupIds: readonly string[],
): ChatUnreadMap {
  const valid = new Set(validGroupIds);
  let changed = false;
  const next: ChatUnreadMap = {};
  for (const [gid, ids] of Object.entries(map)) {
    if (valid.has(gid) && ids.length > 0) {
      next[gid] = ids;
    } else {
      changed = true;
    }
  }
  return changed ? next : map;
}

export function getGroupUnreadCount(map: ChatUnreadMap, groupId: string): number {
  return map[groupId]?.length ?? 0;
}

export function getTotalUnreadCount(map: ChatUnreadMap): number {
  let total = 0;
  for (const ids of Object.values(map)) {
    total += ids.length;
  }
  return total;
}

export function formatUnreadBadge(count: number): string {
  if (count <= 0) return "";
  if (count > 99) return "99+";
  return String(count);
}

export function readUnreadMap(): ChatUnreadMap {
  try {
    const raw = window.localStorage.getItem(CHAT_UNREAD_STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const result: ChatUnreadMap = {};
    for (const [gid, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (!gid || !Array.isArray(value)) continue;
      const deduped = Array.from(
        new Set(value.filter((item): item is string => typeof item === "string" && item.length > 0)),
      );
      if (deduped.length > 0) {
        result[gid] = deduped;
      }
    }
    return result;
  } catch {
    return {};
  }
}

export function saveUnreadMap(map: ChatUnreadMap): void {
  try {
    if (Object.keys(map).length === 0) {
      window.localStorage.removeItem(CHAT_UNREAD_STORAGE_KEY);
    } else {
      window.localStorage.setItem(CHAT_UNREAD_STORAGE_KEY, JSON.stringify(map));
    }
  } catch {
    // 忽略无痕模式或存储配额异常
  }
}
