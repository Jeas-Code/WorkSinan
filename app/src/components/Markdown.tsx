import { useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  Archive,
  Code2,
  ExternalLink,
  Eye,
  Film,
  Globe,
  Maximize2,
  Minimize2,
  Music,
  Paperclip,
} from "lucide-react";
import { api } from "../lib/api";
import {
  getCachedWorkspaceAsset,
  normalizeAssetMarkdown,
  setCachedWorkspaceAsset,
} from "../lib/docCache";
import type { WorkspaceAssetInfo } from "../lib/types";
import { stripFrontmatter } from "../lib/utils";

const ASSET_PREFIX = "worksinan-asset://";

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

function safeDecodeAssetPath(raw: string): string {
  const stripped = raw.startsWith(ASSET_PREFIX) ? raw.slice(ASSET_PREFIX.length) : raw;
  try {
    return decodeURIComponent(stripped);
  } catch {
    return stripped;
  }
}


function isRenderableHtml(lang: string, code: string): boolean {
  if (lang === "svg") return /<svg[\s>]/i.test(code);
  if (lang !== "html" && lang !== "htm") return false;
  const trimmed = code.trim();
  if (trimmed.length < 8) return false;
  return /<!doctype\s+html|<html[\s>]|<body[\s>]|<head[\s>]|<style[\s>]|<div[\s>]|<table[\s>]|<section[\s>]|<article[\s>]|<main[\s>]|<form[\s>]|<svg[\s>]|<h[1-6][\s>]|<p[\s>]|<ul[\s>]|<ol[\s>]|<img[\s>]/i.test(
    trimmed,
  );
}

function buildHtmlSrcDoc(lang: string, code: string): string {
  const trimmed = code.trim();
  if (lang === "svg") {
    return `<!DOCTYPE html><html><head><meta charset="utf-8"><style>html,body{margin:0;padding:16px;background:#fff;display:flex;justify-content:center;align-items:flex-start;min-height:100vh;box-sizing:border-box}svg{max-width:100%;height:auto}</style></head><body>${trimmed}</body></html>`;
  }
  if (/<!doctype\s+html|<html[\s>]/i.test(trimmed)) {
    return trimmed;
  }
  return `<!DOCTYPE html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>body{margin:16px;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,"PingFang SC","Microsoft YaHei",sans-serif;color:#1e293b;line-height:1.6;background:#fff}img,svg,table{max-width:100%}</style></head><body>${trimmed}</body></html>`;
}

function HtmlPreviewCard({ lang, code }: { lang: string; code: string }) {
  const [tab, setTab] = useState<"preview" | "source">("preview");
  const [tall, setTall] = useState(false);
  const srcDoc = useMemo(() => buildHtmlSrcDoc(lang, code), [lang, code]);

  return (
    <div className="my-3 overflow-hidden rounded-xl border border-slate-200 bg-white shadow-sm">
      <div className="flex items-center justify-between gap-2 border-b border-slate-100 bg-slate-50/90 px-3 py-1.5 text-[11px] text-slate-600">
        <span className="inline-flex items-center gap-1.5 font-medium text-slate-700">
          <Globe size={12} className="text-indigo-500" />
          {lang === "svg" ? "SVG 矢量预览" : "HTML 网页预览"}
        </span>
        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={() => setTab("preview")}
            className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 transition ${
              tab === "preview"
                ? "bg-indigo-600 text-white"
                : "text-slate-500 hover:bg-slate-200/70"
            }`}
          >
            <Eye size={11} /> 预览
          </button>
          <button
            type="button"
            onClick={() => setTab("source")}
            className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 transition ${
              tab === "source"
                ? "bg-slate-800 text-white"
                : "text-slate-500 hover:bg-slate-200/70"
            }`}
          >
            <Code2 size={11} /> 源码
          </button>
          {tab === "preview" ? (
            <button
              type="button"
              onClick={() => setTall((prev) => !prev)}
              title={tall ? "收起高度" : "展开高度"}
              className="ml-1 inline-flex items-center rounded-md p-1 text-slate-500 hover:bg-slate-200/70"
            >
              {tall ? <Minimize2 size={11} /> : <Maximize2 size={11} />}
            </button>
          ) : null}
        </div>
      </div>
      {tab === "preview" ? (
        <iframe
          title="HTML 沙箱预览"
          sandbox="allow-scripts"
          srcDoc={srcDoc}
          className={`w-full border-0 bg-white transition-all ${tall ? "h-[720px]" : "h-[460px]"}`}
        />
      ) : (
        <pre className="!my-0 max-h-[460px] overflow-auto !rounded-none !border-0 p-3 text-xs">
          <code>{code}</code>
        </pre>
      )}
    </div>
  );
}

