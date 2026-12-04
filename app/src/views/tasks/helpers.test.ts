import { describe, expect, it } from "vitest";
import type { TaskItem, TagInfo } from "../../lib/types";
import {
  baseName,
  formatDayLabel,
  formatSize,
  groupTasks,
  progressStage,
  runDuration,
  tagColorClass,
  workDirLabel,
} from "./helpers";

function makeTask(overrides: Partial<TaskItem> = {}): TaskItem {
  return {
    id: overrides.id ?? "t-1",
    title: overrides.title ?? "测试任务",
    description: "",
    status: "todo",
    assignedTool: "codex_cli",
    autoRun: false,
    contextDocIds: [],
    attachments: [],
    workDir: null,
    tags: [],
    outputDir: null,
    progress: 0,
    reviewNote: null,
    reviewedAt: null,
    createdAt: "2026-12-05 10:00:00",
    updatedAt: "2026-12-05 10:00:00",
    ...overrides,
  };
}

describe("tasks helpers", () => {
  it("extracts folder label and basename across Windows and POSIX paths", () => {
    expect(workDirLabel("/Users/mac/projects/WorkSinan")).toBe("WorkSinan");
    expect(workDirLabel("C:\\Programs\\WorkSinan\\")).toBe("WorkSinan");
    expect(baseName("/tmp/report/demo.pdf")).toBe("demo.pdf");
    expect(baseName("C:\\Users\\a\\img.png")).toBe("img.png");
  });

  it("formats day labels relative to reference date", () => {
    const now = new Date(2026, 11, 5, 12, 0, 0); // 2026-12-05 (周六)
    expect(formatDayLabel("2026-12-05", now)).toBe("今天 · 12月5日");
    expect(formatDayLabel("2026-12-04", now)).toBe("昨天 · 12月4日");
    expect(formatDayLabel("2026-12-02", now)).toBe("周三 · 12月2日");
    expect(formatDayLabel("2026-11-01", now)).toBe("11月1日");
    expect(formatDayLabel("2025-11-01", now)).toBe("2025年11月1日");
    expect(formatDayLabel("", now)).toBe("未知日期");
  });

  it("returns deterministic tag color class", () => {
    const c1 = tagColorClass("后端");
    const c2 = tagColorClass("后端");
    expect(c1).toBe(c2);
    expect(c1).toContain("ring-");
  });

  it("maps progress stages for CLI and desktop modes", () => {
    expect(progressStage({ status: "waiting_review", progress: 100 }, "cli")).toBe("等待审核");
    expect(progressStage({ status: "running", progress: 10 }, "desktop")).toBe("等待接手");
    expect(progressStage({ status: "running", progress: 50 }, "desktop")).toBe("桌面工具执行中");
    expect(progressStage({ status: "running", progress: 95 }, "desktop")).toBe("收尾中");
    expect(progressStage({ status: "running", progress: 5 }, "cli")).toBe("准备上下文");
    expect(progressStage({ status: "running", progress: 60 }, "cli")).toBe("执行中");
  });

  it("formats byte sizes and run durations", () => {
    expect(formatSize(512)).toBe("512 B");
    expect(formatSize(2048)).toBe("2.0 KB");
    expect(formatSize(3 * 1024 * 1024)).toBe("3.0 MB");

    expect(
      runDuration({
        startedAt: "2026-12-05 10:00:00",
        finishedAt: "2026-12-05 10:00:45",
      }),
    ).toBe("45s");
    expect(
      runDuration({
        startedAt: "2026-12-05 10:00:00",
        finishedAt: "2026-12-05 10:02:15",
      }),
    ).toBe("2m 15s");
    expect(runDuration({ startedAt: null, finishedAt: null })).toBe("—");
  });

  it("groups tasks by date, tag, workdir, and none", () => {
    const now = new Date(2026, 11, 5, 12, 0, 0);
    const t1 = makeTask({
      id: "1",
      createdAt: "2026-12-05 09:00:00",
      tags: ["前端", "紧急"],
      workDir: "/work/repo-a",
    });
    const t2 = makeTask({
      id: "2",
      createdAt: "2026-12-04 09:00:00",
      tags: [],
      workDir: null,
    });
    const t3 = makeTask({
      id: "3",
      createdAt: "2026-12-05 08:00:00",
      tags: ["后端"],
      workDir: "/work/repo-a",
    });

    expect(groupTasks([t1, t2, t3], "none", [], now)).toEqual([]);

    const byDate = groupTasks([t1, t3, t2], "date", [], now);
    expect(byDate.map((g) => g.label)).toEqual(["今天 · 12月5日", "昨天 · 12月4日"]);
    expect(byDate[0].tasks.map((t) => t.id)).toEqual(["1", "3"]);

    const tagOpts: TagInfo[] = [
      { name: "后端", taskCount: 10 },
      { name: "前端", taskCount: 5 },
    ];
    const byTag = groupTasks([t1, t2, t3], "tag", tagOpts, now);
    expect(byTag.map((g) => g.label)).toEqual(["后端", "前端", "未分类"]);

    const byWorkDir = groupTasks([t1, t2, t3], "workdir", [], now);
    expect(byWorkDir.map((g) => g.label)).toEqual(["repo-a", "未指定目录"]);
    expect(byWorkDir[0].tasks.length).toBe(2);
  });
});
