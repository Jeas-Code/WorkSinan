import { useEffect, useState } from "react";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import {
  CheckCircle2,
  ClipboardCopy,
  Loader2,
  Plug,
  RefreshCw,
  Server,
  Settings2,
  XCircle,
} from "lucide-react";
import { api } from "../../lib/api";
import type { Bootstrap, McpClient, McpSnippet, ToastTone } from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import { SecondaryButton, SectionCard } from "../../components/ui";
import { useConfirm } from "../../lib/confirm";

export function McpSection({
  bootstrap,
  refreshBootstrap,
  notify,
}: {
  bootstrap: Bootstrap;
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const confirm = useConfirm();
  const [snippet, setSnippet] = useState<McpSnippet | null>(null);
  const [clients, setClients] = useState<McpClient[]>([]);
  const [restarting, setRestarting] = useState(false);
  const [writingClient, setWritingClient] = useState("");

  useEffect(() => {
    api
      .getMcpSnippet()
      .then(setSnippet)
      .catch((error) => notify(errText(error), "error"));
    api
      .detectMcpClients()
      .then(setClients)
      .catch(() => setClients([]));
  }, [bootstrap.mcp.port, notify]);

  const restartMcp = async () => {
    setRestarting(true);
    try {
      await api.restartMcp();
      await refreshBootstrap();
      notify("MCP Server 已重启", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setRestarting(false);
    }
  };

  const copy = async (text: string, label: string) => {
    try {
      await writeText(text);
      notify(`${label}已复制到剪贴板`, "success");
    } catch (error) {
      notify(`复制失败：${errText(error)}`, "error");
    }
  };

  const writeClientConfig = async (client: McpClient) => {
    if (
      !(await confirm({
        title: "写入 MCP 客户端配置",
        message: `将把 worksinan 服务器写入：\n${client.path}\n\n已有配置会保留，并自动创建 .bak 备份。`,
      }))
    ) {
      return;
    }
    setWritingClient(client.key);
    try {
      const written = await api.writeMcpConfig(client.path);
      setClients(await api.detectMcpClients());
      notify(`已写入配置：${written}`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setWritingClient("");
    }
  };

  const mcpRunning = bootstrap.mcpStatus.running;

  return (
    <SectionCard
      title="本地 MCP Server"
      description="仅监听本地环回地址，供 Claude Desktop、Antigravity IDE、Codex 等客户端联动"
      actions={
        <div className="flex items-center gap-1.5 rounded-full bg-slate-100 px-2.5 py-1 text-[10.5px]">
          <span
            className={cn(
              "h-1.5 w-1.5 rounded-full",
              mcpRunning ? "bg-emerald-500" : "bg-rose-500",
            )}
          />
          <span className={mcpRunning ? "text-emerald-600" : "text-rose-600"}>
            {mcpRunning ? "运行中" : "未运行"}
          </span>
        </div>
      }
    >
      <div className="rounded-xl border border-slate-200 bg-slate-50/60 p-4">
        <div className="flex items-center gap-2">
          <Server size={15} className="text-indigo-500" />
          <p className="font-mono text-xs text-slate-700">
            http://{bootstrap.mcp.host}:{bootstrap.mcp.port}/mcp
          </p>
        </div>
        {bootstrap.mcpStatus.error ? (
          <p className="mt-2 flex items-start gap-1.5 text-[11px] text-rose-600">
            <XCircle size={13} className="mt-0.5 shrink-0" />
            {bootstrap.mcpStatus.error}
          </p>
        ) : (
          <p className="mt-2 flex items-center gap-1.5 text-[11px] text-slate-500">
            <CheckCircle2 size={13} className="text-emerald-500" />
            {bootstrap.mcpStatus.startedAt
              ? `启动于 ${bootstrap.mcpStatus.startedAt}`
              : "等待启动"}
          </p>
        )}
        <div className="mt-3 flex flex-wrap items-center gap-2">
          <SecondaryButton onClick={() => void restartMcp()} disabled={restarting}>
            {restarting ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <RefreshCw size={13} />
            )}
            重启服务
          </SecondaryButton>
          {snippet ? (
            <>
              <SecondaryButton
                onClick={() => void copy(snippet.json, "MCP JSON 配置")}
              >
                <ClipboardCopy size={13} /> 复制 JSON 配置
              </SecondaryButton>
              <SecondaryButton
                onClick={() => void copy(snippet.cli, "Claude MCP 命令")}
              >
                <ClipboardCopy size={13} /> 复制 CLI 接入命令
              </SecondaryButton>
            </>
          ) : null}
        </div>
      </div>

      {snippet ? (
        <pre className="mt-3 overflow-x-auto rounded-xl bg-slate-950 p-4 font-mono text-[11.5px] leading-5 text-slate-200">
          {snippet.json}
        </pre>
      ) : null}

      <div className="mt-4">
        <div className="mb-2 flex items-center justify-between">
          <p className="text-xs font-medium text-slate-600">一键写入客户端配置</p>
          <span className="text-[10.5px] text-slate-400">
            自动探测 Claude Desktop / Antigravity 配置文件
          </span>
        </div>
        <div className="space-y-2">
          {clients.map((client) => (
            <div
              key={client.key}
              className="flex items-center justify-between gap-3 rounded-xl border border-slate-200 px-3 py-2.5"
            >
              <div className="min-w-0">
                <div className="flex items-center gap-1.5">
                  <Plug size={12} className="text-indigo-500" />
                  <span className="text-xs font-medium text-slate-700">
                    {client.name}
                  </span>
                  <span
                    className={cn(
                      "rounded px-1.5 py-0.5 text-[10px]",
                      client.exists
                        ? "bg-emerald-50 text-emerald-600"
                        : "bg-slate-100 text-slate-400",
                    )}
                  >
                    {client.exists ? "已检测到" : "未找到（可创建）"}
                  </span>
                </div>
                <p
                  className="mt-0.5 truncate font-mono text-[10px] text-slate-400"
                  title={client.path}
                >
                  {client.path}
                </p>
              </div>
              <SecondaryButton
                onClick={() => void writeClientConfig(client)}
                disabled={writingClient !== ""}
              >
                {writingClient === client.key ? (
                  <Loader2 size={12} className="animate-spin" />
                ) : (
                  <Settings2 size={12} />
                )}
                写入
              </SecondaryButton>
            </div>
          ))}
        </div>
      </div>
    </SectionCard>
  );
}
