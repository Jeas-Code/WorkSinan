import { describe, expect, it } from "vitest";
import { cn, errText, parseTags, stripFrontmatter, formatUsd, formatNumber } from "./utils";

describe("utils", () => {
  it("cn 过滤空值并拼接", () => {
    expect(cn("a", false, null, undefined, "b")).toBe("a b");
    expect(cn()).toBe("");
  });

  it("errText 覆盖字符串、Error 与任意对象", () => {
    expect(errText("出错了")).toBe("出错了");
    expect(errText(new Error("boom"))).toBe("boom");
    expect(errText({ detail: "x" })).toBe('{"detail":"x"}');
    // 循环引用不应抛异常
    const loop: Record<string, unknown> = {};
    loop.self = loop;
    expect(typeof errText(loop)).toBe("string");
  });

  it("parseTags 兼容中英文逗号并去空", () => {
    expect(parseTags("a, b，c,,  ")).toEqual(["a", "b", "c"]);
    expect(parseTags("")).toEqual([]);
  });

  it("stripFrontmatter 只剥离开头 YAML 块", () => {
    expect(stripFrontmatter("---\ntitle: x\n---\n\n正文")).toBe("正文");
    // 没有闭合块时原样返回（不能把正文里的三个横线当 frontmatter）
    expect(stripFrontmatter("# 标题\n\n---\n\n正文")).toBe("# 标题\n\n---\n\n正文");
    // 未以 --- 开头时原样返回
    expect(stripFrontmatter("正文\n---\nmore")).toBe("正文\n---\nmore");
  });

  it("金额与数字格式化稳定", () => {
    expect(formatUsd(0.1234)).toBe("$0.1234");
    expect(formatUsd(12.345)).toBe("$12.35");
    expect(formatNumber(1234567)).toBe("1,234,567");
  });
});