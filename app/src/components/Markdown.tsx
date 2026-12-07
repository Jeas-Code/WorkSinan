import { useEffect, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Archive, ExternalLink, Film, Music, Paperclip } from "lucide-react";
import { api } from "../lib/api";
import type { WorkspaceAssetInfo } from "../lib/types";
import { stripFrontmatter } from "../lib/utils";

const ASSET_PREFIX = "worksinan-asset://";

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

function WorkspaceImage({ src, alt }: { src: string; alt?: string }) {
  const relPath = src.slice(ASSET_PREFIX.length);
  const [info, setInfo] = useState<WorkspaceAssetInfo | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    api
      .readWorkspaceAsset(relPath)
      .then((res) => {
        if (active) setInfo(res);
      })
      .catch(() => {
        if (active) setError("图片资源加载失败");
      });
    return () => {
      active = false;
    };
  }, [relPath]);

  if (error) {
    return (
      <span className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 bg-slate-50 px-2.5 py-1 text-xs text-slate-500">
        {error}（{alt || relPath}）
      </span>
    );
  }
  if (!info) {
    return (
      <span className="inline-block rounded-lg bg-slate-100 px-3 py-1.5 text-xs text-slate-400">
        正在加载图片…
      </span>
    );
  }
  const imgSrc = info.dataUrl || convertFileSrc(info.absPath);
  return (
    <span className="my-2 block">
      <img
        src={imgSrc}
        alt={alt || info.name}
        className="max-h-[420px] max-w-full rounded-xl border border-slate-200 object-contain shadow-sm"
      />
      <span className="mt-1 flex items-center gap-2 text-[11px] text-slate-400">
        <span>
          {info.name} · {formatBytes(info.size)}
        </span>
        <button
          type="button"
          onClick={() => void api.openWorkspaceAsset(info.relPath)}
          className="inline-flex items-center gap-1 text-indigo-600 hover:underline"
        >
          <ExternalLink size={11} /> 系统查看
        </button>
      </span>
    </span>
  );
}

function WorkspaceAssetEmbed({ href, label }: { href: string; label?: string }) {
  const relPath = href.slice(ASSET_PREFIX.length);
  const [info, setInfo] = useState<WorkspaceAssetInfo | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    api
      .readWorkspaceAsset(relPath)
      .then((res) => {
        if (active) setInfo(res);
      })
      .catch(() => {
        if (active) setError("资源文件不存在");
      });
    return () => {
      active = false;
    };
  }, [relPath]);

  if (error) {
    return (
      <span className="inline-flex items-center gap-1 rounded border border-slate-200 bg-slate-50 px-2 py-0.5 text-xs text-slate-400">
        {label || relPath}（{error}）
      </span>
    );
  }
  if (!info) {
    return <span className="text-xs text-slate-400">正在加载资源…</span>;
  }

  if (info.kind === "video") {
    return (
      <div className="my-2.5 overflow-hidden rounded-xl border border-slate-200 bg-slate-950/95 p-2 shadow-sm">
        <video
          controls
          preload="metadata"
          src={convertFileSrc(info.absPath)}
          className="max-h-[380px] w-full rounded-lg bg-black"
        />
        <div className="mt-1.5 flex items-center justify-between px-1 text-[11px] text-slate-300">
          <span className="inline-flex items-center gap-1.5 truncate">
            <Film size={12} className="shrink-0 text-indigo-400" />
            <span className="truncate">{info.name}</span>
            <span className="text-slate-400">· {formatBytes(info.size)}</span>
          </span>
          <button
            type="button"
            onClick={() => void api.openWorkspaceAsset(info.relPath)}
            className="inline-flex shrink-0 items-center gap-1 rounded px-2 py-0.5 text-indigo-300 hover:bg-white/10 hover:text-white"
          >
            <ExternalLink size={11} /> 系统播放器打开
          </button>
        </div>
      </div>
    );
  }

  if (info.kind === "audio") {
    return (
      <div className="my-2.5 rounded-xl border border-slate-200 bg-slate-50 p-3">
        <div className="mb-2 flex items-center justify-between text-xs text-slate-700">
          <span className="inline-flex items-center gap-1.5 font-medium">
            <Music size={13} className="text-indigo-500" />
            {info.name}
            <span className="font-normal text-slate-400">· {formatBytes(info.size)}</span>
          </span>
          <button
            type="button"
            onClick={() => void api.openWorkspaceAsset(info.relPath)}
            className="inline-flex items-center gap-1 text-[11px] text-indigo-600 hover:underline"
          >
            <ExternalLink size={11} /> 系统打开
          </button>
        </div>
        <audio controls preload="metadata" src={convertFileSrc(info.absPath)} className="w-full" />
      </div>
    );
  }

  return (
    <button
      type="button"
      onClick={() => void api.openWorkspaceAsset(info.relPath)}
      className="my-1 inline-flex items-center gap-2 rounded-lg border border-indigo-200 bg-indigo-50/70 px-3 py-1.5 text-xs font-medium text-indigo-700 transition hover:bg-indigo-100"
    >
      {info.kind === "archive" ? <Archive size={13} /> : <Paperclip size={13} />}
      <span>{label || info.name}</span>
      <span className="font-normal text-indigo-500">({formatBytes(info.size)})</span>
      <ExternalLink size={11} />
    </button>
  );
}

const MAX_PREVIEW_CHARS = 80_000;

export function MarkdownView({
  content,
  className,
  compact = false,
}: {
  content: string;
  className?: string;
  compact?: boolean;
}) {
  const [expanded, setExpanded] = useState(false);
  const stripped = stripFrontmatter(content);
  const isTruncated = !expanded && stripped.length > MAX_PREVIEW_CHARS;
  const renderedContent = isTruncated ? stripped.slice(0, MAX_PREVIEW_CHARS) : stripped;

  useEffect(() => {
    setExpanded(false);
  }, [content]);

  return (
    <div className={`markdown-body ${compact ? "markdown-chat" : ""} ${className ?? ""}`}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        urlTransform={(url) => (url.startsWith(ASSET_PREFIX) ? url : url)}
        components={{
          img({ src, alt, ...props }) {
            if (typeof src === "string" && src.startsWith(ASSET_PREFIX)) {
              return <WorkspaceImage src={src} alt={alt} />;
            }
            return <img src={src} alt={alt} {...props} />;
          },
          a({ href, children, ...props }) {
            if (typeof href === "string" && href.startsWith(ASSET_PREFIX)) {
              const label = typeof children === "string" ? children : undefined;
              return <WorkspaceAssetEmbed href={href} label={label} />;
            }
            return (
              <a href={href} target="_blank" rel="noreferrer" {...props}>
                {children}
              </a>
            );
          },
          table({ children, ...props }) {
            return (
              <div className="markdown-table-wrap">
                <table {...props}>{children}</table>
              </div>
            );
          },
        }}
      >
        {renderedContent}
      </ReactMarkdown>
      {isTruncated ? (
        <div className="mt-4 flex items-center justify-between gap-3 rounded-xl border border-amber-200 bg-amber-50/80 px-4 py-2.5 text-xs text-amber-800">
          <span>
            文档较长（共 {stripped.length.toLocaleString()} 字符），为保持界面流畅，当前仅预览前{" "}
            {MAX_PREVIEW_CHARS.toLocaleString()} 字符。
          </span>
          <button
            type="button"
            onClick={() => setExpanded(true)}
            className="shrink-0 rounded-lg border border-amber-300 bg-white px-2.5 py-1 font-medium text-amber-900 transition hover:bg-amber-100"
          >
            展开完整预览
          </button>
        </div>
      ) : null}
    </div>
  );
}
