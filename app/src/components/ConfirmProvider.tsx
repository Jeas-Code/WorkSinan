import { useCallback, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { ConfirmContext } from "../lib/confirm";
import type { ConfirmFn, ConfirmOptions } from "../lib/confirm";
import { Modal, PrimaryButton, SecondaryButton } from "./ui";

interface PendingConfirm extends ConfirmOptions {
  resolve: (value: boolean) => void;
}

/**
 * 应用级统一确认弹窗，替代浏览器原生 `window.confirm`，
 * 保证浅色/深色主题视觉一致且不阻塞渲染线程。
 */
export function ConfirmProvider({ children }: { children: ReactNode }) {
  const [pending, setPending] = useState<PendingConfirm | null>(null);
  const pendingRef = useRef<PendingConfirm | null>(null);
  pendingRef.current = pending;

  const confirm = useCallback<ConfirmFn>((input) => {
    const options: ConfirmOptions =
      typeof input === "string" ? { message: input } : input;
    return new Promise<boolean>((resolve) => {
      // 若已有未关闭的确认弹窗，先按取消收尾避免 Promise 悬挂
      if (pendingRef.current) {
        pendingRef.current.resolve(false);
      }
      setPending({ ...options, resolve });
    });
  }, []);

  const close = useCallback((accepted: boolean) => {
    setPending((current) => {
      current?.resolve(accepted);
      return null;
    });
  }, []);

  useEffect(() => {
    if (!pending) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        close(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [pending, close]);

  return (
    <ConfirmContext.Provider value={confirm}>
      {children}
      <Modal
        open={pending !== null}
        title={pending?.title ?? "请确认操作"}
        onClose={() => close(false)}
        width="max-w-md"
        footer={
          <>
            <SecondaryButton onClick={() => close(false)}>
              {pending?.cancelLabel ?? "取消"}
            </SecondaryButton>
            <PrimaryButton
              onClick={() => close(true)}
              className={
                pending?.danger ? "bg-rose-600 hover:bg-rose-500" : undefined
              }
            >
              {pending?.confirmLabel ?? "确定"}
            </PrimaryButton>
          </>
        }
      >
        <p className="whitespace-pre-line text-xs leading-6 text-slate-600">
          {pending?.message}
        </p>
      </Modal>
    </ConfirmContext.Provider>
  );
}
