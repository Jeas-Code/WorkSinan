import { useState } from "react";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  CheckCircle2,
  Download,
  FileJson,
  FileSpreadsheet,
  FileText,
  Loader2,
  Upload,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  TaskExportFormat,
  TaskImportResult,
  ToastTone,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import { Modal, PrimaryButton, SecondaryButton } from "../../components/ui";
import type { FilterKey } from "./helpers";

const EXPORT_FORMATS: {
  key: TaskExportFormat;
  label: string;
  ext: string;
  desc: string;
  icon: typeof FileJson;
}[] = [
  {
    key: "json",
    label: "JSON",
    ext: "json",
    desc: "完整保留标签、优先级、依赖链与自治设置，适合备份与跨机迁移",
    icon: FileJson,
  },
  {
    key: "csv",
    label: "CSV 表格",
    ext: "csv",
    desc: "带 UTF-8 BOM，可直接用 Excel / WPS 打开编辑并再次导回",
    icon: FileSpreadsheet,
  },
  {
    key: "markdown",
    label: "Markdown 清单",
    ext: "md",
    desc: "按 `- [ ]` 待办清单排版，便于归档到笔记或分享给他人",
    icon: FileText,
  },
];

function todayStamp(): string {
  const now = new Date();
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}${m}${d}`;
}

export function TaskExportModal({
  open,
  onClose,
  filter,
  keyword,
  filteredTotal,
  allTotal,
  notify,
}: {
  open: boolean;
  onClose: () => void;
  filter: FilterKey;
  keyword: string;
  filteredTotal: number;
  allTotal: number;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const hasFilter = filter !== "all" || keyword.trim().length > 0;
  const [scope, setScope] = useState<"filtered" | "all">(hasFilter ? "filtered" : "all");
  const [format, setFormat] = useState<TaskExportFormat>("json");
  const [busy, setBusy] = useState(false);

  const effectiveScope = hasFilter ? scope : "all";
  const targetCount = effectiveScope === "filtered" ? filteredTotal : allTotal;

  const handleExport = async () => {
    if (targetCount === 0) {
      notify("当前范围内没有可导出的待办任务", "info");
      return;
    }
    const meta = EXPORT_FORMATS.find((item) => item.key === format) ?? EXPORT_FORMATS[0];
    const picked = await saveDialog({
      title: "导出待办任务",
      defaultPath: `worksinan-tasks-${todayStamp()}.${meta.ext}`,
      filters: [{ name: meta.label, extensions: [meta.ext] }],
    });
    if (!picked) return;

    setBusy(true);
    try {
      const res = await api.exportTasks({
        path: picked,
        format,
        keyword: effectiveScope === "filtered" ? keyword.trim() || undefined : undefined,
        status:
          effectiveScope === "filtered" && filter !== "all" ? filter : undefined,
      });
      notify(`已导出 ${res.exportedCount} 条待办至 ${res.path}`, "success");
      onClose();
    } catch (error) {
      notify(`导出失败：${errText(error)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="导出待办信息"
      description="将待办任务导出为本地文件，用于备份、跨设备迁移或表格整理。"
      width="max-w-lg"
      footer={
        <>
          <SecondaryButton onClick={onClose} disabled={busy}>
            取消
          </SecondaryButton>
          <PrimaryButton
            onClick={() => void handleExport()}
            disabled={busy || targetCount === 0}
          >
            {busy ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <Download size={13} />
            )}
            选择位置并导出（{targetCount} 条）
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-4">
        {hasFilter ? (
          <div>
            <p className="mb-2 text-xs font-medium text-slate-600">导出范围</p>
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                onClick={() => setScope("filtered")}
                className={cn(
                  "rounded-xl border px-3 py-2.5 text-left text-xs transition",
                  effectiveScope === "filtered"
                    ? "border-indigo-500 bg-indigo-50/70 text-indigo-700"
                    : "border-slate-200 text-slate-600 hover:bg-slate-50",
                )}
              >
                <div className="font-medium">当前筛选结果</div>
                <div className="mt-0.5 text-[11px] opacity-80">
                  共 {filteredTotal} 条任务
                </div>
              </button>
              <button
                type="button"
                onClick={() => setScope("all")}
                className={cn(
                  "rounded-xl border px-3 py-2.5 text-left text-xs transition",
                  effectiveScope === "all"
                    ? "border-indigo-500 bg-indigo-50/70 text-indigo-700"
                    : "border-slate-200 text-slate-600 hover:bg-slate-50",
                )}
              >
                <div className="font-medium">全部待办任务</div>
                <div className="mt-0.5 text-[11px] opacity-80">
                  共 {allTotal} 条任务
                </div>
              </button>
            </div>
          </div>
        ) : (
          <p className="rounded-lg bg-slate-50 px-3 py-2 text-xs text-slate-600">
            将导出工作区内的全部 <strong>{allTotal}</strong> 条待办任务。
          </p>
        )}

        <div>
          <p className="mb-2 text-xs font-medium text-slate-600">导出格式</p>
          <div className="space-y-2">
            {EXPORT_FORMATS.map((item) => {
              const Icon = item.icon;
              const active = format === item.key;
              return (
                <button
                  key={item.key}
                  type="button"
                  onClick={() => setFormat(item.key)}
                  className={cn(
                    "flex w-full items-start gap-3 rounded-xl border px-3.5 py-3 text-left transition",
                    active
                      ? "border-indigo-500 bg-indigo-50/60"
                      : "border-slate-200 hover:border-slate-300 hover:bg-slate-50/70",
                  )}
                >
                  <Icon
                    size={16}
                    className={cn(
                      "mt-0.5 shrink-0",
                      active ? "text-indigo-600" : "text-slate-400",
                    )}
                  />
                  <div>
                    <div
                      className={cn(
                        "text-xs font-medium",
                        active ? "text-indigo-700" : "text-slate-800",
                      )}
                    >
                      {item.label}
                      <span className="ml-1.5 text-[11px] font-normal text-slate-400">
                        .{item.ext}
                      </span>
                    </div>
                    <p className="mt-0.5 text-[11px] leading-4 text-slate-500">
                      {item.desc}
                    </p>
                  </div>
                </button>
              );
            })}
          </div>
        </div>
      </div>
    </Modal>
  );
}

