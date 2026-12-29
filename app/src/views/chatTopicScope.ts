import type { ChatMessage, ChatTopic } from "../lib/types";

export function forwardTargets<T extends Pick<ChatTopic, "groupId" | "projectId" | "archived">>(
  topics: T[], group: string, sourceProject: string,
) {
  return topics.filter(t => t.groupId === group && t.projectId !== sourceProject && !t.archived);
}

export function mayConfirmForward(checked: boolean, receipt: string | undefined, busy: boolean) {
  return checked && !!receipt && !busy;
}

export function sameConversation(
  message: Pick<ChatMessage, "groupId" | "topicId">,
  groupId: string | null,
  topicId: string | null,
) {
  return message.groupId === groupId && (message.topicId ?? null) === topicId;
}

export function isComposingMessage(event: { nativeEvent: { isComposing: boolean }; keyCode: number }) {
  return event.nativeEvent.isComposing || event.keyCode === 229;
}

export function favoriteKey(workspace: string, group: string | null, topic: string | null) {
  return "worksinan.chat.favorites." + JSON.stringify([workspace, group, topic]);
}

export function readFavorites(key: string): Set<string> {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    if (Array.isArray(saved)) return new Set(saved.filter(id => typeof id === "string"));
  } catch {
    // 收藏读取失败不影响查看消息。
  }
  return new Set();
}

export function quoteMessage(speaker: string, body: string) {
  const excerpt = body.replace(/\s+/g, " ").trim();
  const text = Array.from(excerpt);
  const clipped = text.slice(0, 200).join("") + (text.length > 200 ? "…" : "");
  // 后端按 ASCII @ 解析唤醒指令，引用中的名字和原话均须转义。
  return ("> " + speaker + "「" + clipped + "」\n\n").replace(/@/g, "＠");
}

export function matchMessage(
  message: Pick<ChatMessage, "content" | "attachments" | "linkedTaskIds">,
  speaker: string, query: string,
) {
  return [speaker, message.content, ...(message.attachments ?? []).map(a => a.name), ...message.linkedTaskIds]
    .join(" ").toLowerCase().includes(query.trim().toLowerCase());
}
