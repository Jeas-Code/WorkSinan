import { describe, expect, it } from "vitest";
import {
  normalizePlaybookDraftSteps,
  reorderPlaybookSteps,
  summarizeDependencies,
} from "./autonomyHelpers";

describe("summarizeDependencies", () => {
  const baseMap = new Map([
    ["t1", { id: "t1", title: "步骤1 定位", status: "done" as const }],
    ["t2", { id: "t2", title: "步骤2 实现", status: "running" as const }],
    ["t3", { id: "t3", title: "步骤3 单测", status: "failed" as const }],
  ]);

  it("无依赖时返回 none", () => {
    expect(summarizeDependencies({ dependsOn: [] }, baseMap).state).toBe("none");
  });

  it("全部前置完成时返回 ready", () => {
    const res = summarizeDependencies({ dependsOn: ["t1"] }, baseMap);
    expect(res.state).toBe("ready");
    expect(res.doneCount).toBe(1);
    expect(res.total).toBe(1);
  });

  it("存在进行中或未知前置时返回 waiting", () => {
    const res = summarizeDependencies({ dependsOn: ["t1", "t2", "missing-id-123"] }, baseMap);
    expect(res.state).toBe("waiting");
    expect(res.doneCount).toBe(1);
    expect(res.waitingTitles).toEqual(["步骤2 实现", "missing-"]);
  });

  it("存在失败前置时优先返回 blocked_failed", () => {
    const res = summarizeDependencies({ dependsOn: ["t1", "t2", "t3"] }, baseMap);
    expect(res.state).toBe("blocked_failed");
    expect(res.failedTitles).toEqual(["步骤3 单测"]);
  });
});

describe("Playbook 步骤编排辅助函数", () => {
  it("支持上下移动步骤并在越界时保持原样", () => {
    expect(reorderPlaybookSteps(["a", "b", "c"], 1, -1)).toEqual(["b", "a", "c"]);
    expect(reorderPlaybookSteps(["a", "b", "c"], 1, 1)).toEqual(["a", "c", "b"]);
    expect(reorderPlaybookSteps(["a", "b"], 0, -1)).toEqual(["a", "b"]);
    expect(reorderPlaybookSteps(["a", "b"], 1, 1)).toEqual(["a", "b"]);
  });

  it("会过滤空标题步骤并裁剪可选字段", () => {
    const result = normalizePlaybookDraftSteps([
      {
        title: "  方案设计  ",
        role: " 架构 ",
        promptTemplate: " 围绕 {topic} 设计 ",
        autoApprove: true,
        verifyCmd: "   ",
        assignedTool: "claude_cli",
        employeeId: "emp-jase",
      },
      {
        title: "   ",
        role: "无效步骤",
        promptTemplate: "",
        autoApprove: false,
        verifyCmd: "",
        assignedTool: "",
        employeeId: "",
      },
    ]);
    expect(result).toEqual([
      {
        title: "方案设计",
        role: "架构",
        promptTemplate: "围绕 {topic} 设计",
        autoApprove: true,
        verifyCmd: null,
        assignedTool: "claude_cli",
        employeeId: "emp-jase",
      },
    ]);
  });
});
