import { useState, type KeyboardEvent } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  BookOpen,
  FileText,
  Loader2,
  MessageSquareQuote,
  Send,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  DocumentItem,
  KnowledgeCitation,
  KnowledgeQaResult,
  ToastTone,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";

type QaScope = "filtered" | "all" | "current";

interface QaTurn {
  id: string;
  question: string;
  scopeLabel: string;
  result: KnowledgeQaResult;
}

interface Props {
  open: boolean;
  onClose: () => void;
  docType: "knowledge" | "meeting";
  activeTag: string | null;
  filteredDocs: DocumentItem[];
  currentDoc: DocumentItem | null;
  onSelectCitation: (citation: KnowledgeCitation) => void;
  notify: (message: string, tone?: ToastTone) => void;
}

export function KnowledgeQaDrawer({
  open,
  onClose,
  docType,
  activeTag,
  filteredDocs,
  currentDoc,
  onSelectCitation,
  notify,
}: Props) {
  const [scope, setScope] = useState<QaScope>("filtered");
  const [question, setQuestion] = useState("");
  const [asking, setAsking] = useState(false);
  const [history, setHistory] = useState<QaTurn[]>([]);

  if (!open) return null;

  const scopeLabel =
    scope === "current"
      ? currentDoc
        ? `当前文档：${currentDoc.title}`
        : "当前未打开文档"
      : scope === "all"
        ? docType === "meeting"
          ? "全部会议纪要"
          : "全部知识库"
        : activeTag
          ? `标签 #${activeTag}（${filteredDocs.length} 篇）`
          : `当前筛选范围（${filteredDocs.length} 篇）`;

  const handleAsk = async () => {
    const q = question.trim();
    if (!q || asking) return;
    if (scope === "current" && !currentDoc) {
      notify("请先在左侧选择一篇文档", "info");
      return;
    }

    setAsking(true);
    try {
      const docIds =
        scope === "current" && currentDoc
          ? [currentDoc.id]
          : scope === "filtered" && filteredDocs.length > 0
            ? filteredDocs.map((d) => d.id)
            : null;
      const result = await api.askKnowledgeBase({
        question: q,
        docType: scope === "all" ? docType : docType,
        tag: scope === "filtered" ? activeTag : null,
        docIds,
        limit: 6,
      });
      setHistory((prev) => [
        ...prev,
        {
          id: `${Date.now()}`,
          question: q,
          scopeLabel,
          result,
        },
      ]);
      setQuestion("");
    } catch (error) {
      notify(`跨文档问答失败：${errText(error)}`, "error");
    } finally {
      setAsking(false);
    }
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      e.preventDefault();
      void handleAsk();
    }
  };

  return (
    <aside className="flex h-full w-[400px] shrink-0 flex-col border-l border-slate-200 bg-white/95 shadow-lg backdrop-blur">
      <div className="flex items-center justify-between gap-2 border-b border-slate-200 px-4 py-3.5">
        <div className="flex items-center gap-2">
          <div className="flex h-7 w-7 items-center justify-center rounded-xl bg-indigo-50 text-indigo-600">
            <MessageSquareQuote size={15} />
          </div>
          <div>
            <h2 className="text-sm font-semibold text-slate-900">
              跨文档智能问答
            </h2>
            <p className="text-[10.5px] text-slate-400">
              混合检索原文片段 · 附带可点击引用
            </p>
          </div>
        </div>
        <div className="flex items-center gap-1">
          {history.length > 0 ? (
            <button
              type="button"
              onClick={() => setHistory([])}
              className="rounded-lg p-1.5 text-slate-400 transition hover:bg-slate-100 hover:text-slate-700"
              title="清空对话记录"
            >
              <Trash2 size={14} />
            </button>
          ) : null}
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-slate-400 transition hover:bg-slate-100 hover:text-slate-700"
            title="关闭问答面板"
          >
            <X size={15} />
          </button>
        </div>
      </div>

      {/* 问答范围切换 */}
      <div className="border-b border-slate-100 bg-slate-50/70 px-4 py-2.5">
        <div className="flex items-center gap-1 rounded-xl bg-slate-200/60 p-0.5">
          {[
            { key: "filtered" as const, label: "当前筛选" },
            { key: "all" as const, label: "全部文档" },
            { key: "current" as const, label: "仅当前篇" },
          ].map((item) => (
            <button
              key={item.key}
              type="button"
              onClick={() => setScope(item.key)}
              className={cn(
                "flex-1 rounded-lg py-1 text-[11px] font-medium transition",
                scope === item.key
                  ? "bg-white text-indigo-700 shadow-sm"
                  : "text-slate-600 hover:text-slate-900",
              )}
            >
              {item.label}
            </button>
          ))}
        </div>
        <p className="mt-1.5 truncate text-[10.5px] text-slate-500">
          当前范围：{scopeLabel}
        </p>
      </div>

      {/* 问答记录列表 */}
      <div className="flex-1 space-y-4 overflow-y-auto px-4 py-4">
        {history.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center text-center px-4">
            <div className="flex h-11 w-11 items-center justify-center rounded-2xl bg-indigo-50 text-indigo-500">
              <Sparkles size={20} />
            </div>
            <p className="mt-3 text-xs font-medium text-slate-700">
              针对筛选文档直接提问
            </p>
            <p className="mt-1 text-[11px] leading-relaxed text-slate-400">
              会自动检索最相关的文档原文，给出带 [1][2] 引用的综合结论；点击下方引用卡片可直接跳转阅读原文。
            </p>
            <div className="mt-4 flex flex-wrap justify-center gap-1.5">
              {[
                "总结这些文档里的核心结论与风险",
                "列出所有待办事项与负责人",
                "不同文档之间有哪些关键差异？",
              ].map((preset) => (
                <button
                  key={preset}
                  type="button"
                  onClick={() => setQuestion(preset)}
                  className="rounded-xl border border-slate-200 bg-white px-2.5 py-1.5 text-[11px] text-slate-600 transition hover:border-indigo-300 hover:text-indigo-700"
                >
                  {preset}
                </button>
              ))}
            </div>
          </div>
        ) : (
          history.map((turn) => (
            <div key={turn.id} className="space-y-2.5">
              {/* 用户提问 */}
              <div className="ml-6 rounded-2xl rounded-tr-sm bg-indigo-600 px-3.5 py-2.5 text-xs leading-relaxed text-white shadow-sm">
                <p>{turn.question}</p>
                <p className="mt-1 text-[10px] text-indigo-200">
                  {turn.scopeLabel}
                </p>
              </div>

              {/* AI 回答 */}
              <div className="rounded-2xl rounded-tl-sm border border-slate-200 bg-slate-50/70 p-3.5">
                <div className="mb-2 flex items-center justify-between gap-2 text-[10.5px] text-slate-400">
                  <span className="inline-flex items-center gap-1 font-medium text-indigo-600">
                    <Sparkles size={11} />
                    {turn.result.mode === "cloud_llm"
                      ? `云端模型 · ${turn.result.model ?? "LLM"}`
                      : "本地检索摘录模式"}
                  </span>
                  <span>参考 {turn.result.searchedCount} 篇文档</span>
                </div>

                <div className="prose prose-xs max-w-none text-xs leading-relaxed text-slate-700">
                  <ReactMarkdown remarkPlugins={[remarkGfm]}>
                    {turn.result.answer}
                  </ReactMarkdown>
                </div>

                {/* 原文引用卡片 */}
                {turn.result.citations.length > 0 ? (
                  <div className="mt-3 space-y-1.5 border-t border-slate-200/80 pt-2.5">
                    <p className="inline-flex items-center gap-1 text-[10.5px] font-medium text-slate-500">
                      <BookOpen size={11} /> 原文引用（点击跳转）：
                    </p>
                    {turn.result.citations.map((cit) => (
                      <button
                        key={`${turn.id}-${cit.index}`}
                        type="button"
                        onClick={() => onSelectCitation(cit)}
                        className="block w-full rounded-xl border border-slate-200 bg-white p-2 text-left transition hover:border-indigo-300 hover:bg-indigo-50/40"
                      >
                        <div className="flex items-center gap-1.5">
                          <span className="inline-flex h-4 min-w-[18px] items-center justify-center rounded bg-indigo-100 px-1 text-[10px] font-semibold text-indigo-700">
                            {cit.index}
                          </span>
                          <FileText size={11} className="shrink-0 text-slate-400" />
                          <span className="truncate text-[11.5px] font-medium text-slate-800">
                            {cit.title}
                          </span>
                        </div>
                        {cit.excerpt ? (
                          <p className="mt-1 line-clamp-2 text-[10.5px] leading-relaxed text-slate-500">
                            {cit.excerpt}
                          </p>
                        ) : null}
                      </button>
                    ))}
                  </div>
                ) : null}
              </div>
            </div>
          ))
        )}
      </div>

      {/* 底部输入区 */}
      <div className="border-t border-slate-200 bg-white p-3">
        <div className="rounded-xl border border-slate-200 bg-slate-50/60 p-2 focus-within:border-indigo-400 focus-within:bg-white focus-within:ring-2 focus-within:ring-indigo-100">
          <textarea
            rows={2}
            value={question}
            onChange={(e) => setQuestion(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="输入你的问题…（⌘/Ctrl+Enter 发送）"
            className="w-full resize-none bg-transparent text-xs leading-relaxed text-slate-800 placeholder:text-slate-400 outline-none"
          />
          <div className="mt-1.5 flex items-center justify-between">
            <span className="text-[10px] text-slate-400">
              基于混合检索（FTS5 + 语义向量）
            </span>
            <button
              type="button"
              disabled={asking || !question.trim()}
              onClick={() => void handleAsk()}
              className="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1 text-[11.5px] font-medium text-white transition hover:bg-indigo-700 disabled:opacity-50"
            >
              {asking ? (
                <Loader2 size={12} className="animate-spin" />
              ) : (
                <Send size={12} />
              )}
              提问
            </button>
          </div>
        </div>
      </div>
    </aside>
  );
}
