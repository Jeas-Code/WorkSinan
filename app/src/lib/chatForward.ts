import { invoke } from "@tauri-apps/api/core";
import type { ChatMessage } from "./types";

export interface ForwardPreview {
  receipt: string;
  text: string;
  removedLines: number;
  sourceProject: string;
  sourceTopic: string;
  targetProject: string;
  targetGroup: string;
  targetTopic: string;
  mode: string;
  allEmployees: boolean;
  recipients: { name: string; handle: string; permission: string; engine: string; tools: string[] }[];
}

export const chatForward = {
  preview: (messageId: string, groupId: string, topicId: string) =>
    invoke<ForwardPreview>("preview_chat_forward", { messageId, groupId, topicId }),
  confirm: (receipt: string) =>
    invoke<ChatMessage>("confirm_chat_forward", { receipt, confirmed: true }),
};