function WorkspaceImage({ src, alt }: { src: string; alt?: string }) {
  const relPath = safeDecodeAssetPath(src);
  const cached = getCachedWorkspaceAsset(relPath);
  const [info, setInfo] = useState<WorkspaceAssetInfo | null>(cached);
  const [error, setError] = useState("");
  const [imgFailed, setImgFailed] = useState(false);

  useEffect(() => {
    setImgFailed(false);
    const hit = getCachedWorkspaceAsset(relPath);
    if (hit) {
      setInfo(hit);
      setError("");
      return;
    }
    let active = true;
    setInfo(null);
    setError("");
    api
      .readWorkspaceAsset(relPath)
      .then((res) => {
        setCachedWorkspaceAsset(relPath, res);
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
  const handleOpenAsset = () => {
    void api.openWorkspaceAsset(info.relPath).catch(() => {
      setError("无法使用系统程序打开该图片");
    });
  };
  return (
    <span className="my-2 block">
      {imgFailed ? (
        <span className="inline-flex items-center gap-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-800">
          图片预览渲染受限（{info.name} · {formatBytes(info.size)}）
        </span>
      ) : (
        <img
          src={imgSrc}
          alt={alt || info.name}
          onError={() => setImgFailed(true)}
          className="max-h-[420px] max-w-full rounded-xl border border-slate-200 object-contain shadow-sm"
        />
      )}
      <span className="mt-1 flex items-center gap-2 text-[11px] text-slate-400">
        <span>
          {info.name} · {formatBytes(info.size)}
        </span>
        <button
          type="button"
          onClick={handleOpenAsset}
          className="inline-flex items-center gap-1 text-indigo-600 hover:underline"
        >
          <ExternalLink size={11} /> 系统查看
        </button>
      </span>
    </span>
  );
}

function WorkspaceAssetEmbed({ href, label }: { href: string; label?: string }) {
  const relPath = safeDecodeAssetPath(href);
  const cached = getCachedWorkspaceAsset(relPath);
  const [info, setInfo] = useState<WorkspaceAssetInfo | null>(cached);
  const [error, setError] = useState("");

  useEffect(() => {
    const hit = getCachedWorkspaceAsset(relPath);
    if (hit) {
      setInfo(hit);
      setError("");
      return;
    }
    let active = true;
    setInfo(null);
    setError("");
    api
      .readWorkspaceAsset(relPath)
      .then((res) => {
        setCachedWorkspaceAsset(relPath, res);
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

  const handleOpenAsset = () => {
    void api.openWorkspaceAsset(info.relPath).catch(() => {
      setError("无法使用系统程序打开该资源");
    });
  };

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
            onClick={handleOpenAsset}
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
            onClick={handleOpenAsset}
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
      onClick={handleOpenAsset}
      className="my-1 inline-flex items-center gap-2 rounded-lg border border-indigo-200 bg-indigo-50/70 px-3 py-1.5 text-xs font-medium text-indigo-700 transition hover:bg-indigo-100"
    >
      {info.kind === "archive" ? (
        <Archive size={13} />
      ) : info.kind === "html" ? (
        <Globe size={13} />
      ) : (
        <Paperclip size={13} />
      )}
      <span>{label || info.name}</span>
      <span className="font-normal text-indigo-500">({formatBytes(info.size)})</span>
      <ExternalLink size={11} />
    </button>
  );
}

function extractFencedCode(children: ReactNode): { lang: string; code: string } | null {
  if (!children || typeof children !== "object" || !("props" in children)) return null;
  const props = (children as { props?: { className?: string; children?: ReactNode } }).props;
  if (!props) return null;
  const match = /language-([a-z0-9_-]+)/i.exec(props.className ?? "");
  if (!match) return null;
  const raw = props.children;
  const code = Array.isArray(raw) ? raw.join("") : typeof raw === "string" ? raw : "";
  return { lang: match[1].toLowerCase(), code };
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
  const stripped = useMemo(() => stripFrontmatter(content), [content]);
  const isTruncated = !expanded && stripped.length > MAX_PREVIEW_CHARS;
  const renderedContent = useMemo(
    () => normalizeAssetMarkdown(isTruncated ? stripped.slice(0, MAX_PREVIEW_CHARS) : stripped),
    [stripped, isTruncated],
  );

  useEffect(() => {
    setExpanded(false);
  }, [content]);

  return (
    <div className={`markdown-body ${compact ? "markdown-chat" : ""} ${className ?? ""}`}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        urlTransform={(url) => (url.startsWith(ASSET_PREFIX) ? url : url)}
        components={{
          pre({ children, ...props }) {
            const fenced = extractFencedCode(children);
            if (fenced && isRenderableHtml(fenced.lang, fenced.code)) {
              return <HtmlPreviewCard lang={fenced.lang} code={fenced.code} />;
            }
            return <pre {...props}>{children}</pre>;
          },
          img({ src, alt, ...props }) {
            if (
              typeof src === "string" &&
              (src.startsWith(ASSET_PREFIX) || src.startsWith("assets/"))
            ) {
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
