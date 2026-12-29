export interface RunUsage {
  entries: number;
  tokens: number;
  costUsd: number;
}

interface HistorySummary {
  tasks: number;
  runs: number;
  normal: number;
  failed: number;
  open: number;
  seconds: number;
  missingUsage: number;
  usage: RunUsage;
}

interface Assignment {
  employeeId: string | null;
  employee: string | null;
  role: string | null;
}

export interface TeamExecution extends Assignment {
  runId: number;
  taskId: string;
  title: string | null;
  projectId: string | null;
  project: string | null;
  tool: string | null;
  started: string | null;
  finished: string | null;
  exitCode: number | null;
  seconds: number | null;
  usage: RunUsage;
}

export interface TeamReport {
  total: HistorySummary;
  employees: (Assignment & { counts: HistorySummary })[];
  rows: TeamExecution[];
  pageSize: number;
  unattributed: RunUsage | null;
}

export function snapshotName(name: string | null, id: string | null) {
  return name || (id ? "名称未记录 · " + id.slice(0, 8) : "归属未知");
}

export function reportDay(value: Date) {
  return [value.getFullYear(), String(value.getMonth() + 1).padStart(2, "0"), String(value.getDate()).padStart(2, "0")].join("-");
}

export function dayRange(days: number, now = new Date()) {
  if (!days) return { from: "", to: "" };
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1 - days);
  return { from: reportDay(start), to: reportDay(now) };
}

export function displayCost(usage: RunUsage) {
  return usage.entries ? "$" + usage.costUsd.toLocaleString("en-US", {
    minimumFractionDigits: 2, maximumFractionDigits: 6,
  }) : "—";
}

export function duration(seconds: number | null) {
  if (seconds === null) return "—";
  if (seconds < 60) return seconds + " 秒";
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map(n => String(n).padStart(2, "0")).join(":");
}

export function reportFilter(scope: string) {
  if (scope === "all") return null;
  return scope === "unknown" ? "" : scope;
}
