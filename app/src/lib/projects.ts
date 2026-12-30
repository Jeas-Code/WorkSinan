import { invoke } from "@tauri-apps/api/core";

export type AutonomyMode = "smart" | "conservative" | "autonomous";
export interface Project {
  id: string;
  name: string;
  archived: boolean;
  mode: AutonomyMode;
  workDir: string | null;
}
export interface WorkItem {
  conditional?: number;
  goalId:string|null;
  topicId:string|null;
  sourceGroupId:string|null;
  tags:string[];
  id: string;
  title: string;
  status: string;
  projectId: string | null;
  employeeId: string | null;
  question: string | null;
  blocked: string | null;
  source: string | null;
  updatedAt: string;
  completedAt: string | null;
  workDir: string | null;
  mode: AutonomyMode;
}
export interface WorkspaceOverview {decisions:{id:string;goalId:string;reason:string}[]; items: WorkItem[]; today:number; running:number; conflicts:number}
export interface ProjectDocument {id:string;title:string;projectId:string|null;relPath:string}
export interface Grant {id:string;projectId:string;mode:"fixed"|"live"}

export const projectsApi = {
  meetingTasks: (documentId:string) => invoke<{taskId:string;line:number;text:string;status:string}[]>("meeting_tasks",{documentId}),
  unbind: (id:string,source:string) => invoke<void>("unbind_source",{id,source}),
  cancel: (id:string) => invoke<void>("cancel_work",{id}),
  list: () => invoke<Project[]>("list_projects"),
  create: (name:string,workDir:string|null,mode:AutonomyMode) => invoke<Project>("create_project",{name,workDir,mode}),
  configure: (id:string,mode:AutonomyMode) => invoke<void>("configure_project",{id,mode}),
  overview: () => invoke<WorkspaceOverview>("workspace_overview"),
  assignGoal:(id:string,projectId:string)=>invoke<void>("assign_goal",{id,projectId}),
  assign: (ids:string[],projectId:string,remember:boolean) => invoke<void>("assign_projects",{ids,projectId,remember}),
  archive: (id:string,preview:boolean) => invoke<string[]>("archive_project",{id,preview}),
  restore: (id:string) => invoke<void>("restore_project",{id}),
  compare:(id:string,projectId:string)=>invoke<{source:string;fixed:string|null}>("compare_grant",{id,projectId}),
  documents: () => invoke<ProjectDocument[]>("project_documents"),
  assignDocument: (id:string,projectId:string) => invoke<void>("assign_document",{id,projectId}),
  share: (id:string,projectId:string,mode:Grant["mode"]|"revoke") => invoke<void>("share_document",{id,projectId,mode}),
  grants: () => invoke<Grant[]>("list_grants"),
};
