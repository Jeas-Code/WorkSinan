import { useCallback, useEffect, useState } from "react";
import { Loader2, RefreshCw, Trash2, Undo2 } from "lucide-react";
import { api } from "../../lib/api";
import type { ToastTone, TrashItem } from "../../lib/types";
import { errText } from "../../lib/utils";
import { SecondaryButton, SectionCard } from "../../components/ui";
import { useConfirm } from "../../lib/confirm";

function formatTrashSize(size: number): string {
  if (size >= 1024 * 1024) return `${(size / 1024 / 1024).toFixed(1)} MB`;
  if (size >= 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${size} B`;
}

export function TrashSection({
  notify,
}: {
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const confirm = useConfirm();
  const [trashItems, setTrashItems] = useState<TrashItem[]>([]);
  const [loadingTrash, setLoadingTrash] = useState(false);
  const [busyTrash, setBusyTrash] = useState("");

  const loadTrash = useCallback(async () => {
    setLoadingTrash(true);
    try {
      setTrashItems(await api.listTrash());
    } catch (error) {
      notify(`读取回收站失败：${errText(error)}`, "error");
    } finally {
      setLoadingTrash(false);
    }
  }, [notify]);

  useEffect(() => {
    void loadTrash();
  }, [loadTrash]);

  const restoreTrash = async (item: TrashItem) => {
    if (
      !(await confirm({
        title: "恢复回收站项目",
        message: `确定把「${item.name}」恢复到删除前的原始位置吗？\n如果原位置已存在同名文件，将不会覆盖。`,
      }))
    ) {
      return;
    }
    setBusyTrash(item.name);
    try {
      const restored = await api.restoreTrashItem(item.name);
      await loadTrash();
      notify(`已恢复到：${restored}`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyTrash("");
    }
  };

  const emptyAllTrash = async () => {
    if (
      !(await confirm({
        title: "清空回收站",
        message: "确定彻底清空回收站吗？其中的文件和任务产物将被永久删除，无法恢复。",
        danger: true,
      }))
    ) {
      return;
    }
    setBusyTrash("*");
    try {
      const removed = await api.emptyTrash();
      await loadTrash();
      notify(`回收站已清空，共删除 ${removed} 项`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyTrash("");
    }
  };

  return (
    <SectionCard
      title="回收站"
      description="删除的文档与任务产物会先移入回收站，可在这里恢复或彻底清空"
      actions={
        <SecondaryButton onClick={() => void loadTrash()} disabled={loadingTrash}>
          {loadingTrash ? (
            <Loader2 size={13} className="animate-spin" />
          ) : (
            <RefreshCw size={13} />
          )}
          刷新
        </SecondaryButton>
      }
    >
      {trashItems.length === 0 ? (
        <p className="rounded-xl border border-dashed border-slate-200 bg-slate-50/60 px-4 py-6 text-center text-[11.5px] text-slate-400">
          {loadingTrash ? "正在读取回收站…" : "回收站为空"}
        </p>
      ) : (
        <div className="max-h-64 overflow-y-auto rounded-xl border border-slate-200">
          {trashItems.map((item) => (
            <div
              key={item.name}
              className="flex items-center justify-between gap-3 border-b border-slate-100 px-3 py-2 last:border-b-0"
            >
              <div className="min-w-0">
                <p
                  className="truncate font-mono text-[11px] text-slate-700"
                  title={item.name}
                >
                  {item.isDir ? "📁 " : ""}
                  {item.name}
                </p>
                <p className="mt-0.5 text-[10px] text-slate-400">
                  {item.modifiedAt || "—"} · {formatTrashSize(item.size)}
                </p>
              </div>
              <SecondaryButton
                onClick={() => void restoreTrash(item)}
                disabled={busyTrash !== ""}
              >
                {busyTrash === item.name ? (
                  <Loader2 size={12} className="animate-spin" />
                ) : (
                  <Undo2 size={12} />
                )}
                恢复
              </SecondaryButton>
            </div>
          ))}
        </div>
      )}
      <div className="mt-3 flex items-center justify-between">
        <p className="text-[10.5px] text-slate-400">
          恢复依赖移入回收站时记录的原始路径；原位置已存在同名文件时不会覆盖。
        </p>
        <button
          type="button"
          onClick={() => void emptyAllTrash()}
          disabled={trashItems.length === 0 || busyTrash !== ""}
          className="flex items-center gap-1.5 rounded-lg border border-rose-200 px-3 py-1.5 text-xs text-rose-600 transition hover:bg-rose-50 disabled:cursor-not-allowed disabled:opacity-50"
        >
          {busyTrash === "*" ? (
            <Loader2 size={13} className="animate-spin" />
          ) : (
            <Trash2 size={13} />
          )}
          清空回收站
        </button>
      </div>
    </SectionCard>
  );
}
