import { invoke } from "@tauri-apps/api/core";

export const labels = {
  confirmed: "已核实",
  reference: "可参考",
  pending: "待核实",
  conflict: "存在冲突",
  expired: "已失效",
} as const;
export type Trust = keyof typeof labels;
export type Row = {
  doc: string;
  title: string;
  path: string;
  version: number;
  project: string | null;
  status: Trust;
  fault: string;
  source: string;
  authority: boolean;
  folder: string | null;
  pending: number;
};
export type Inventory = {
  docs: Row[];
  sites: {
    id: number;
    url: string;
    topic: string;
    expires: string;
    published: string;
    checked: string | null;
    ready: number;
  }[];
  candidates: {
    id: string;
    subject: string;
    value: string;
    quote: string;
    doc: string;
    version: number;
    source: string;
  }[];
};
export type Detail = {
  sources: {
    id: number;
    path: string;
    folder: string;
    target: string | null;
  }[];
  version: number;
  status: Trust;
  fault: string;
  lines: [number, string, Trust][];
  history: { id: number; created: string; source: string; hash: string }[];
  reviews: {
    id: number;
    version: number;
    line: number;
    actor: string;
    decision: string;
    note: string;
    expires: string;
    created: string;
  }[];
};
export const knowledge = <T = unknown>(
  action: string,
  input: Record<string, unknown> = {},
) => invoke<T>("knowledge_action", { action, input });
export const refreshSite = (site: number) =>
  invoke<void>("kb_refresh_site", { site });
export function matches(r: Row, status: string, keyword: string) {
  return (
    (!status || (status === "fault" ? !!r.fault : r.status === status)) &&
    [r.title, r.project, r.path, r.source]
      .join(" ")
      .toLowerCase()
      .includes(keyword.trim().toLowerCase())
  );
}
export function canApprove(
  choice: string,
  limits: string[],
  files: Record<string, string>,
) {
  return (
    (choice === "wait" || choice === "finish") &&
    limits.length === 3 &&
    limits.every((v) => !!v.trim()) &&
    Object.keys(files).length > 0
  );
}
