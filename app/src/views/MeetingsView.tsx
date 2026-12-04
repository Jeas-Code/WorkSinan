import DocWorkbench from "../components/DocWorkbench";
import type { Bootstrap, ToastTone } from "../lib/types";

export default function MeetingsView({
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
      docType="meeting"
      title="会议中心"
      subtitle="记录会议纪要，一键把 `- [ ]` 待办项转为可执行任务"
      newLabel="新建会议"
      emptyTitle="还没有会议记录"
      emptyDescription="新建一份会议纪要，写下 `- [ ]` 待办项即可一键转为任务；也可以用「导入文件 / 导入目录」批量导入 md、txt、Word、Excel 等已有纪要。"
      enableTodoExtract
    />
  );
}
