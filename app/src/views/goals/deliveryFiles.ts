import type { GoalDeliveries } from "../../lib/types";

export interface DeliveryFile {
  path: string;
  name: string;
  source: string;
  group: string;
  stage: number;
  dir?: string;
  taskId?: string;
  relPath?: string;
  kind?: string;
  report?: string | null;
  truncated?: boolean;
  folderOnly?: boolean;
}

export function normalizePath(path: string) {
  return path.replace(/\\/g, "/");
}

export function deliveryFiles(data: GoalDeliveries, currentState: string): DeliveryFile[] {
  const state = normalizePath(currentState);
  const files = new Map<string, DeliveryFile>();
  const stages = new Map(data.milestones.map(m => [m.id, m.seq]));
  const groups = ["看板提及的文件", "阶段交付", "目标报告", "其他工作单文件", "工作单摘要", "未找到的阶段文件"];
  const [mentioned, stageFiles, report, other, summaries, missing] = groups;
  for (const m of data.milestones) {
    for (const b of m.baselineArtifacts ?? []) {
      const path = normalizePath(b.path);
      files.set(path, {
        path, name: path.split("/").pop() || b.title, stage: m.seq, source: m.title,
        group: missing,
      });
    }
  }
  for (const task of data.tasks) {
    const folder = normalizePath(task.outputDir).replace(/\/$/, "");
    if (task.listing.truncated && !task.listing.items.length) {
      files.set(folder, {
        path: folder, name: "查看工作单目录", source: task.title, group: other,
        stage: stages.get(task.milestoneId ?? "") ?? 0, dir: task.outputDir, folderOnly: true,
      });
    }
    for (const item of task.listing.items) {
      // Build the containing directory solely from the indexed task entry.
      const path = folder + "/" + item.relPath;
      const parent = item.relPath.includes("/") ? path.slice(0, path.lastIndexOf("/")) : task.outputDir;
      const baseline = files.get(path);
      const summary = /^(RESULT|REVIEW)\.md$/i.test(item.relPath);
      const index = state.indexOf(path);
      const isMentioned = index >= 0 && !/[\w./-]/.test(state[index + path.length] ?? "");
      const group = isMentioned ? mentioned : summary ? summaries : baseline ? stageFiles : other;
      files.set(path, {
        path, name: item.name, group, source: task.title,
        stage: baseline?.stage ?? stages.get(task.milestoneId ?? "") ?? 0,
        dir: parent, taskId: task.id, relPath: item.relPath, kind: item.kind,
        truncated: task.listing.truncated,
      });
    }
  }
  if (data.reportDir) {
    const path = normalizePath(data.reportDir) + "/FINAL_REPORT.md";
    files.set(path, {
      path, name: "最终交付报告", group: report, stage: 0, source: "系统汇总 · FINAL_REPORT.md",
      dir: data.reportDir, report: data.report, kind: "markdown",
    });
  }
  return [...files.values()].sort((a, b) =>
    groups.indexOf(a.group) - groups.indexOf(b.group) || b.stage - a.stage
    || a.name.localeCompare(b.name, "zh-CN"));
}
