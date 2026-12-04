import { useEffect, useState } from "react";
import { Loader2, X } from "lucide-react";
import { api } from "../../../lib/api";
import type { TagInfo, ToastTone } from "../../../lib/types";
import { cn, errText } from "../../../lib/utils";
import { useConfirm } from "../../../lib/confirm";
import { TAG_NAME_MAX, tagColorClass, TASK_TAG_MAX } from "../helpers";

interface TagSelectorFieldProps {
  tags: TagInfo[];
  selectedTags: string[];
  onChange: (next: string[]) => void;
  onTagsChanged: () => void;
  open: boolean;
  notify: (message: string, tone?: ToastTone) => void;
}

export function TagSelectorField({
  tags,
  selectedTags,
  onChange,
  onTagsChanged,
  open,
  notify,
}: TagSelectorFieldProps) {
  const confirm = useConfirm();
  const [newTag, setNewTag] = useState("");
  const [creatingTag, setCreatingTag] = useState(false);

  useEffect(() => {
    if (open) setNewTag("");
  }, [open]);

  const toggleTag = (name: string) => {
    if (selectedTags.includes(name)) {
      onChange(selectedTags.filter((item) => item !== name));
      return;
    }
    if (selectedTags.length >= TASK_TAG_MAX) return;
    onChange([...selectedTags, name]);
  };

  const addTag = async () => {
    const name = newTag.trim().replace(/^#/, "").trim();
    if (!name) return;
    if (selectedTags.includes(name)) {
      setNewTag("");
      return;
    }
    if (selectedTags.length >= TASK_TAG_MAX) {
      notify(`单个任务最多挂 ${TASK_TAG_MAX} 个标签`, "error");
      return;
    }
    setCreatingTag(true);
    try {
      const created = await api.createTag(name);
      onChange(
        selectedTags.includes(created.name)
          ? selectedTags
          : [...selectedTags, created.name],
      );
      setNewTag("");
      onTagsChanged();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setCreatingTag(false);
    }
  };

  const removeTagEverywhere = async (name: string, taskCount: number) => {
    const message =
      taskCount > 0
        ? `删除标签「${name}」？它当前挂在 ${taskCount} 个任务上，删除后会一并从这些任务移除。`
        : `删除标签「${name}」？`;
    if (!(await confirm({ title: "删除标签", message, danger: true }))) return;
    try {
      await api.deleteTag(name);
      onChange(selectedTags.filter((item) => item !== name));
      onTagsChanged();
      notify("标签已删除", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  return (
    <div>
      <div className="mb-1.5 flex items-center justify-between">
        <span className="text-xs font-medium text-slate-600">任务标签</span>
        <span className="text-[11px] text-slate-400">
          已选 {selectedTags.length} / {TASK_TAG_MAX}
        </span>
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        {tags.map((tag) => {
          const active = selectedTags.includes(tag.name);
          const full = !active && selectedTags.length >= TASK_TAG_MAX;
          return (
            <span key={tag.name} className="group relative">
              <button
                type="button"
                onClick={() => toggleTag(tag.name)}
                disabled={full}
                title={active ? "取消选择" : "选中该标签"}
                className={cn(
                  "rounded-md px-2 py-1 text-[11px] ring-1 ring-inset transition",
                  active
                    ? cn(tagColorClass(tag.name), "font-medium")
                    : "bg-white text-slate-500 ring-slate-200 hover:bg-slate-50",
                  full && "cursor-not-allowed opacity-40",
                )}
              >
                {tag.name}
                <span className="ml-1 text-[9px] opacity-60">{tag.taskCount}</span>
              </button>
              <button
                type="button"
                title="从所有任务中删除该标签"
                onClick={() => void removeTagEverywhere(tag.name, tag.taskCount)}
                className="absolute -right-1 -top-1 hidden h-3.5 w-3.5 items-center justify-center rounded-full bg-white text-slate-400 ring-1 ring-slate-200 transition hover:text-rose-500 group-hover:flex"
              >
                <X size={9} />
              </button>
            </span>
          );
        })}
        <span className="relative">
          <input
            value={newTag}
            onChange={(event) => setNewTag(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                void addTag();
              }
            }}
            maxLength={TAG_NAME_MAX}
            placeholder="+ 新标签"
            className="w-28 rounded-md border border-dashed border-slate-300 px-2 py-1 text-[11px] text-slate-700 outline-none transition focus:border-indigo-400"
          />
          {creatingTag ? (
            <Loader2
              size={11}
              className="absolute right-1.5 top-1/2 -translate-y-1/2 animate-spin text-indigo-500"
            />
          ) : null}
        </span>
        {tags.length === 0 ? (
          <span className="text-[10.5px] text-slate-400">
            输入名称后回车即可新建分类标签
          </span>
        ) : null}
      </div>
    </div>
  );
}
