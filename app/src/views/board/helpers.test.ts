import { describe, expect, it } from "vitest";
import {
  formatCompactTokens,
  formatDuration,
  formatPercent,
  resolveDateRange,
  sortBoardTasks,
  workDirShortName,
} from "./helpers";
import type { TaskBoardTaskRow } from "../../lib/types";

describe("board helpers", () => {
  it("formats durations cleanly across seconds, minutes, hours, and days", () => {
    expect(formatDuration(0)).toBe("0秒");
    expect(formatDuration(null)).toBe("0秒");
    expect(formatDuration(45)).toBe("45秒");
    expect(formatDuration(120)).toBe("2分");
    expect(formatDuration(155)).toBe("2分 35秒");
    expect(formatDuration(3600)).toBe("1小时");
    expect(formatDuration(5400)).toBe("1小时 30分");
    expect(formatDuration(90000)).toBe("1天 1小时");
  });

  it("formats percentages and compact tokens", () => {
    expect(formatPercent(0)).toBe("0%");
    expect(formatPercent(0.5)).toBe("50%");
    expect(formatPercent(0.6666)).toBe("66.7%");
    expect(formatPercent(1)).toBe("100%");
    expect(formatCompactTokens(850)).toBe("850");
    expect(formatCompactTokens(12500)).toBe("12.5K");
    expect(formatCompactTokens(2_450_000)).toBe("2.45M");
  });

  it("resolves date range presets deterministically", () => {
    const anchor = new Date(2026, 11, 5); // 2026-12-05
    expect(resolveDateRange("all", anchor)).toEqual({ dateFrom: null, dateTo: null });
    expect(resolveDateRange("7d", anchor)).toEqual({
      dateFrom: "2026-11-29",
      dateTo: "2026-12-05",
    });
    expect(resolveDateRange("month", anchor)).toEqual({
      dateFrom: "2026-12-01",
      dateTo: "2026-12-05",
    });
  });

  it("sorts board tasks by execution duration and extracts short work_dir names", () => {
    const base: TaskBoardTaskRow = {
      id: "a",
      title: "A",
      status: "done",
      priority: 0,
      toolName: "Codex CLI",
      tags: [],
      autoRun: false,
      retryCount: 0,
      runCount: 1,
      execSeconds: 100,
      leadSeconds: 500,
      totalTokens: 100,
      costUsd: 0.1,
      createdAt: "2026-12-01 10:00:00",
      updatedAt: "2026-12-01 10:10:00",
    };
    const rows: TaskBoardTaskRow[] = [
      base,
      { ...base, id: "b", execSeconds: 320, createdAt: "2026-12-02 10:00:00" },
      { ...base, id: "c", execSeconds: 40, createdAt: "2026-12-03 10:00:00" },
    ];
    expect(sortBoardTasks(rows, "execSeconds", false).map((r) => r.id)).toEqual([
      "b",
      "a",
      "c",
    ]);
    expect(sortBoardTasks(rows, "execSeconds", true).map((r) => r.id)).toEqual([
      "c",
      "a",
      "b",
    ]);
    expect(workDirShortName("/Users/mac/proj/WorkSinan/")).toBe("WorkSinan");
    expect(workDirShortName("C:\\Code\\ERP")).toBe("ERP");
    expect(workDirShortName(null)).toBe("未指定目录");
  });
});
