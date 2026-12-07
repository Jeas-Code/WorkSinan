import type { DocumentItem, WorkspaceAssetInfo } from "./types";

export type CachedEditorMode = "split" | "edit" | "preview";
export type CachedDocType = "knowledge" | "meeting";

export interface DocTabCache {
  docs: DocumentItem[];
  loaded: boolean;
  stale: boolean;
  selectedRelPath: string | null;
  mode: CachedEditorMode;
  query: string;
  tagFilter: string;
  scrollTop: number;
}

interface ContentEntry {
  content: string;
  updatedAt: string;
}

const MAX_CONTENT_CACHE = 60;
const MAX_ASSET_CACHE = 80;

function createEmptyTab(): DocTabCache {
  return {
    docs: [],
    loaded: false,
    stale: true,
    selectedRelPath: null,
    mode: "split",
    query: "",
    tagFilter: "",
    scrollTop: 0,
  };
}

const tabCaches: Record<CachedDocType, DocTabCache> = {
  knowledge: createEmptyTab(),
  meeting: createEmptyTab(),
};

const contentCache = new Map<string, ContentEntry>();
const assetCache = new Map<string, WorkspaceAssetInfo>();

export function getDocTabCache(docType: CachedDocType): DocTabCache {
  return tabCaches[docType];
}

export function setDocTabList(docType: CachedDocType, docs: DocumentItem[]): void {
  const tab = tabCaches[docType];
  tab.docs = docs;
  tab.loaded = true;
  tab.stale = false;
}

export function patchDocTabView(
  docType: CachedDocType,
  patch: Partial<
    Pick<DocTabCache, "selectedRelPath" | "mode" | "query" | "tagFilter" | "scrollTop">
  >,
): void {
  Object.assign(tabCaches[docType], patch);
}

export function upsertDocInCache(
  docType: CachedDocType,
  doc: DocumentItem,
  content?: string,
): void {
  const tab = tabCaches[docType];
  const idx = tab.docs.findIndex((item) => item.relPath === doc.relPath);
  if (idx >= 0) {
    tab.docs = [
      ...tab.docs.slice(0, idx),
      doc,
      ...tab.docs.slice(idx + 1),
    ];
  } else {
    tab.docs = [doc, ...tab.docs];
  }
  if (content !== undefined) {
    setCachedDocContent(doc.relPath, content, doc.updatedAt);
  }
}

export function removeDocFromCache(docType: CachedDocType, relPath: string): void {
  const tab = tabCaches[docType];
  tab.docs = tab.docs.filter((item) => item.relPath !== relPath);
  contentCache.delete(relPath);
  if (tab.selectedRelPath === relPath) {
    tab.selectedRelPath = tab.docs[0]?.relPath ?? null;
  }
}

export function invalidateDocCache(docType?: string): void {
  if (docType === "knowledge" || docType === "meeting") {
    tabCaches[docType].stale = true;
    return;
  }
  tabCaches.knowledge.stale = true;
  tabCaches.meeting.stale = true;
}

export function clearAllDocCaches(): void {
  tabCaches.knowledge = createEmptyTab();
  tabCaches.meeting = createEmptyTab();
  contentCache.clear();
  assetCache.clear();
}

export function getCachedDocContent(
  relPath: string,
  expectedUpdatedAt?: string,
): string | null {
  const entry = contentCache.get(relPath);
  if (!entry) return null;
  if (expectedUpdatedAt && entry.updatedAt && entry.updatedAt !== expectedUpdatedAt) {
    contentCache.delete(relPath);
    return null;
  }
  // 命中后移到末尾保持 LRU 顺序
  contentCache.delete(relPath);
  contentCache.set(relPath, entry);
  return entry.content;
}

export function setCachedDocContent(
  relPath: string,
  content: string,
  updatedAt: string,
): void {
  contentCache.delete(relPath);
  contentCache.set(relPath, { content, updatedAt });
  if (contentCache.size > MAX_CONTENT_CACHE) {
    const oldest = contentCache.keys().next().value;
    if (oldest !== undefined) contentCache.delete(oldest);
  }
}

export function getCachedWorkspaceAsset(relPath: string): WorkspaceAssetInfo | null {
  const hit = assetCache.get(relPath);
  if (!hit) return null;
  assetCache.delete(relPath);
  assetCache.set(relPath, hit);
  return hit;
}

export function setCachedWorkspaceAsset(
  relPath: string,
  info: WorkspaceAssetInfo,
): void {
  assetCache.delete(relPath);
  assetCache.set(relPath, info);
  if (assetCache.size > MAX_ASSET_CACHE) {
    const oldest = assetCache.keys().next().value;
    if (oldest !== undefined) assetCache.delete(oldest);
  }
}

const ASSET_PREFIX = "worksinan-asset://";

/**
 * 兼容旧版未加尖括号且文件名含空格/括号的 `worksinan-asset://` 图片与资源链接，
 * 避免 CommonMark 解析器因未转义空格而将其降级为纯文本。
 */
export function normalizeAssetMarkdown(markdown: string): string {
  const lines = markdown.split("\n");
  let inFence = false;
  let fenceChar = "";
  let fenceLen = 0;

  return lines
    .map((line) => {
      const fenceMatch = line.match(/^\s*(`{3,}|~{3,})/);
      if (fenceMatch) {
        const token = fenceMatch[1];
        if (!inFence) {
          inFence = true;
          fenceChar = token[0];
          fenceLen = token.length;
        } else if (token[0] === fenceChar && token.length >= fenceLen) {
          inFence = false;
        }
        return line;
      }
      if (inFence || !line.includes(ASSET_PREFIX)) {
        return line;
      }
      // 把 `![alt](worksinan-asset://...)` 或 `[label](worksinan-asset://...)` 中未包 `<>` 的目标包起来
      return line.replace(
        /(!?\[[^\]]*\])\((worksinan-asset:\/\/[^<>\r\n]+)\)/g,
        "$1(<$2>)",
      );
    })
    .join("\n");
}
