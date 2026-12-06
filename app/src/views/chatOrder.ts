import type { ChatMessage } from "../lib/types";

/**
 * 将群聊消息按「顶层消息（用户指令 / 独立消息）发送顺序 + 对应回复紧随其后」保序排列。
 *
 * 解决多条 @ 指令并发执行时，后发指令先返回导致界面消息交错乱序的问题：
 * - 顶层消息（无 replyToId，或 replyToId 不在当前消息窗口内）保持原有时间顺序；
 * - 指向某条消息的直接回复（replyToId 命中）紧跟在对应父消息下方，并保持彼此相对顺序；
 * - 重新编辑旧消息后新生成的回复也会自动锚定回原消息正下方。
 */
export function orderChatMessages(messages: ChatMessage[]): ChatMessage[] {
  if (messages.length <= 1) return messages;

  const byId = new Set(messages.map((m) => m.id));
  const repliesByParent = new Map<string, ChatMessage[]>();
  const roots: ChatMessage[] = [];

  for (const msg of messages) {
    if (msg.replyToId && msg.replyToId !== msg.id && byId.has(msg.replyToId)) {
      const bucket = repliesByParent.get(msg.replyToId);
      if (bucket) bucket.push(msg);
      else repliesByParent.set(msg.replyToId, [msg]);
    } else {
      roots.push(msg);
    }
  }

  const ordered: ChatMessage[] = [];
  const visited = new Set<string>();

  const appendWithReplies = (node: ChatMessage) => {
    if (visited.has(node.id)) return;
    visited.add(node.id);
    ordered.push(node);
    const children = repliesByParent.get(node.id);
    if (!children) return;
    for (const child of children) {
      appendWithReplies(child);
    }
  };

  for (const root of roots) {
    appendWithReplies(root);
  }

  // 兜底：若存在环状异常 replyToId，按原始顺序补齐避免丢消息
  if (ordered.length < messages.length) {
    for (const msg of messages) {
      if (!visited.has(msg.id)) {
        visited.add(msg.id);
        ordered.push(msg);
      }
    }
  }

  return ordered;
}