export function TaskImportModal({
  open,
  onClose,
  notify,
  onImported,
}: {
  open: boolean;
  onClose: () => void;
  notify: (message: string, tone?: ToastTone) => void;
  onImported: () => void;
}) {
  const [skipDuplicates, setSkipDuplicates] = useState(true);
  const [preserveStatus, setPreserveStatus] = useState(false);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<TaskImportResult | null>(null);

  const handleClose = () => {
    setResult(null);
    onClose();
  };

  const handlePickAndImport = async () => {
    const picked = await openDialog({
      title: "选择要导入的待办文件",
      multiple: false,
      directory: false,
      filters: [
        { name: "支持的待办文件", extensions: ["json", "csv", "md", "markdown"] },
        { name: "JSON", extensions: ["json"] },
        { name: "CSV", extensions: ["csv"] },
        { name: "Markdown", extensions: ["md", "markdown"] },
      ],
    });
    if (!picked || Array.isArray(picked)) return;

    setBusy(true);
    setResult(null);
    try {
      const res = await api.importTasks(picked, {
        skipDuplicates,
        preserveStatus,
      });
      setResult(res);
      if (res.imported > 0) {
        onImported();
        notify(
          res.skipped.length > 0
            ? `已导入 ${res.imported} 条待办（跳过 ${res.skipped.length} 条）`
            : `已成功导入 ${res.imported} 条待办`,
          "success",
        );
      } else {
        notify(`未新增待办（跳过 ${res.skipped.length} 条）`, "info");
      }
    } catch (error) {
      notify(`导入失败：${errText(error)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={handleClose}
      title="导入待办信息"
      description="支持导入 WorkSinan 导出的 JSON / CSV 文件，或包含 `- [ ]` 清单的 Markdown 文档。"
      width="max-w-lg"
      footer={
        <>
          <SecondaryButton onClick={handleClose} disabled={busy}>
            {result ? "完成" : "取消"}
          </SecondaryButton>
          <PrimaryButton
            onClick={() => void handlePickAndImport()}
            disabled={busy}
          >
            {busy ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <Upload size={13} />
            )}
            {result ? "继续导入其他文件" : "选择文件并导入"}
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-4">
        <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3.5 text-xs leading-5 text-slate-600">
          <p className="font-medium text-slate-700">支持格式说明</p>
          <ul className="mt-1.5 list-disc space-y-1 pl-4 text-[11px] text-slate-500">
            <li>
              <strong>JSON</strong>：支持 WorkSinan 导出文件或任务数组，自动还原同批次依赖链；本机未配置的工具或不存在的工作目录会自动清空。
            </li>
            <li>
              <strong>CSV</strong>：自动识别中英文表头（如 <code>title / 标题</code>、<code>description / 描述</code>、<code>tags / 标签</code>、<code>priority / 优先级</code>）。
            </li>
            <li>
              <strong>Markdown</strong>：提取 <code>- [ ]</code> / <code>- [x]</code> 待办条目及缩进正文。
            </li>
          </ul>
        </div>

        <div className="space-y-2.5">
          <label className="flex cursor-pointer items-start gap-2.5 text-xs text-slate-700">
            <input
              type="checkbox"
              checked={skipDuplicates}
              onChange={(event) => setSkipDuplicates(event.target.checked)}
              className="mt-0.5 h-3.5 w-3.5 rounded border-slate-300 text-indigo-600 focus:ring-indigo-500"
            />
            <span>
              <span className="font-medium">跳过重复待办</span>
              <span className="block text-[11px] text-slate-400">
                与现有任务 ID 或「标题 + 描述」完全相同时自动跳过
              </span>
            </span>
          </label>

          <label className="flex cursor-pointer items-start gap-2.5 text-xs text-slate-700">
            <input
              type="checkbox"
              checked={preserveStatus}
              onChange={(event) => setPreserveStatus(event.target.checked)}
              className="mt-0.5 h-3.5 w-3.5 rounded border-slate-300 text-indigo-600 focus:ring-indigo-500"
            />
            <span>
              <span className="font-medium">保留原任务状态</span>
              <span className="block text-[11px] text-slate-400">
                关闭时全部作为「待办」导入；开启后保留已完成/失败/待审核状态（执行中会安全复位为待办）
              </span>
            </span>
          </label>
        </div>

        {result ? (
          <div className="rounded-xl border border-emerald-200 bg-emerald-50/70 p-3.5 text-xs">
            <div className="flex items-center gap-1.5 font-medium text-emerald-800">
              <CheckCircle2 size={14} />
              解析 {result.total} 条 · 成功导入 {result.imported} 条 · 跳过{" "}
              {result.skipped.length} 条
            </div>
            {result.skipped.length > 0 ? (
              <ul className="mt-2 max-h-32 space-y-1 overflow-y-auto text-[11px] text-slate-600">
                {result.skipped.slice(0, 20).map((item) => (
                  <li key={`${item.index}-${item.title}`} className="truncate">
                    第 {item.index} 条
                    {item.title ? `「${item.title}」` : ""}：{item.reason}
                  </li>
                ))}
                {result.skipped.length > 20 ? (
                  <li className="text-slate-400">
                    …还有 {result.skipped.length - 20} 条已省略
                  </li>
                ) : null}
              </ul>
            ) : null}
          </div>
        ) : null}
      </div>
    </Modal>
  );
}
