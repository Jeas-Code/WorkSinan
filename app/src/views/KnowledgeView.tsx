import DocWorkbench from "../components/DocWorkbench";
import type { Bootstrap, ToastTone } from "../lib/types";

export default function KnowledgeView({
  bootstrap,
  notify,
}: {
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  return (
    <DocWorkbench
      bootstrap={bootstrap}
      notify={notify}
      docType="knowledge"
      title="知识库"
      subtitle="以纯 Markdown + YAML Frontmatter 沉淀可复用的工作知识"
      newLabel="新建知识"
      emptyTitle="知识库还是空的"
      emptyDescription="新建一篇知识文档，任务派发时可勾选它作为 AI 的上下文。"
    />
  );
}
