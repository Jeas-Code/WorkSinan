import { beforeEach, describe, expect, it } from "vitest";
import {
  clearAllDocCaches,
  getCachedDocContent,
  getCachedWorkspaceAsset,
  getDocTabCache,
  invalidateDocCache,
  normalizeAssetMarkdown,
  patchDocTabView,
  removeDocFromCache,
  setCachedDocContent,
  setCachedWorkspaceAsset,
  setDocTabList,
  upsertDocInCache,
} from "./docCache";
import type { DocumentItem } from "./types";

function makeDoc(overrides: Partial<DocumentItem> = {}): DocumentItem {
  return {
    id: "doc-1",
    docType: "knowledge",
    title: "测试文档",
    relPath: "knowledge/test.md",
    tags: "架构,指南",
    summary: "摘要",
    updatedAt: "2026-12-07 14:00:00",
    ...overrides,
  };
}

describe("docCache", () => {
  beforeEach(() => {
    clearAllDocCaches();
  });

  it("按 docType 独立缓存列表、视图状态与精准失效", () => {
    const kDoc = makeDoc({ id: "k1", docType: "knowledge", relPath: "knowledge/a.md" });
    const mDoc = makeDoc({ id: "m1", docType: "meeting", relPath: "meetings/m1.md" });

    setDocTabList("knowledge", [kDoc]);
    setDocTabList("meeting", [mDoc]);
    patchDocTabView("knowledge", { selectedRelPath: "knowledge/a.md", scrollTop: 320 });

    expect(getDocTabCache("knowledge").loaded).toBe(true);
    expect(getDocTabCache("knowledge").stale).toBe(false);
    expect(getDocTabCache("knowledge").scrollTop).toBe(320);

    invalidateDocCache("meeting");
    expect(getDocTabCache("meeting").stale).toBe(true);
    expect(getDocTabCache("knowledge").stale).toBe(false);
  });

  it("正文缓存会随 updatedAt 变更自动失效，保存/删除同步更新", () => {
    const doc = makeDoc({ relPath: "knowledge/spec.md", updatedAt: "2026-12-07 10:00:00" });
    setDocTabList("knowledge", [doc]);
    setCachedDocContent(doc.relPath, "# v1", doc.updatedAt);

    expect(getCachedDocContent(doc.relPath, "2026-12-07 10:00:00")).toBe("# v1");
    expect(getCachedDocContent(doc.relPath, "2026-12-07 10:05:00")).toBeNull();

    const updated = { ...doc, updatedAt: "2026-12-07 10:05:00" };
    upsertDocInCache("knowledge", updated, "# v2");
    expect(getCachedDocContent(doc.relPath, "2026-12-07 10:05:00")).toBe("# v2");

    removeDocFromCache("knowledge", doc.relPath);
    expect(getDocTabCache("knowledge").docs).toHaveLength(0);
    expect(getCachedDocContent(doc.relPath)).toBeNull();
  });

  it("缓存工作区图片资源信息避免重复 IPC", () => {
    setCachedWorkspaceAsset("assets/knowledge/截图 1.png", {
      relPath: "assets/knowledge/截图 1.png",
      absPath: "/tmp/截图 1.png",
      name: "截图 1.png",
      kind: "image",
      mime: "image/png",
      size: 1024,
      dataUrl: "data:image/png;base64,AAA",
    });
    expect(getCachedWorkspaceAsset("assets/knowledge/截图 1.png")?.dataUrl).toBe(
      "data:image/png;base64,AAA",
    );
  });
});

describe("normalizeAssetMarkdown", () => {
  it("为含空格和括号的旧版 worksinan-asset 链接自动补齐尖括号且不破坏代码块", () => {
    const input = [
      "![设计图](worksinan-asset://assets/knowledge/架构图 2026 (1).png)",
      "[打开视频](worksinan-asset://assets/meetings/周会 录屏.mp4)",
      "![已规范](<worksinan-asset://assets/knowledge/ok.png>)",
      "```md",
      "![示例代码](worksinan-asset://assets/knowledge/demo 1.png)",
      "```",
    ].join("\n");

    const output = normalizeAssetMarkdown(input);
    expect(output).toContain(
      "![设计图](<worksinan-asset://assets/knowledge/架构图 2026 (1).png>)",
    );
    expect(output).toContain(
      "[打开视频](<worksinan-asset://assets/meetings/周会 录屏.mp4>)",
    );
    expect(output).toContain("![已规范](<worksinan-asset://assets/knowledge/ok.png>)");
    expect(output).toContain("![示例代码](worksinan-asset://assets/knowledge/demo 1.png)");
  });
});
