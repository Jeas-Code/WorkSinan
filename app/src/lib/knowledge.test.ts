import { describe, expect, it } from "vitest";
import { matches, canApprove, type Row } from "./knowledge";
describe("知识库核查", () => {
  const doc: Row = {
    doc: "a",
    title: "月报",
    project: "甲组",
    status: "conflict",
    path: "a",
    source: "Sales.xlsx",
    authority: false,
    pending: 2,
    folder: null,
    version: 2,
    fault: "未读全",
  };
  it("按状态、来源、项目和读取异常交叉过滤", () => {
    expect(matches(doc, "conflict", "sales")).toBe(true);
    expect(matches(doc, "fault", "甲组")).toBe(true);
    expect(matches(doc, "confirmed", "月报")).toBe(false);
    expect(matches({ ...doc, fault: "" }, "fault", "")).toBe(false);
  });
  it("必须逐次选定跟进方式并说明所有限制", () => {
    const fields = ["缺合同", "收入未核", "仅内部"],
      files = { "月报.md": "摘要" };
    expect(canApprove("", fields, files)).toBe(false);
    for (const choice of ["wait", "finish"]) {
      expect(canApprove(choice, fields, files)).toBe(true);
      expect(canApprove(choice, fields, {})).toBe(false);
      expect(canApprove(choice, [...fields.slice(0, 2), " "], files)).toBe(
        false,
      );
    }
  });
});
