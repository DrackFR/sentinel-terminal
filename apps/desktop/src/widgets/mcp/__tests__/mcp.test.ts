// @vitest-environment jsdom
// MCP pack (parity batch X): the panel reaches the host only through `mcp.manage` (Rule S4), toggles the bridge and
// renders the host's tools, snippets and call log.
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Invoke } from "../../nav/api";
import type { WidgetMountContext } from "../../../registry/contracts";
import { WIDGET_REGISTRATIONS } from "../index";
import { commandSnippet, configSnippet, createMcpApi, mountMcpWith, type McpStatus } from "../panel";

const flush = async (): Promise<void> => {
  for (let i = 0; i < 8; i++) await Promise.resolve();
  await new Promise((r) => setTimeout(r, 0));
};

function status(enabled: boolean): McpStatus {
  return {
    enabled,
    ticket_written: enabled,
    ticket_path: "C:\\data\\mcp\\bridge.json",
    data_root: "C:\\Sentinel Data",
    server_command: "C:\\Program Files\\Sentinel\\sentinel-mcp.exe",
    server_found: true,
    calls_last_minute: 1,
    calls_last_day: 3,
    per_minute: 60,
    per_day: 2000,
    tools: [{ name: "sentinel_market_board", title: "Market board", description: "Boards" }],
    log: enabled ? [{ at: "2026-12-10T15:00:00Z", tool: "sentinel_market_board", outcome: "ok", ms: 12, bytes: 3400 }] : [],
  };
}

function fakeHost() {
  let on = false;
  const calls: { op: string; payload: Record<string, unknown> }[] = [];
  const invoke: Invoke = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
    expect(cmd).toBe("host_utility_call");
    const op = String(args?.["op"]);
    const payload = JSON.parse(String(args?.["payloadJson"])) as Record<string, unknown>;
    calls.push({ op, payload });
    if (payload["action"] === "enable") on = true;
    if (payload["action"] === "disable") on = false;
    return JSON.stringify(status(on)) as T;
  };
  return { invoke, calls };
}

const ctx = { panelId: "p1", commandCode: "MCP" } as unknown as WidgetMountContext;

afterEach(() => {
  document.body.innerHTML = "";
  vi.useRealTimers();
});

describe("MCP panel", () => {
  it("registers the MCP code without a market feed", () => {
    const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes("MCP"));
    expect(reg?.dataFeed).toBe(false);
  });

  it("snippets quote paths with spaces and carry no secret", () => {
    const s = status(true);
    const json = JSON.parse(configSnippet(s)) as { mcpServers: { sentinel: { command: string; args: string[] } } };
    expect(json.mcpServers.sentinel.command).toBe(s.server_command);
    expect(json.mcpServers.sentinel.args).toEqual(["--data-root", s.data_root]);
    expect(commandSnippet(s)).toBe('"C:\\Program Files\\Sentinel\\sentinel-mcp.exe" --data-root "C:\\Sentinel Data"');
    expect(configSnippet(s)).not.toContain("bridge.json");
  });

  it("shows the status, toggles the bridge through mcp.manage and lists tools and calls", async () => {
    const host = fakeHost();
    const el = document.createElement("div");
    document.body.append(el);
    const panel = mountMcpWith(el, ctx, createMcpApi(host.invoke));
    await flush();
    expect(host.calls[0]).toEqual({ op: "mcp.manage", payload: { action: "status" } });
    const toggle = el.querySelector<HTMLButtonElement>(".mcp__toggle")!;
    expect(toggle.textContent).toBe("Turn on");
    expect(el.textContent).toContain("Off");
    expect(el.textContent).toContain("sentinel_market_board");
    expect(el.textContent).toContain("No bridge calls yet");
    toggle.click();
    await flush();
    expect(host.calls.at(-1)).toEqual({ op: "mcp.manage", payload: { action: "enable" } });
    expect(toggle.textContent).toBe("Turn off");
    expect(el.textContent).toContain("Written");
    expect(el.querySelector(".mcp__code")?.textContent).toContain("--data-root");
    toggle.click();
    await flush();
    expect(host.calls.at(-1)?.payload).toEqual({ action: "disable" });
    panel.unmount();
    expect(el.children.length).toBe(0);
  });

  it("shows the host-offline text when the host does not answer", async () => {
    const invoke: Invoke = async () => {
      throw { kind: "host", detail: { code: "HOST_UNAVAILABLE" } };
    };
    const el = document.createElement("div");
    const panel = mountMcpWith(el, ctx, createMcpApi(invoke));
    await flush();
    expect(el.querySelector(".nav__status")?.textContent).toBe("Data host offline.");
    panel.unmount();
  });
});
