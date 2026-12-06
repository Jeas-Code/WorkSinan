import { describe, expect, it } from "vitest";
import type { TaskItem } from "../../lib/types";
import {
  buildPipelineBatches,
  countDownstreamDependents,
  extractPipelineTopic,
  normalizePlaybookDraftSteps,
  reorderPlaybookSteps,
  summarizeDependencies,
} from "./autonomyHelpers";

function makeTask(overrides: Partial<TaskItem> & { id: string; title: string }): TaskItem {
  return {
    description: "",
    status: "todo",
    autoRun: false,
    contextDocIds: [],
    attachments: [],
    tags: [],
    progress: 0,
    createdAt: "2026-12-06 10:00:00",
    updatedAt: "2026-12-06 10:00:00",
    ...overrides,
  };
}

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

describe("buildPipelineBatches 与下游统计", () => {
  it("按依赖连通分量自动聚合批次并按上游到下游拓扑排序", () => {
    const t1 = makeTask({
      id: "p1",
      title: "[1/3 定位] 修复发票精度",
      status: "done",
      createdAt: "2026-12-06 09:00:00",
      updatedAt: "2026-12-06 09:10:00",
    });
    const t2 = makeTask({
      id: "p2",
      title: "[2/3 实现] 修复发票精度",
      status: "running",
      dependsOn: ["p1"],
      createdAt: "2026-12-06 09:01:00",
      updatedAt: "2026-12-06 09:20:00",
    });
    const t3 = makeTask({
      id: "p3",
      title: "[3/3 审查] 修复发票精度",
      status: "todo",
      dependsOn: ["p2"],
      createdAt: "2026-12-06 09:02:00",
      updatedAt: "2026-12-06 09:20:00",
    });
    const solo = makeTask({
      id: "solo-1",
      title: "独立待办",
      status: "todo",
    });

    // 乱序传入也能正确拓扑排序
    const { batches, standalone } = buildPipelineBatches([t3, solo, t1, t2]);
    expect(standalone.map((t) => t.id)).toEqual(["solo-1"]);
    expect(batches).toHaveLength(1);
    expect(batches[0].title).toBe("修复发票精度");
    expect(batches[0].tasks.map((t) => t.id)).toEqual(["p1", "p2", "p3"]);
    expect(batches[0].doneCount).toBe(1);
    expect(batches[0].progressPercent).toBe(33);
    expect(batches[0].overallStatus).toBe("running");

    const downstream = countDownstreamDependents([t1, t2, t3, solo]);
    expect(downstream.get("p1")).toBe(1);
    expect(downstream.get("p2")).toBe(1);
    expect(downstream.get("p3")).toBeUndefined();
    expect(extractPipelineTopic("[1/2 调研大纲] 竞品分析")).toBe("竞品分析");
  });
});
