import { createContext } from "react";

export const DraftWorkspace = createContext("");
export const draftLabels = {
  group: "群聊",
  private: "私聊",
  quick: "悬浮助手",
  task: "任务",
  goal: "长期目标",
  knowledge: "知识库",
  meeting: "会议",
};

export type DraftKind = keyof typeof draftLabels;
export interface DraftRecord<T = Record<string, unknown>> {
  id: string;
  workspace: string;
  kind: DraftKind;
  title: string;
  revision: string;
  updated: number;
  submitted: boolean;
  value: T;
}

export function draftKey(workspace: string, kind: DraftKind, scope: string) {
  return JSON.stringify([workspace, kind, scope]);
}

export function submittedCopy<T>(draft: DraftRecord<T>): DraftRecord<T> {
  return { ...draft, submitted: true, id: JSON.stringify([draft.id, draft.revision]), updated: Date.now() };
}

export function draftText({ value }: DraftRecord) {
  return ["draft", "content", "description", "successCriteria", "currentState", "title"]
    .map((key) => value[key]).filter((v): v is string => typeof v === "string" && !!v.trim())
    .join("\n\n");
}

export function draftFiles({ value }: DraftRecord) {
  const files = value.pendingAttachments ?? value.attachments;
  if (!Array.isArray(files)) return [];
  return files.map((file) => String(file.name ?? file.input?.name ?? "附件"));
}

let connection: Promise<IDBDatabase> | undefined;
function database() {
  if (!connection) {
    connection = new Promise<IDBDatabase>((resolve, reject) => {
      const open = indexedDB.open("worksinan-local-drafts", 1);
      open.onupgradeneeded = () => {
        open.result.createObjectStore("drafts", { keyPath: "id" }).createIndex("workspace", "workspace");
      };
      open.onsuccess = () => {
        open.result.onversionchange = () => {
          open.result.close();
          connection = undefined;
        };
        resolve(open.result);
      };
      open.onerror = () => reject(open.error);
    });
    connection.catch(() => { connection = undefined; });
  }
  return connection;
}

async function transaction<T>(
  mode: IDBTransactionMode,
  run: (store: IDBObjectStore, done: (result: T) => void) => void,
) {
  const db = await database();
  return new Promise<T>((resolve, reject) => {
    const tx = db.transaction("drafts", mode);
    let result: T;
    tx.oncomplete = () => resolve(result);
    tx.onabort = () => reject(tx.error ?? new Error("本机草稿写入失败"));
    run(tx.objectStore("drafts"), (v) => { result = v; });
  });
}

export function listDrafts(workspace: string) {
  return transaction<DraftRecord[]>("readonly", (store, done) => {
    const query = store.index("workspace").getAll(workspace);
    query.onsuccess = () => done(query.result.sort((a, b) => b.updated - a.updated));
  });
}

export function getDraft<T>(key: string) {
  return transaction<DraftRecord<T> | undefined>("readonly", (store, done) => {
    const query = store.get(key);
    query.onsuccess = () => done(query.result);
  });
}

export function putDraft<T>(draft: DraftRecord<T>) {
  return transaction<void>("readwrite", (store) => { store.put(draft); });
}

// 迟到的发送回执只归档提交时的版本，保留此后编辑的新内容。
export function finishDraft<T>(draft: DraftRecord<T>) {
  return transaction<void>("readwrite", (store) => {
    const query = store.get(draft.id);
    query.onsuccess = () => {
      if (!query.result) return;
      if (query.result.revision === draft.revision) store.delete(draft.id);
      store.put(submittedCopy(draft));
    };
  });
}

export function removeDrafts<T>(drafts: DraftRecord<T>[]) {
  return transaction<number>("readwrite", (store, done) => {
    let count = 0;
    done(count);
    for (const draft of drafts) {
      const query = store.get(draft.id);
      query.onsuccess = () => {
        if (query.result?.revision !== draft.revision) return;
        store.delete(draft.id);
        done(++count);
      };
    }
  });
}
