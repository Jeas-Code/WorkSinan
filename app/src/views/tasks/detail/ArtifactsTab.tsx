import { useCallback, useEffect, useState } from "react";
import { FileText, Loader2, RefreshCw } from "lucide-react";
import { api } from "../../../lib/api";
import type { ArtifactInfo, ToastTone } from "../../../lib/types";
import { MarkdownView } from "../../../components/Markdown";
import { cn, errText } from "../../../lib/utils";
import { formatSize } from "../helpers";

interface ArtifactsTabProps {
  taskId: string;
  notify: (message: string, tone?: ToastTone) => void;
}

export function ArtifactsTab({ taskId, notify }: ArtifactsTabProps) {
  const [artifacts, setArtifacts] = useState<ArtifactInfo[]>([]);
  const [truncated, setTruncated] = useState(false);
  const [maxFiles, setMaxFiles] = useState(0);
  const [loading, setLoading] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [artifactText, setArtifactText] = useState("");
  const [artifactError, setArtifactError] = useState("");

  const loadArtifacts = useCallback(
    async (active: () => boolean = () => true) => {
      setLoading(true);
      try {
        const listing = await api.listTaskArtifacts(taskId);
        if (!active()) return;
        setArtifacts(listing.items);
        setTruncated(listing.truncated);
        setMaxFiles(listing.maxFiles);
        setSelected((prev) => {
          if (prev && listing.items.some((item) => item.relPath === prev)) return prev;
          return listing.items[0]?.relPath ?? null;
        });
      } catch (error) {
        notify(errText(error), "error");
      } finally {
        if (active()) setLoading(false);
      }
    },
    [taskId, notify],
  );

  useEffect(() => {
    let active = true;
    void loadArtifacts(() => active);
    return () => {
      active = false;
    };
  }, [loadArtifacts]);

  useEffect(() => {
    if (!selected) {
      setArtifactText("");
      setArtifactError("");
      return;
    }
    let active = true;
    setArtifactText("");
    setArtifactError("");
    api
      .readTaskArtifact(taskId, selected)
      .then((text) => {
        if (active) setArtifactText(text);
      })
      .catch((error) => {
        if (active) setArtifactError(errText(error));
      });
    return () => {
      active = false;
    };
  }, [taskId, selected]);

  const artifact = artifacts.find((item) => item.relPath === selected);

  return (
    <div className="flex min-h-0 flex-1">
      <aside className="flex w-60 shrink-0 flex-col border-r border-white/10">
        <div className="flex items-center justify-between border-b border-white/10 px-4 py-1.5">
          <span className="text-[10.5px] uppercase tracking-wide text-slate-500">
            产物文件
          </span>
          <button
            onClick={() => void loadArtifacts()}
            disabled={loading}
            title="刷新产物列表"
            className="rounded-md p-1 text-slate-500 transition hover:bg-white/10 hover:text-slate-200 disabled:opacity-50"
          >
            <RefreshCw size={12} className={loading ? "animate-spin" : ""} />
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto py-2">
          {loading ? (
            <div className="flex justify-center py-6 text-slate-500">
              <Loader2 size={16} className="animate-spin" />
            </div>
          ) : artifacts.length === 0 ? (
            <p className="px-4 py-6 text-center text-[11px] text-slate-500">
              暂无产物文件
            </p>
          ) : (
            <>
              {artifacts.map((item) => (
                <button
                  key={item.relPath}
                  onClick={() => setSelected(item.relPath)}
                  className={cn(
                    "flex w-full items-center gap-2 px-4 py-2 text-left transition",
                    selected === item.relPath
                      ? "bg-white/10 text-slate-100"
                      : "text-slate-400 hover:bg-white/5 hover:text-slate-200",
                  )}
                >
                  <FileText size={13} className="shrink-0" />
                  <span className="min-w-0 flex-1 truncate text-[11.5px]">
                    {item.name}
                  </span>
                  <span className="shrink-0 text-[10px] text-slate-600">
                    {formatSize(item.size)}
                  </span>
                </button>
              ))}
              {truncated ? (
                <p className="mx-3 mt-2 rounded-md bg-amber-500/10 px-2.5 py-2 text-[10.5px] leading-4 text-amber-300/90 ring-1 ring-inset ring-amber-500/20">
                  仅显示前 {artifacts.length} 个文件
                  {maxFiles ? `（上限 ${maxFiles} 个 / 3 层目录）` : ""}
                  ，目录里还有更多内容，请用「打开产物目录」查看完整列表。
                </p>
              ) : null}
            </>
          )}
        </div>
      </aside>
      <section className="min-w-0 flex-1 overflow-y-auto bg-slate-900/60 px-6 py-4">
        {artifactError ? (
          <p className="text-xs text-amber-400">{artifactError}</p>
        ) : !selected ? (
          <p className="text-xs text-slate-500">选择左侧产物进行预览</p>
        ) : artifact?.kind === "markdown" ? (
          <div className="markdown-body rounded-xl bg-white px-5 py-4">
            <MarkdownView content={artifactText} />
          </div>
        ) : artifact?.kind === "image" ? (
          artifactText ? (
            <img
              src={artifactText}
              alt={artifact.name}
              className="max-h-[calc(52vh-120px)] max-w-full rounded-lg border border-white/10 bg-white/5"
            />
          ) : (
            <p className="text-xs text-slate-500">正在加载图片…</p>
          )
        ) : (
          <pre className="whitespace-pre-wrap break-words font-mono text-[11.5px] leading-5 text-slate-300">
            {artifactText || "正在加载…"}
          </pre>
        )}
      </section>
    </div>
  );
}
