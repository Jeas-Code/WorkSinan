import { describe, expect, it } from "vitest";
import { favoriteKey, forwardTargets, isComposingMessage, matchMessage, mayConfirmForward, quoteMessage, sameConversation } from "./chatTopicScope";

describe("跨项目转发授权", () => {
  it("只列出用户所选群中其他项目的活跃话题", () => {
    const ok = { groupId: "g", projectId: "b", archived: false };
    const all = [ok, { ...ok, groupId: "h" }, { ...ok, projectId: "a" }, { ...ok, archived: true }];
    expect(forwardTargets(all, "g", "a")).toEqual([ok]);
  });
  it("没有预览、未授权或正在提交时不能确认", () => {
    expect(mayConfirmForward(true, undefined, false)).toBe(false);
    expect(mayConfirmForward(false, "preview", false)).toBe(false);
    expect(mayConfirmForward(true, "preview", true)).toBe(false);
    expect(mayConfirmForward(true, "preview", false)).toBe(true);
  });
});

describe("话题内检索与引用", () => {
  it("按工作区、群、话题分别存储收藏", () => {
    const keys = [["A","g",null],["A","g","t"],["B","g","t"],["A","h","t"]]
      .map(([workspace, group, topic]) => favoriteKey(workspace!, group, topic));
    expect(new Set(keys).size).toBe(4);
  });
  it("仅将引用中的唤醒符替换为全角", () => {
    const quote = quoteMessage("@Jase", "@all\n请 @晓诗 复核");
    expect(quote).not.toContain("@");
    expect(quote).toContain("＠晓诗");
    expect((quote + "@员工").match(/@/g)).toHaveLength(1);
  });
  it("搜索正文、发言者及任务号，忽略大小写", () => {
    const m = {content: "本周计划", linkedTaskIds: ["ABC-123"]};
    for (const q of ["本周", "jase", " abc-123 "]) expect(matchMessage(m, "Jase", q)).toBe(true);
    expect(matchMessage(m, "Jase", "无关话题")).toBe(false);
  });
});

describe("群聊话题范围", () => {
  it("旧消息只进入原群的公共讨论", () => {
    expect(sameConversation({ groupId: "g" }, "g", null)).toBe(true);
    expect(sameConversation({ groupId: "g" }, "g", "a")).toBe(false);
    expect(sameConversation({ groupId: "g" }, "other", null)).toBe(false);
  });

  it("同群不同话题及公共讨论不接收当前话题的迟到消息", () => {
    const msg = { groupId: "g", topicId: "a" };
    expect(sameConversation(msg, "g", "a")).toBe(true);
    expect(sameConversation(msg, "g", "b")).toBe(false);
    expect(sameConversation(msg, "g", null)).toBe(false);
    expect(sameConversation(msg, "other", "a")).toBe(false);
  });

  it("中文选词按回车不发送，普通回车可发送", () => {
    const event = (isComposing: boolean, keyCode: number) => ({ nativeEvent: { isComposing }, keyCode });
    expect(isComposingMessage(event(true, 13))).toBe(true);
    expect(isComposingMessage(event(false, 229))).toBe(true);
    expect(isComposingMessage(event(false, 13))).toBe(false);
  });
});
