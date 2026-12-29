import { describe, expect, it } from "vitest";
import { draftFiles, draftKey, draftText, submittedCopy, type DraftRecord } from "./drafts";
import { checkCompleted, linkFor, selectTodos } from "./meetingTodos";

describe("本机草稿", () => {
  it("工作区、类型和话题互相独立", () => {
    const key = draftKey("a:b", "group", JSON.stringify(["g", "x"]));
    expect(key).not.toBe(draftKey("a:b", "private", JSON.stringify(["g", "x"])));
    expect(key).not.toBe(draftKey("a:b", "group", JSON.stringify(["g", "y"])));
    expect(key).not.toBe(draftKey("b", "group", JSON.stringify(["g", "x"])));
  });

  it("已提交副本按版本保存，迟到回执不会用当前输入生成副本", () => {
    const record: DraftRecord = {
      id: "meeting", workspace: "A", title: "内容", revision: "1", updated: 0,
      submitted: false, kind: "meeting", value: {
        content: "初稿", base: "原文", attachments: [{ input: { name: "表格", path: "file" } }],
      },
    };
    const first = submittedCopy(record);
    const second = submittedCopy({ ...record, revision: "2", value: { content: "新稿" } });
    expect(record.submitted).toBe(false);
    expect(first.id).not.toBe(second.id);
    expect(first.id).toBe(submittedCopy(record).id);
    expect(draftText(first)).toBe("初稿");
    expect(draftText(second)).toBe("新稿");
    expect(draftFiles(first)).toEqual(["表格"]);
  });
});

describe("会议待办", () => {
  const source = "---\r\ntitle: test\r\n---\r\n  - [ ] 复核\r\n* [ ] 复核\r\n";
  const first = { text: "复核", line: 2, taskId: "t1", status: "done" };
  const second = { text: "复核", line: 3, taskId: "t2", status: "waiting_review" };
  it("保留 front matter 和 CRLF，区分同名行且只勾选已完成工作", () => {
    const r = checkCompleted(source, [first, second]);
    expect(r.content).toBe(source.replace("- [ ]", "- [x]"));
    expect(r.changed).toBe(1);
    expect(r.skipped).toHaveLength(0);
    expect(checkCompleted(r.content, [first]).changed).toBe(0);
  });
  it("改写、缺失、错行时不回写", () => {
    const r = checkCompleted("- [ ] 复核\n- [ ] 查账", [first, { ...second, status: "done" }]);
    expect(r.changed).toBe(0);
    expect(r.skipped).toHaveLength(2);
    expect(linkFor(second, [first])).toBeUndefined();
    expect(linkFor(first, [first])).toEqual(first);
  });
  it("选区转换沿用原始行号，表头不参与", () => {
    const text = source.replace(/\r/g, "");
    expect(selectTodos(text, [first, second], 0, 5)).toEqual([]);
    expect(selectTodos(text, [first, second], text.indexOf("*"), text.length)).toEqual([second]);
    expect(selectTodos(text, [first, second], 0, 0)).toEqual([first, second]);
  });
});
