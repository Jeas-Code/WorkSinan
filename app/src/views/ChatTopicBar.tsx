import { useState } from "react";
import { Archive, FolderKanban, Plus, RotateCcw } from "lucide-react";
import { Field, inputClass, Modal, PrimaryButton, SecondaryButton } from "../components/ui";
import { api } from "../lib/api";
import type { ChatTopic, ToastTone } from "../lib/types";
import type { Project } from "../lib/projects";
import { errText } from "../lib/utils";
import { useConfirm } from "../lib/confirm";

interface Props {
  groupId: string;
  topics: ChatTopic[];
  projects: Project[];
  topic: ChatTopic | null;
  onChoose: (topic: ChatTopic | null) => void;
  onRefresh: () => void;
  notify: (text: string, tone?: ToastTone) => void;
  unread: Set<string>;
}

export function ChatTopicBar({ groupId, topics, projects, topic, onChoose, onRefresh, notify, unread }: Props) {
  const confirm = useConfirm();
  const [open, setOpen] = useState(false);
  const [project, setProject] = useState("");
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const available = projects.filter((p) => !p.archived);
  if (!projects.length && !topics.length) return null;

  async function create() {
    if (busy || !project || !name.trim()) return;
    setBusy(true);
    try {
      const created = await api.createChatTopic(groupId, project, name.trim());
      onChoose(created);
      onRefresh();
      setOpen(false);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusy(false);
    }
  }

  async function archive() {
    if (!topic || busy) return;
    if (!topic.archived && !await confirm({
      title: "归档话题",
      message: `归档后「${topic.name}」仅可查看，其他话题不受影响。`,
    })) return;
    setBusy(true);
    try {
      await api.setChatTopicArchived(groupId, topic.id, !topic.archived);
      onRefresh();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-slate-200 bg-white/90 px-5 py-2 text-xs">
      <FolderKanban size={15} className="text-indigo-500" />
      <select className="min-w-0 max-w-[46%] truncate rounded-lg border border-slate-200 bg-white px-2 py-1.5 text-xs"
        aria-label="项目话题" value={topic?.id ?? ""}
        onChange={e => onChoose(topics.find(t => t.id === e.target.value) ?? null)}>
        <option value="">{unread.has("") ? "● " : ""}公共讨论</option>
        {topics.map(t => <option key={t.id} value={t.id}>
          {unread.has(t.id) ? "● " : ""}{t.projectName} / {t.name}{t.archived ? "（已归档）" : ""}
        </option>)}
      </select>
      {available.length > 0 && <SecondaryButton className="px-2 py-1" onClick={() => {
        setProject(available.find(p => p.id === topic?.projectId)?.id ?? available[0].id);
        setName("");
        setOpen(true);
      }}>
        <Plus size={13} />新建话题
      </SecondaryButton>}
      {topic && available.some(p => p.id === topic.projectId) && (
        <SecondaryButton className="px-2 py-1" disabled={busy} onClick={() => void archive()}>
          {topic.archived ? <RotateCcw size={13} /> : <Archive size={13} />}
          {topic.archived ? "恢复话题" : "归档"}
        </SecondaryButton>
      )}
      <span className="text-slate-500">{topic?.archived ? "已归档 · 只读" : topic ? "仅携带本话题历史" : "不自动引用项目资料"}</span>
      <Modal open={open} title="新建项目话题" onClose={() => !busy && setOpen(false)}
        description="话题绑定一个项目。数字员工回复、接力和本话题创建的任务都会保留来源。"
        footer={<>
          <SecondaryButton onClick={() => setOpen(false)} disabled={busy}>取消</SecondaryButton>
          <PrimaryButton onClick={() => void create()} disabled={busy || !name.trim() || !project}>创建话题</PrimaryButton>
        </>}>
        <div className="space-y-4">
          <Field label="所属项目">
            <select aria-label="所属项目" className={inputClass} value={project} onChange={e => setProject(e.target.value)}>
              {available.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </Field>
          <Field label="话题名称">
            <input aria-label="话题名称" autoFocus maxLength={100} className={inputClass}
              placeholder="例如，四季度订单复核" value={name} onChange={e => setName(e.target.value)} />
          </Field>
        </div>
      </Modal>
    </div>
  );
}
