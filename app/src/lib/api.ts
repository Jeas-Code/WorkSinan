import { invoke } from "@tauri-apps/api/core";
import type {
  ArtifactListing,
  AttachmentInput,
  Bootstrap,
  DailyDigest,
  DocumentHit,
  DocumentItem,
  DocumentVersion,
  ImportResult,
  McpClient,
  McpSnippet,
  McpStatus,
  NewTaskInput,
  PlaybookItem,
  ProjectMemory,
  QuotaLog,
  RunPlaybookInput,
  SchedulerStatus,
  TagInfo,
  TaskBoardData,
  TaskBoardFilter,
  TaskItem,
  TaskPage,
  TaskRun,
  ToolProbe,
  ToolQuota,
  TodoItem,
  TrashItem,
  TriggerInput,
  TriggerItem,
} from "./types";

export interface TaskQuery {
  keyword?: string;
  status?: string;
  workDir?: string;
  limit?: number;
  offset?: number;
}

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
  renameDocument: (relPath: string, title: string) =>
    invoke<DocumentItem>("rename_document", { relPath, title }),
  updateDocumentTags: (relPath: string, tags: string[]) =>
    invoke<DocumentItem>("update_document_tags", { relPath, tags }),
  listDocumentVersions: (relPath: string) =>
    invoke<DocumentVersion[]>("list_document_versions", { relPath }),
  /** 批量导入本地文件 / 目录到知识库或会议中心 */
  importDocuments: (docType: "knowledge" | "meeting", paths: string[], tags: string[] = []) =>
    invoke<ImportResult>("import_documents", { docType, paths, tags }),
  readDocumentVersion: (versionId: number) =>
    invoke<string>("read_document_version", { versionId }),
  restoreDocumentVersion: (relPath: string, versionId: number) =>
    invoke<DocumentItem>("restore_document_version", { relPath, versionId }),
  deleteDocument: (relPath: string) =>
    invoke<void>("delete_document", { relPath }),
  rescanDocuments: () => invoke<DocumentItem[]>("rescan_documents"),
  extractTodos: (relPath: string, selectedText?: string) =>
    invoke<TodoItem[]>("extract_todos", {
      relPath,
      selectedText: selectedText ?? null,
    }),

  listTasks: (query: TaskQuery = {}) =>
    invoke<TaskPage>("list_tasks", {
      limit: query.limit ?? null,
      offset: query.offset ?? null,
      keyword: query.keyword ?? null,
      status: query.status ?? null,
      workDir: query.workDir ?? null,
    }),
  createTask: (input: NewTaskInput) => invoke<TaskItem>("create_task", { input }),
  createTasksFromTodos: (inputs: NewTaskInput[]) =>
    invoke<TaskItem[]>("create_tasks_from_todos", { inputs }),
  updateTask: (id: string, input: NewTaskInput) =>
    invoke<TaskItem>("update_task", { id, input }),
  /** 追加任务附件（图片 / 文件），返回带最新附件清单的任务 */
  saveTaskAttachments: (id: string, files: AttachmentInput[]) =>
    invoke<TaskItem>("save_task_attachments", { id, files }),
  deleteTaskAttachment: (id: string, attachmentId: string) =>
    invoke<TaskItem>("delete_task_attachment", { id, attachmentId }),
  readTaskAttachment: (id: string, attachmentId: string) =>
    invoke<string>("read_task_attachment", { id, attachmentId }),
  /** 把附件文件写进系统剪贴板，可直接粘进 CLI / AI 客户端 */
  copyTaskAttachments: (id: string) => invoke<number>("copy_task_attachments", { id }),
  reviewTask: (id: string, approved: boolean, note?: string) =>
    invoke<void>("review_task", { id, approved, note: note ?? null }),
  listTaskRuns: (id: string) => invoke<TaskRun[]>("list_task_runs", { id }),
  listTags: () => invoke<TagInfo[]>("list_tags"),
  createTag: (name: string) => invoke<TagInfo>("create_tag", { name }),
  deleteTag: (name: string) => invoke<number>("delete_tag", { name }),
  listTaskArtifacts: (id: string) =>
    invoke<ArtifactListing>("list_task_artifacts", { id }),
  readTaskArtifact: (id: string, relPath: string) =>
    invoke<string>("read_task_artifact", { id, relPath }),
  searchDocuments: (keyword: string, docType?: string) =>
    invoke<DocumentHit[]>("search_documents", {
      keyword,
      docType: docType ?? null,
    }),
  getSchedulerStatus: () => invoke<SchedulerStatus>("get_scheduler_status"),
  listTrash: () => invoke<TrashItem[]>("list_trash"),
  restoreTrashItem: (name: string) =>
    invoke<string>("restore_trash_item", { name }),
  emptyTrash: () => invoke<number>("empty_trash"),
  openTrashDir: () => invoke<void>("open_trash_dir"),
  deleteTask: (id: string) => invoke<void>("delete_task", { id }),
  dispatchTask: (id: string, toolKey?: string | null) =>
    invoke<void>("dispatch_task", { id, toolKey: toolKey ?? null }),
  abortTask: (id: string) => invoke<void>("abort_task", { id }),
  completeDesktopTask: (id: string, summary?: string) =>
    invoke<void>("complete_desktop_task", { id, summary: summary ?? null }),
  getTaskLog: (id: string) => invoke<string>("get_task_log", { id }),

  getQuotaOverview: () => invoke<ToolQuota[]>("get_quota_overview"),
  resetQuota: (toolKey?: string | null) =>
    invoke<ToolQuota[]>("reset_quota", { toolKey: toolKey ?? null }),
  listQuotaLogs: (limit?: number) =>
    invoke<QuotaLog[]>("list_quota_logs", { limit: limit ?? null }),
  adjustQuotaUsage: (
    toolKey: string,
    inputTokens: number,
    outputTokens: number,
    costUsd: number,
  ) =>
    invoke<ToolQuota[]>("adjust_quota_usage", {
      toolKey,
      inputTokens,
      outputTokens,
      costUsd,
    }),
  probeTools: () => invoke<ToolProbe[]>("probe_tools"),

  getToolsYaml: () => invoke<string>("get_tools_yaml"),
  saveToolsYaml: (text: string) =>
    invoke<Bootstrap>("save_tools_yaml_text", { text }),
  updateScheduler: (
    enabled: boolean,
    intervalSeconds: number,
    maxConcurrency: number,
    options?: {
      autoContextLimit?: number;
      defaultTimeoutSeconds?: number;
      autoExtractMeetingTodos?: boolean;
    },
  ) =>
    invoke<Bootstrap>("update_scheduler_settings", {
      enabled,
      intervalSeconds,
      maxConcurrency,
      autoContextLimit: options?.autoContextLimit ?? null,
      defaultTimeoutSeconds: options?.defaultTimeoutSeconds ?? null,
      autoExtractMeetingTodos: options?.autoExtractMeetingTodos ?? null,
    }),
  setWorkspace: (path: string) => invoke<Bootstrap>("set_workspace", { path }),
  getAutostart: () => invoke<boolean>("get_autostart_enabled"),
  setAutostart: (enabled: boolean) =>
    invoke<boolean>("set_autostart_enabled", { enabled }),

  getMcpStatus: () => invoke<McpStatus>("get_mcp_status"),
  restartMcp: () => invoke<McpStatus>("restart_mcp_server"),
  getMcpSnippet: () => invoke<McpSnippet>("mcp_config_snippet"),
  detectMcpClients: () => invoke<McpClient[]>("detect_mcp_clients"),
  writeMcpConfig: (path: string) =>
    invoke<string>("write_mcp_config_file", { path }),

  listTriggers: () => invoke<TriggerItem[]>("list_triggers"),
  createTrigger: (input: TriggerInput) => invoke<TriggerItem>("create_trigger", { input }),
  updateTrigger: (id: string, input: TriggerInput) =>
    invoke<TriggerItem>("update_trigger", { id, input }),
  deleteTrigger: (id: string) => invoke<void>("delete_trigger", { id }),
  runTriggerNow: (id: string) => invoke<TaskItem>("run_trigger_now", { id }),
  answerClarification: (id: string, answer: string, dispatchNow = true) =>
    invoke<void>("answer_clarification", { id, answer, dispatchNow }),
  listPlaybooks: () => invoke<PlaybookItem[]>("list_playbooks"),
  runPlaybook: (input: RunPlaybookInput) => invoke<TaskItem[]>("run_playbook", { input }),
  getDailyDigest: () => invoke<DailyDigest>("get_daily_digest"),
  rotateWebhookToken: (clear = false) =>
    invoke<Bootstrap>("rotate_webhook_token", { clear }),
  getProjectMemory: (workDir: string) =>
    invoke<ProjectMemory>("get_project_memory", { workDir }),
  saveProjectMemory: (workDir: string, content: string) =>
    invoke<ProjectMemory>("save_project_memory", { workDir, content }),
  getTaskBoard: (filter?: TaskBoardFilter) =>
    invoke<TaskBoardData>("get_task_board", { filter: filter ?? null }),
};
