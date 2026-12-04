import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";

/**
 * 订阅单个 Tauri 后端事件：
 * - 用 ref 保持最新回调，避免因回调引用变化反复注销/重注册监听；
 * - 组件在 listen Promise 尚未 resolve 时卸载也能安全取消订阅；
 * - 支持可选 `debounceMs` 合并高频事件。
 */
export function useTauriEvent<T = unknown>(
  eventName: string,
  handler: (payload: T) => void,
  options: { enabled?: boolean; debounceMs?: number } = {},
) {
  const { enabled = true, debounceMs = 0 } = options;
  const handlerRef = useRef(handler);
  handlerRef.current = handler;

  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let timer: number | null = null;
    let latestPayload: T | undefined;
    let unlistenFn: (() => void) | null = null;

    void listen<T>(eventName, (event) => {
      if (disposed) return;
      if (debounceMs <= 0) {
        handlerRef.current(event.payload);
        return;
      }
      latestPayload = event.payload;
      if (timer !== null) return;
      timer = window.setTimeout(() => {
        timer = null;
        if (!disposed) {
          handlerRef.current(latestPayload as T);
        }
      }, debounceMs);
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlistenFn = fn;
      }
    });

    return () => {
      disposed = true;
      if (timer !== null) window.clearTimeout(timer);
      if (unlistenFn) unlistenFn();
    };
  }, [eventName, enabled, debounceMs]);
}

/**
 * 同时订阅多个只关心“变化通知”的 Tauri 事件，并可选合并防抖。
 */
export function useTauriEvents(
  eventNames: readonly string[],
  handler: () => void,
  options: { enabled?: boolean; debounceMs?: number } = {},
) {
  const { enabled = true, debounceMs = 0 } = options;
  const handlerRef = useRef(handler);
  handlerRef.current = handler;
  const key = eventNames.join("\0");

  useEffect(() => {
    if (!enabled || !key) return;
    const names = key.split("\0");
    let disposed = false;
    let timer: number | null = null;
    const unlisteners: Array<() => void> = [];

    const trigger = () => {
      if (disposed) return;
      if (debounceMs <= 0) {
        handlerRef.current();
        return;
      }
      if (timer !== null) return;
      timer = window.setTimeout(() => {
        timer = null;
        if (!disposed) handlerRef.current();
      }, debounceMs);
    };

    for (const name of names) {
      void listen(name, trigger).then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisteners.push(fn);
        }
      });
    }

    return () => {
      disposed = true;
      if (timer !== null) window.clearTimeout(timer);
      for (const fn of unlisteners) fn();
    };
  }, [key, enabled, debounceMs]);
}
