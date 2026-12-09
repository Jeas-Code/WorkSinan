import type {
  ActiveModelHint,
  GatewayClientType,
  GatewayRequestLog,
  GatewayRoute,
  TrafficLogEntry,
  TrafficRouteType,
} from "../../lib/types";

export type RouteFilter = "all" | "proxy" | "direct" | "local";
export type GatewaySourceFilter =
  | "all"
  | "gateway"
  | "session_log"
  | "web_ingest";
export type ClientTypeFilter = "all" | "cli" | "desktop" | "web";

export interface TrafficLogFilterOptions {
  toolKey: string | null;
  route: RouteFilter;
  activeOnly: boolean;
  keyword: string;
}

export interface GatewayLogFilterOptions {
  appKey: string | null;
  source: GatewaySourceFilter;
  clientType: ClientTypeFilter;
  model: string | null;
  keyword: string;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  if (idx === 0) return `${Math.round(value)} B`;
  const digits = value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${units[idx]}`;
}

export function formatCompactTokens(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "0";
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(2)}M`;
  if (tokens >= 10_000) return `${(tokens / 1_000).toFixed(1)}K`;
  return tokens.toLocaleString();
}

export function formatDurationMs(ms?: number | null): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms) || ms <= 0) {
    return "—";
  }
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export function formatCacheHitRate(
  inputTokens: number,
  cacheReadTokens: number,
): string {
  const denom = inputTokens + cacheReadTokens;
  if (denom <= 0 || cacheReadTokens <= 0) return "0%";
  return `${((cacheReadTokens / denom) * 100).toFixed(1)}%`;
}

export function routeBadgeMeta(routeType: TrafficRouteType): {
  label: string;
  className: string;
} {
  switch (routeType) {
    case "proxy":
      return {
        label: "本地代理",
        className:
          "bg-amber-50 text-amber-700 ring-1 ring-inset ring-amber-200",
      };
    case "tun_proxy":
      return {
        label: "TUN 代理",
        className:
          "bg-violet-50 text-violet-700 ring-1 ring-inset ring-violet-200",
      };
    case "direct":
      return {
        label: "直连",
        className:
          "bg-emerald-50 text-emerald-700 ring-1 ring-inset ring-emerald-200",
      };
    default:
      return {
        label: "本机回环",
        className:
          "bg-slate-100 text-slate-600 ring-1 ring-inset ring-slate-200",
      };
  }
}

export function clientTypeBadgeMeta(clientType: GatewayClientType): {
  label: string;
  className: string;
} {
  switch (clientType) {
    case "web":
      return {
        label: "Web 端",
        className: "bg-sky-50 text-sky-700 ring-1 ring-inset ring-sky-200",
      };
    case "desktop":
      return {
        label: "桌面端",
        className:
          "bg-indigo-50 text-indigo-700 ring-1 ring-inset ring-indigo-200",
      };
    default:
      return {
        label: "CLI",
        className:
          "bg-slate-100 text-slate-700 ring-1 ring-inset ring-slate-200",
      };
  }
}

export function isProxyRoute(routeType: TrafficRouteType): boolean {
  return routeType === "proxy" || routeType === "tun_proxy";
}

export function filterTrafficLogs(
  logs: TrafficLogEntry[],
  filters: TrafficLogFilterOptions,
): TrafficLogEntry[] {
  const kw = filters.keyword.trim().toLowerCase();
  return logs.filter((entry) => {
    if (filters.toolKey && entry.toolKey !== filters.toolKey) return false;
    if (filters.activeOnly && !entry.active) return false;
    if (filters.route === "proxy" && !isProxyRoute(entry.routeType)) {
      return false;
    }
    if (filters.route === "direct" && entry.routeType !== "direct") {
      return false;
    }
    if (filters.route === "local" && entry.routeType !== "local") {
      return false;
    }
    if (kw) {
      const hay = [
        entry.toolName,
        entry.toolKey,
        entry.processName,
        String(entry.pid),
        entry.remoteHost,
        entry.remoteIp,
        String(entry.remotePort),
        entry.localIp,
        entry.serviceLabel ?? "",
        entry.routeDetail,
      ]
        .join(" ")
        .toLowerCase();
      if (!hay.includes(kw)) return false;
    }
    return true;
  });
}

export function filterGatewayLogs(
  logs: GatewayRequestLog[],
  filters: GatewayLogFilterOptions,
): GatewayRequestLog[] {
  const kw = filters.keyword.trim().toLowerCase();
  return logs.filter((entry) => {
    if (filters.appKey && entry.appKey !== filters.appKey) return false;
    if (filters.source !== "all" && entry.source !== filters.source) {
      return false;
    }
    if (
      filters.clientType !== "all" &&
      (entry.clientType || "cli") !== filters.clientType
    ) {
      return false;
    }
    if (filters.model && entry.model !== filters.model) return false;
    if (kw) {
      const hay = [
        entry.appName,
        entry.appKey,
        entry.providerName,
        entry.model,
        entry.upstreamHost,
        entry.requestPath,
        entry.routeDetail,
        String(entry.statusCode),
      ]
        .join(" ")
        .toLowerCase();
      if (!hay.includes(kw)) return false;
    }
    return true;
  });
}

export function buildGatewayEnvSnippet(
  baseUrl: string,
  route: GatewayRoute,
): string {
  const cleanBase = baseUrl.replace(/\/+$/, "");
  const proxyUrl = `${cleanBase}/proxy/${route.appKey}`;
  const envVar = route.envVarHint || "OPENAI_BASE_URL";
  return `export ${envVar}="${proxyUrl}"`;
}

export function buildWebIngestEndpoint(baseUrl: string): string {
  return `${baseUrl.replace(/\/+$/, "")}/ingest/web`;
}

export function matchActiveModelForTool(
  toolKey: string,
  toolName: string,
  hints: ActiveModelHint[],
): ActiveModelHint | null {
  const tk = toolKey.toLowerCase();
  const tn = toolName.toLowerCase();
  const toolIsWeb = tk.endsWith("_web") || tn.includes("(web)");

  // 1. 优先精确匹配 appKey
  for (const h of hints) {
    if (tk === h.appKey.toLowerCase()) {
      return h;
    }
  }

  // 2. 次选模糊匹配，但禁止 Web 端与非 Web 端互相串台
  for (const h of hints) {
    const ak = h.appKey.toLowerCase();
    const hintIsWeb = ak.endsWith("_web") || h.clientType === "web";
    if (toolIsWeb !== hintIsWeb) continue;
    if (tk.includes(ak) || tn.includes(ak)) {
      return h;
    }
  }
  return null;
}
