import { useContext, useLayoutEffect, useRef, useState } from "react";
import {
  DraftWorkspace, draftKey, finishDraft, getDraft, putDraft, removeDrafts,
  type DraftKind, type DraftRecord,
} from "./drafts";

interface Options<T> {
  kind: DraftKind;
  scope: string;
  workspace?: string;
  title: string;
  enabled?: boolean;
  empty: boolean;
  value: T;
  restore: (value: T) => void | boolean;
  reset?: () => void;
}

interface Session<T> {
  key: string;
  current?: DraftRecord<T>;
  pending?: DraftRecord<T>;
  previous: T;
  timer?: number;
  touched?: boolean;
  flush: () => void;
}

// 附件的 base64 可能很大，流式回复引起的重绘不应重新序列化它们。
function unchanged<T extends object>(a: T, b: T) {
  return (Object.keys(a) as Array<keyof T>).every(k => Object.is(a[k], b[k]));
}

export function useSavedDraft<T extends object>(options: Options<T>) {
  const context = useContext(DraftWorkspace);
  const workspace = options.workspace ?? context;
  const key = options.enabled !== false && workspace
    ? draftKey(workspace, options.kind, options.scope) : "";
  const [status, setStatus] = useState("");
  const session = useRef<Session<T>>();
  const latest = useRef(options);
  latest.current = options;

  useLayoutEffect(() => {
    setStatus("");
    if (!key) return;
    const state: Session<T> = {
      key, previous: latest.current.value,
      flush() {
        window.clearTimeout(state.timer);
        const row = state.pending;
        if (!row) return;
        state.pending = undefined;
        void putDraft(row).then(() => {
          if (session.current === state && row === state.current) setStatus("已保存到本机");
        }).catch(() => {
          if (session.current === state && row === state.current) {
            state.pending = row;
            setStatus("草稿写入失败，请检查本机空间");
          }
        });
      },
    };
    session.current = state;
    latest.current.reset?.();
    void getDraft<T>(key).then(row => {
      if (session.current !== state || state.touched || !row) return;
      if (latest.current.restore(row.value) === false) {
        setStatus("保留了另一版草稿，请核对");
        return;
      }
      state.current = row;
      state.previous = row.value;
      setStatus("已恢复本机草稿");
    }).catch(() => {
      if (session.current === state) setStatus("本机草稿读取失败");
    });
    window.addEventListener("pagehide", state.flush);
    window.addEventListener("blur", state.flush);
    return () => {
      window.removeEventListener("pagehide", state.flush);
      window.removeEventListener("blur", state.flush);
      state.flush();
      session.current = undefined;
    };
  }, [key]);

  useLayoutEffect(() => {
    const state = session.current;
    if (!state || unchanged(state.previous, options.value)) return;
    state.previous = options.value;
    if (options.empty) {
      // 用户主动清空正文并移除最后一个附件后，不再恢复旧输入。
      const row = state.current;
      if (row) {
        state.flush();
        state.current = undefined;
        state.touched = true;
        setStatus("");
        void removeDrafts([row]).catch(() => {
          if (session.current === state && !state.current) setStatus("草稿未清除，请在草稿箱中删除");
        });
      }
      return;
    }
    state.touched = true;
    state.current = state.pending = {
      id: state.key, workspace, kind: options.kind, title: options.title,
      submitted: false, updated: Date.now(), revision: crypto.randomUUID(), value: options.value,
    };
    window.clearTimeout(state.timer);
    setStatus("草稿保存中…");
    state.timer = window.setTimeout(state.flush, 220);
  }, [options.value, options.empty, options.kind, options.title, workspace]);

  const submission = () => {
    const state = session.current;
    const row = state?.current;
    if (state) state.touched = true;
    state?.flush();
    return () => {
      const same = state === session.current && state?.current === row;
      if (same && state) {
        state.current = undefined;
        setStatus("");
      }
      if (row) void finishDraft(row).catch(() => {
        if (state === session.current) setStatus("已提交，草稿归档失败");
      });
      return same;
    };
  };

  return { status, submission, flush: () => session.current?.flush() };
}
