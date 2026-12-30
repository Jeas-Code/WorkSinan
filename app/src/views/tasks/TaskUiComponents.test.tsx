import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { DigitalEmployee, TaskItem } from "../../lib/types";
import {
  buildPipelineBatches,
  normalizePlaybookDraftSteps,
  normalizePlaybookInputVars,
  parsePlaybookLines,
  summarizeDependencies,
} from "./autonomyHelpers";
import { PipelineBatchCard } from "./PipelineBatchCard";
import { TaskCard } from "./TaskCard";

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

const noopHandlers = {
  onDispatch: vi.fn(),
  onRerun: vi.fn(),
  onAbort: vi.fn(),
  onDelete: vi.fn(),
  onEdit: vi.fn(),
  onReview: vi.fn(),
  onClarify: vi.fn(),
  onCompleteDesktop: vi.fn(),
  onCopyAttachments: vi.fn(),
  onOpenDetail: vi.fn(),
  onOpenOutputDir: vi.fn(),
};

describe("TaskCard 组件渲染", () => {
  it("渲染前置失败阻塞、下游计数、数字员工与 AI 澄清提示", () => {
    const failedUpstream = makeTask({ id: "u1", title: "步骤1 定位", status: "failed" });
    const target = makeTask({
      id: "t2",
      title: "[2/3 实现] 修复金额精度",
      status: "waiting_review",
      dependsOn: ["u1"],
      verifyCmd: "cargo test",
      clarificationQuestion: "是否兼容历史两位小数接口？",
      tags: ["流水线"],
    });
    const employee: DigitalEmployee = {
      id: "emp-jase",
      name: "Jase",
      handle: "Jase",
      role: "AI 开发工程师",
      avatarColor: "indigo",
      bio: "",
      personaPrompt: "",
      skills: [],
      runtimeMode: "cli_agent",
      permissionLevel: "full_local",
      allowedMcpTools: ["*"],
      enabled: true,
      createdAt: "2026-12-06 09:00:00",
      updatedAt: "2026-12-06 09:00:00",
    };

    const depSummary = summarizeDependencies(target, new Map([["u1", failedUpstream]]));
    const html = renderToStaticMarkup(
      createElement(TaskCard, {
        task: target,
        toolName: "Claude Code",
        toolMode: "cli",
        employee,
        depSummary,
        downstreamCount: 2,
        busy: false,
        ...noopHandlers,
      }),
    );

    expect(html).toContain("前置失败阻塞");
    expect(html).toContain("下游 2");
    expect(html).toContain("@Jase");
    expect(html).toContain("验收门禁");
    expect(html).toContain("AI 请求澄清：是否兼容历史两位小数接口？");
    expect(html).toContain("回复并继续");
  });

  it("渲染等待前置进度与前置已就绪徽章", () => {
    const t1 = makeTask({ id: "u1", title: "步骤1", status: "done" });
    const t2 = makeTask({ id: "u2", title: "步骤2", status: "running" });
    const waitingTask = makeTask({ id: "t3", title: "步骤3", dependsOn: ["u1", "u2"] });
    const readyTask = makeTask({ id: "t4", title: "步骤4", dependsOn: ["u1"] });
    const map = new Map([
      ["u1", t1],
      ["u2", t2],
    ]);

    const waitingHtml = renderToStaticMarkup(
      createElement(TaskCard, {
        task: waitingTask,
        toolName: "Codex CLI",
        depSummary: summarizeDependencies(waitingTask, map),
        busy: false,
        ...noopHandlers,
      }),
    );
    expect(waitingHtml).toContain("等待前置 1/2");

    const readyHtml = renderToStaticMarkup(
      createElement(TaskCard, {
        task: readyTask,
        toolName: "Codex CLI",
        depSummary: summarizeDependencies(readyTask, map),
        busy: false,
        ...noopHandlers,
      }),
    );
    expect(readyHtml).toContain("前置已就绪");
  });

  it("已完成与失败任务显示重跑按钮，待办/执行中/阻塞任务不显示", () => {
    const doneHtml = renderToStaticMarkup(
      createElement(TaskCard, {
        task: makeTask({ id: "d1", title: "已完成任务", status: "done" }),
        toolName: "Codex CLI",
        busy: false,
        ...noopHandlers,
      }),
    );
    expect(doneHtml).toContain("重跑");
    expect(doneHtml).not.toContain("立即派发");

    const failedHtml = renderToStaticMarkup(
      createElement(TaskCard, {
        task: makeTask({ id: "f1", title: "失败任务", status: "failed" }),
        toolName: "Codex CLI",
        busy: false,
        ...noopHandlers,
      }),
    );
    expect(failedHtml).toContain("重跑");
    expect(failedHtml).toContain("核对与恢复");

    const todoHtml = renderToStaticMarkup(
      createElement(TaskCard, {
        task: makeTask({ id: "t1", title: "待办任务", status: "todo" }),
        toolName: "Codex CLI",
        busy: false,
        ...noopHandlers,
      }),
    );
    expect(todoHtml).toContain("立即派发");
    expect(todoHtml).not.toContain("重跑");

    const blockedDoneHtml = renderToStaticMarkup(
      createElement(TaskCard, {
        task: makeTask({ id: "b1", title: "已取消任务", status: "done", blocked: "cancelled" }),
        toolName: "Codex CLI",
        busy: false,
        ...noopHandlers,
      }),
    );
    expect(blockedDoneHtml).not.toContain("重跑");
  });
});

