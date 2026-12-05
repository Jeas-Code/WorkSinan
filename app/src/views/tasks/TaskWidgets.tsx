import type { MouseEvent, ReactNode } from "react";
import { ClipboardCopy, ImagePlus, Paperclip, X } from "lucide-react";
import { cn } from "../../lib/utils";
import { formatSize, tagColorClass } from "./helpers";

export function TagChip({ name, className }: { name: string; className?: string }) {
  return (
    <span
      className={cn(
        "inline-flex max-w-[10rem] items-center truncate rounded-md px-1.5 py-0.5 text-[10px] font-medium ring-1 ring-inset",
        tagColorClass(name),
        className,
      )}
      title={name}
    >
      {name}
    </span>
  );
}

export function IconAction({
  title,
  onClick,
  children,
  danger,
  disabled,
}: {
  title: string;
  onClick: (event: MouseEvent<HTMLButtonElement>) => void;
  children: ReactNode;
  danger?: boolean;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      title={title}
      onClick={onClick}
      disabled={disabled}
      className={cn(
        "rounded-lg border border-transparent p-1.5 text-slate-400 transition hover:border-slate-200 hover:bg-slate-50",
        danger ? "hover:text-rose-500" : "hover:text-slate-700",
        disabled && "cursor-not-allowed opacity-40",
      )}
    >
      {children}
    </button>
  );
}

/** 附件小卡片：图片显示缩略图，其它显示回形针 */
export function AttachmentPill({
  name,
  kind,
  size,
  preview,
  onRemove,
  onPreview,
  onCopy,
}: {
  name: string;
  kind?: string;
  size?: number;
  preview?: string;
  onRemove?: () => void;
  onPreview?: () => void;
  onCopy?: () => void;
}) {
  const clickable = Boolean(onPreview ?? onCopy);
  return (
    <span className="group inline-flex max-w-[15rem] items-center gap-1.5 rounded-lg border border-slate-200 bg-white py-1 pl-1 pr-1.5 text-[11px] text-slate-600">
      {preview ? (
        <img src={preview} alt={name} className="h-7 w-7 rounded object-cover" />
      ) : (
        <span className="flex h-7 w-7 items-center justify-center rounded bg-slate-50 text-slate-400">
          {kind === "image" ? <ImagePlus size={13} /> : <Paperclip size={13} />}
        </span>
      )}
      <button
        type="button"
        onClick={onPreview ?? onCopy}
        disabled={!clickable}
        title={preview ? name : `${name}${size ? ` · ${formatSize(size)}` : ""}`}
        className={cn(
          "max-w-[9rem] truncate text-left",
          clickable ? "hover:text-indigo-600" : "cursor-default",
        )}
      >
        {name}
      </button>
      {onCopy ? (
        <button
          type="button"
          onClick={onCopy}
          title="复制该附件到剪贴板"
          className="shrink-0 rounded p-0.5 text-slate-300 transition hover:text-slate-600"
        >
          <ClipboardCopy size={12} />
        </button>
      ) : null}
      {onRemove ? (
        <button
          type="button"
          onClick={onRemove}
          title="移除附件"
          className="shrink-0 rounded p-0.5 text-slate-300 transition hover:text-rose-500"
        >
          <X size={12} />
        </button>
      ) : null}
    </span>
  );
}
