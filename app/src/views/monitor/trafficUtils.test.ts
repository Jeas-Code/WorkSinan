import { describe, expect, it } from "vitest";
import type { TrafficLogEntry } from "../../lib/types";
import {
  buildWebIngestEndpoint,
  clientTypeBadgeMeta,
  filterTrafficLogs,
  formatBytes,
  isProxyRoute,
  matchActiveModelForTool,
  routeBadgeMeta,
} from "./trafficUtils";

function makeEntry(overrides: Partial<TrafficLogEntry>): TrafficLogEntry {
  return {
    id: "1",
    recordedAt: "2026-12-09 11:10:00",
    toolKey: "claude_cli",
    toolName: "Claude Code",
    pid: 1234,
    processName: "claude",
    protocol: "TCP4",
    localIp: "172.19.0.1",
    localPort: 54321,
    remoteIp: "104.18.32.47",
    remotePort: 443,
    remoteHost: "api.anthropic.com",
    serviceLabel: "Anthropic",
    routeType: "tun_proxy",
    routeDetail: "TUN 代理 (utun8 · 172.19.0.1)",
    state: "ESTABLISHED",
    active: true,
    bytesIn: 2048,
    bytesOut: 1024,
    totalBytes: 3072,
    deltaBytes: 512,
    ...overrides,
  };
}

describe("trafficUtils", () => {
  it("formats byte sizes cleanly across units", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.50 KB");
    expect(formatBytes(15 * 1024)).toBe("15.0 KB");
    expect(formatBytes(2.5 * 1024 * 1024)).toBe("2.50 MB");
    expect(formatBytes(1.25 * 1024 * 1024 * 1024)).toBe("1.25 GB");
  });

  it("classifies route badges and proxy routes", () => {
    expect(routeBadgeMeta("proxy").label).toBe("本地代理");
    expect(routeBadgeMeta("tun_proxy").label).toBe("TUN 代理");
    expect(routeBadgeMeta("direct").label).toBe("直连");
    expect(routeBadgeMeta("local").label).toBe("本机回环");
    expect(isProxyRoute("proxy")).toBe(true);
    expect(isProxyRoute("tun_proxy")).toBe(true);
    expect(isProxyRoute("direct")).toBe(false);
  });

  it("filters logs by tool, route, active status, and keyword", () => {
    const logs: TrafficLogEntry[] = [
      makeEntry({ id: "1", toolKey: "claude_cli", routeType: "tun_proxy", active: true }),
      makeEntry({
        id: "2",
        toolKey: "codex_cli",
        toolName: "Codex CLI",
        remoteHost: "api.openai.com",
        serviceLabel: "OpenAI",
        routeType: "direct",
        active: true,
      }),
      makeEntry({
        id: "3",
        toolKey: "codex_cli",
        toolName: "Codex CLI",
        remoteHost: "127.0.0.1",
        routeType: "local",
        active: false,
      }),
    ];

    expect(
      filterTrafficLogs(logs, {
        toolKey: null,
        route: "proxy",
        activeOnly: false,
        keyword: "",
      }).map((e) => e.id),
    ).toEqual(["1"]);

    expect(
      filterTrafficLogs(logs, {
        toolKey: "codex_cli",
        route: "all",
        activeOnly: true,
        keyword: "",
      }).map((e) => e.id),
    ).toEqual(["2"]);

    expect(
      filterTrafficLogs(logs, {
        toolKey: null,
        route: "all",
        activeOnly: false,
        keyword: "openai",
      }).map((e) => e.id),
    ).toEqual(["2"]);
  });

  it("classifies clientType badges, web ingest endpoint, and isolates web vs non-web model hints", () => {
    expect(clientTypeBadgeMeta("web").label).toBe("Web 端");
    expect(clientTypeBadgeMeta("desktop").label).toBe("桌面端");
    expect(clientTypeBadgeMeta("cli").label).toBe("CLI");
    expect(buildWebIngestEndpoint("http://localhost:18766/")).toBe(
      "http://localhost:18766/ingest/web",
    );

    const hints = [
      {
        appKey: "gemini",
        appName: "Gemini CLI",
        clientType: "cli",
        model: "gemini-3-flash",
        providerName: "Google",
        source: "session_log",
        lastSeenAt: "2026-12-09 13:00:00",
      },
      {
        appKey: "gemini_web",
        appName: "Gemini (Web)",
        clientType: "web",
        model: "gemini-2.5-pro",
        providerName: "浏览器 Web",
        source: "web_ingest",
        lastSeenAt: "2026-12-09 13:01:00",
      },
    ];
    expect(
      matchActiveModelForTool("gemini_web", "Gemini / Google AI (Web)", hints)
        ?.model,
    ).toBe("gemini-2.5-pro");
    expect(
      matchActiveModelForTool("gemini_desktop", "Gemini", hints)?.model,
    ).toBe("gemini-3-flash");
  });
});