describe("PipelineBatchCard 组件渲染", () => {
  it("展示批次主题、完成进度条、步骤链与子任务卡片", () => {
    const s1 = makeTask({
      id: "p1",
      title: "[1/3 定位] 修复对账误差",
      status: "done",
      createdAt: "2026-12-06 10:00:00",
    });
    const s2 = makeTask({
      id: "p2",
      title: "[2/3 实现] 修复对账误差",
      status: "running",
      dependsOn: ["p1"],
      createdAt: "2026-12-06 10:01:00",
    });
    const s3 = makeTask({
      id: "p3",
      title: "[3/3 审查] 修复对账误差",
      status: "todo",
      dependsOn: ["p2"],
      createdAt: "2026-12-06 10:02:00",
    });

    const { batches } = buildPipelineBatches([s3, s1, s2]);
    expect(batches).toHaveLength(1);

    const html = renderToStaticMarkup(
      createElement(PipelineBatchCard, {
        batch: batches[0],
        defaultExpanded: true,
        onDistillBatch: vi.fn(),
        renderTask: (task) => createElement("div", { "data-task": task.id }, task.title),
      }),
    );

    expect(html).toContain("修复对账误差");
    expect(html).toContain("执行中");
    expect(html).toContain("提炼 SOP");
    expect(html).toContain("已完成 1 / 3 步");
    expect(html).toContain("33%");
    expect(html).toContain("1/3 定位");
    expect(html).toContain("2/3 实现");
    expect(html).toContain("3/3 审查");
    expect(html).toContain('data-task="p1"');
    expect(html).toContain('data-task="p2"');
    expect(html).toContain('data-task="p3"');
  });
});

describe("SOP Playbook 规范化辅助函数", () => {
  it("清洗步骤级验收清单与反例库，并规范化输入变量", () => {
    expect(parsePlaybookLines("- 检查边界条件\n* 运行单测\n\n• 同步文档")).toEqual([
      "检查边界条件",
      "运行单测",
      "同步文档",
    ]);

    const steps = normalizePlaybookDraftSteps([
      {
        title: " 1. 定位问题 ",
        role: " 架构师 ",
        promptTemplate: "排查 {topic} 在 {module} 的根因",
        autoApprove: true,
        verifyCmd: " cargo test ",
        assignedTool: "claude",
        employeeId: "",
        checklistText: "- 复现最小用例\n- 记录根因",
        antiPatternsText: "- 不要盲目改公共签名",
      },
      {
        title: "   ",
        role: "",
        promptTemplate: "",
        autoApprove: false,
        verifyCmd: "",
        assignedTool: "",
        employeeId: "",
      },
    ]);

    expect(steps).toHaveLength(1);
    expect(steps[0].checklist).toEqual(["复现最小用例", "记录根因"]);
    expect(steps[0].antiPatterns).toEqual(["不要盲目改公共签名"]);

    const vars = normalizePlaybookInputVars([
      { key: " target_module! ", label: "目标模块", defaultValue: " api ", required: true },
      { key: "target_module", label: "重复项", defaultValue: null, required: false },
      { key: "   ", label: "空key", defaultValue: null, required: false },
    ]);
    expect(vars).toEqual([
      { key: "target_module", label: "目标模块", defaultValue: "api", required: true },
    ]);
  });
});
