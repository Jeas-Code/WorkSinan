import { invoke } from "@tauri-apps/api/core";
import type {
  Bootstrap,
  DocumentItem,
  McpClient,
  McpSnippet,
  McpStatus,
  NewTaskInput,
  QuotaLog,
  TaskItem,
  ToolProbe,
  ToolQuota,
  TodoItem,
} from "./types";

export const api = {
  getBootstrap: () => invoke<Bootstrap>("get_bootstrap"),
  openWorkspaceDir: () => invoke<void>("open_workspace_dir"),
  openOutputDir: (path: string) => invoke<void>("open_output_dir", { path }),
  openDocument: (relPath: string) => invoke<void>("open_document", { relPath }),

  listDocuments: (docType?: string) =>
    invoke<DocumentItem[]>("list_documents", { docType: docType ?? null }),
  readDocumentContent: (relPath: string) =>
    invoke<string>("read_document_content", { relPath }),
  createDocument: (docType: string, title: string, tags: string[]) =>
    invoke<DocumentItem>("create_document", { docType, title, tags }),
  saveDocument: (relPath: string, content: string) =>
    invoke<DocumentItem>("save_document", { relPath, content }),
  deleteDocument: (relPath: string) =>
    invoke<void>("delete_document", { relPath }),
  rescanDocuments: () => invoke<DocumentItem[]>("rescan_documents"),
  extractTodos: (relPath: string, selectedText?: string) =>
    invoke<TodoItem[]>("extract_todos", {
      relPath,
      selectedText: selectedText ?? null,
    }),

  listTasks: (limit?: number) =>
    invoke<TaskItem[]>("list_tasks", { limit: limit ?? null }),
  createTask: (input: NewTaskInput) => invoke<TaskItem>("create_task", { input }),
  createTasksFromTodos: (inputs: NewTaskInput[]) =>
    invoke<TaskItem[]>("create_tasks_from_todos", { inputs }),
  updateTaskStatus: (id: string, status: string) =>
    invoke<void>("update_task_status", { id, status }),
  deleteTask: (id: string) => invoke<void>("delete_task", { id }),
  dispatchTask: (id: string, toolKey?: string | null) =>
    invoke<void>("dispatch_task", { id, toolKey: toolKey ?? null }),
  abortTask: (id: string) => invoke<void>("abort_task", { id }),
  getTaskLog: (id: string) => invoke<string>("get_task_log", { id }),

  getQuotaOverview: () => invoke<ToolQuota[]>("get_quota_overview"),
  resetQuota: (toolKey?: string | null) =>
    invoke<ToolQuota[]>("reset_quota", { toolKey: toolKey ?? null }),
  listQuotaLogs: (limit?: number) =>
    invoke<QuotaLog[]>("list_quota_logs", { limit: limit ?? null }),
  probeTools: () => invoke<ToolProbe[]>("probe_tools"),

  getToolsYaml: () => invoke<string>("get_tools_yaml"),
  saveToolsYaml: (text: string) =>
    invoke<Bootstrap>("save_tools_yaml_text", { text }),
  updateScheduler: (
    enabled: boolean,
    intervalSeconds: number,
    maxConcurrency: number,
  ) =>
    invoke<Bootstrap>("update_scheduler_settings", {
      enabled,
      intervalSeconds,
      maxConcurrency,
    }),
  setWorkspace: (path: string) => invoke<Bootstrap>("set_workspace", { path }),

  getMcpStatus: () => invoke<McpStatus>("get_mcp_status"),
  restartMcp: () => invoke<McpStatus>("restart_mcp_server"),
  getMcpSnippet: () => invoke<McpSnippet>("mcp_config_snippet"),
  detectMcpClients: () => invoke<McpClient[]>("detect_mcp_clients"),
  writeMcpConfig: (path: string) =>
    invoke<string>("write_mcp_config_file", { path }),
};
