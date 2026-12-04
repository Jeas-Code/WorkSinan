export type ToastTone = "success" | "error" | "info";

export interface McpStatus {
  running: boolean;
  url: string;
  error?: string | null;
  startedAt?: string | null;
}

export interface SchedulerConfig {
  enabled: boolean;
  intervalSeconds: number;
  maxConcurrency: number;
}

export interface McpConfig {
  host: string;
  port: number;
}

export interface ToolInfo {
  key: string;
  name: string;
  mode: string;
  executable: string;
  contextFile: string;
  mcpEnabled: boolean;
  quotaType?: string | null;
}

export interface Bootstrap {
  workspaceRoot: string;
  outputsRoot: string;
  toolsYaml: string;
  scheduler: SchedulerConfig;
  mcp: McpConfig;
  tools: ToolInfo[];
  mcpStatus: McpStatus;
  appVersion: string;
}

export interface DocumentItem {
  id: string;
  docType: "knowledge" | "meeting";
  title: string;
  relPath: string;
  tags: string;
  summary: string;
  updatedAt: string;
}

export type TaskStatus =
  | "todo"
  | "queued"
  | "running"
  | "waiting_review"
  | "done"
  | "failed";

export interface TaskItem {
  id: string;
  title: string;
  description: string;
  status: TaskStatus;
  assignedTool?: string | null;
  autoRun: boolean;
  contextDocIds: string[];
  outputDir?: string | null;
  progress: number;
  createdAt: string;
  updatedAt: string;
}

export interface NewTaskInput {
  title: string;
  description?: string;
  contextDocIds?: string[];
  assignedTool?: string | null;
  autoRun?: boolean;
}

export interface TodoItem {
  text: string;
  line: number;
}

export interface ToolQuota {
  key: string;
  name: string;
  mode: string;
  quotaType?: string | null;
  level: "ok" | "warn" | "exceeded" | string;
  ratio: number;
  message: string;
  calls5h: number;
  callsToday: number;
  callsMonth: number;
  inputTokensMonth: number;
  outputTokensMonth: number;
  costMonth: number;
  warnThreshold: number;
}

export interface ToolProbe {
  key: string;
  name: string;
  mode: string;
  executable: string;
  found: boolean;
  version?: string | null;
  path?: string | null;
}

export interface QuotaLog {
  id: number;
  toolKey: string;
  taskId?: string | null;
  inputTokens: number;
  outputTokens: number;
  estimatedCostUsd: number;
  requestCount: number;
  recordedAt: string;
}

export interface McpClient {
  key: string;
  name: string;
  path: string;
  exists: boolean;
}

export interface McpSnippet {
  url: string;
  json: string;
  cli: string;
}

export interface TaskUpdatedEvent {
  taskId: string;
  status: string;
  progress: number;
}

export interface TaskLogEvent {
  taskId: string;
  line: string;
}
