import { describe, expect, it } from "vitest";
import { dayRange, displayCost, duration, reportFilter, snapshotName } from "./teamReport";

describe("历史执行汇报", () => {
  it("近七天按本机自然日包含今天，跨闰日时不偏移", () => {
    expect(dayRange(7, new Date(2024, 2, 2, 0, 1))).toEqual({ from: "2024-02-25", to: "2024-03-02" });
    expect(dayRange(1, new Date(2025, 0, 1))).toEqual({ from: "2025-01-01", to: "2025-01-01" });
    expect(dayRange(0)).toEqual({ from: "", to: "" });
  });
  it("将缺失历史归属与所有人筛选分开，名称不引用当前岗位", () => {
    expect(reportFilter("all")).toBeNull();
    expect(reportFilter("unknown")).toBe("");
    expect(reportFilter("a")).toBe("a");
    expect(snapshotName("原岗位", "1")).toBe("原岗位");
    expect(snapshotName(null, "1234567890")).toContain("12345678");
    expect(snapshotName(null, null)).toBe("归属未知");
  });
  it("无流水不按零成本展示，长时执行不按自然日截断", () => {
    expect(displayCost({ entries: 0, tokens: 0, costUsd: 0 })).toBe("—");
    expect(displayCost({ entries: 1, tokens: 0, costUsd: 0 })).toBe("$0.00");
    expect(displayCost({ entries: 2, tokens: 10, costUsd: 0.000125 })).toBe("$0.000125");
    expect(duration(90061)).toBe("25:01:01");
    expect(duration(null)).toBe("—");
  });
});
