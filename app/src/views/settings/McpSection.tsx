import { useEffect, useState } from "react";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import {
  CheckCircle2,
  ClipboardCopy,
  KeyRound,
  Loader2,
  Plug,
  RefreshCw,
  Server,
  Settings2,
  Webhook,
  XCircle,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  Bootstrap,
  ExternalMcpServerStatus,
  McpClient,
  McpSnippet,
  ToastTone,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import { useTauriEvent } from "../../lib/useTauriEvent";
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
  const [externalServers, setExternalServers] = useState<ExternalMcpServerStatus[]>([]);
  const [reloadingExternal, setReloadingExternal] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const [rotatingToken, setRotatingToken] = useState(false);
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
    api
      .getExternalMcpStatus()
      .then(setExternalServers)
      .catch(() => setExternalServers([]));
  }, [bootstrap.mcp.port, notify]);

  useTauriEvent<ExternalMcpServerStatus[]>(
    "external-mcp-status-changed",
    (statuses) => {
      if (Array.isArray(statuses)) {
        setExternalServers(statuses);
      }
    },
  );

  const reloadExternal = async () => {
    setReloadingExternal(true);
    try {
      const next = await api.reloadExternalMcpServers();
      setExternalServers(next);
      const okCount = next.filter((s) => s.connected).length;
      notify(`外部 MCP 已重载（已连接 ${okCount}/${next.length}）`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setReloadingExternal(false);
    }
  };

  const restartMcp = async () => {
    setRestarting(true);
    try {
      await api.restartMcp();
      await refreshBootstrap();
      api
        .getExternalMcpStatus()
        .then(setExternalServers)
        .catch(() => {});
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
  const webhookToken = bootstrap.mcp.webhookToken ?? "";
  const webhookUrl = `http://${bootstrap.mcp.host}:${bootstrap.mcp.port}/webhook/task`;
  const webhookCurl = webhookToken
    ? `curl -X POST "${webhookUrl}" \\
  -H "Content-Type: application/json" \\
  -H "Authorization: Bearer ${webhookToken}" \\
  -d '{"title":"外部触发任务","description":"任务说明","autoRun":true,"priority":1}'`
    : "";

  const rotateWebhook = async (clear = false) => {
    setRotatingToken(true);
    try {
      await api.rotateWebhookToken(clear);
      await refreshBootstrap();
      notify(clear ? "已停用 Webhook 接口" : "已生成新的 Webhook Token", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setRotatingToken(false);
    }
  };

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

      <div className="mt-4 rounded-xl border border-slate-200 bg-slate-50/60 p-4">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Webhook size={15} className="text-indigo-500" />
            <p className="text-xs font-medium text-slate-700">Webhook 自动建单接口</p>
            <span
              className={cn(
                "rounded px-1.5 py-0.5 text-[10px]",
                webhookToken
                  ? "bg-emerald-50 text-emerald-700"
                  : "bg-slate-200/70 text-slate-500",
              )}
            >
              {webhookToken ? "已启用" : "未启用"}
            </span>
          </div>
          <div className="flex items-center gap-1.5">
            <SecondaryButton
              onClick={() => void rotateWebhook(false)}
              disabled={rotatingToken}
            >
              {rotatingToken ? (
                <Loader2 size={12} className="animate-spin" />
              ) : (
                <KeyRound size={12} />
              )}
              {webhookToken ? "重置 Token" : "生成 Token 并启用"}
            </SecondaryButton>
            {webhookToken ? (
              <SecondaryButton
                onClick={() => void rotateWebhook(true)}
                disabled={rotatingToken}
                className="text-rose-600 hover:bg-rose-50"
              >
                停用
              </SecondaryButton>
            ) : null}
          </div>
        </div>
        <p className="mt-1.5 font-mono text-[11px] text-slate-500">POST {webhookUrl}</p>
        {webhookToken ? (
          <div className="mt-2 flex flex-wrap items-center gap-2">
            <code className="rounded bg-white px-2 py-1 font-mono text-[11px] text-slate-700 ring-1 ring-inset ring-slate-200">
              {webhookToken}
            </code>
            <SecondaryButton
              onClick={() => void copy(webhookToken, "Webhook Token")}
              className="px-2 py-1"
            >
              <ClipboardCopy size={12} /> 复制 Token
            </SecondaryButton>
            <SecondaryButton
              onClick={() => void copy(webhookCurl, "Webhook curl 示例")}
              className="px-2 py-1"
            >
              <ClipboardCopy size={12} /> 复制 curl 示例
            </SecondaryButton>
          </div>
        ) : (
          <p className="mt-1.5 text-[11px] text-slate-400">
            生成 Token 后即可通过 macOS 快捷指令、Git 钩子或外部脚本携带 Authorization: Bearer 推送自动建单。
          </p>
        )}
      </div>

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

      <div className="mt-4 rounded-xl border border-slate-200 bg-slate-50/60 p-4">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Plug size={15} className="text-indigo-500" />
            <p className="text-xs font-medium text-slate-700">外部 MCP Server 挂载</p>
            <span className="rounded bg-slate-200/70 px-1.5 py-0.5 text-[10px] text-slate-600">
              {externalServers.filter((s) => s.connected).length}/{externalServers.length} 已连接
            </span>
          </div>
          <SecondaryButton
            onClick={() => void reloadExternal()}
            disabled={reloadingExternal}
          >
            {reloadingExternal ? (
              <Loader2 size={12} className="animate-spin" />
            ) : (
              <RefreshCw size={12} />
            )}
            重载外部 MCP
          </SecondaryButton>
        </div>
        {externalServers.length === 0 ? (
          <p className="mt-2 text-[11px] text-slate-400">
            尚未挂载外部 MCP Server。可在 config/tools.yaml 的 external_mcp_servers 中配置 http 或 stdio 服务，连接后工具将自动以 ext__&lt;id&gt;__&lt;tool&gt; 命名空间提供给数字员工与本地 CLI。
          </p>
        ) : (
          <div className="mt-2.5 space-y-2">
            {externalServers.map((srv) => (
              <div
                key={srv.id}
                className="rounded-lg border border-slate-200 bg-white px-3 py-2"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span
                      className={cn(
                        "h-2 w-2 rounded-full",
                        srv.connected
                          ? "bg-emerald-500"
                          : srv.enabled
                            ? "bg-rose-500"
                            : "bg-slate-300",
                      )}
                    />
                    <span className="font-mono text-xs font-medium text-slate-700">
                      {srv.id}
                    </span>
                    <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] text-slate-500">
                      {srv.transport}
                    </span>
                    {srv.readonlySafe ? (
                      <span className="rounded bg-sky-50 px-1.5 py-0.5 text-[10px] text-sky-700">
                        只读可用
                      </span>
                    ) : null}
                  </div>
                  <span className="text-[10.5px] text-slate-500">
                    {srv.connected ? `${srv.toolCount} 个工具` : srv.enabled ? "连接失败" : "已停用"}
                  </span>
                </div>
                {srv.error ? (
                  <p className="mt-1 text-[11px] text-rose-600">{srv.error}</p>
                ) : null}
                {srv.tools.length > 0 ? (
                  <p className="mt-1 truncate font-mono text-[10px] text-slate-400" title={srv.tools.join(", ")}>
                    {srv.tools.slice(0, 6).join(" · ")}
                    {srv.tools.length > 6 ? ` 等共 ${srv.tools.length} 个` : ""}
                  </p>
                ) : null}
              </div>
            ))}
          </div>
        )}
      </div>
    </SectionCard>
  );
}
