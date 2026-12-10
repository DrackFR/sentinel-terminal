// MCP (parity batch X; PersonalBB `mcp.ts`): setup panel of Sentinel's MCP bridge. It shows whether the bridge is
// on, turns it on or off (the host writes or removes its per-session ticket), gives ready-to-copy client
// configuration for the `sentinel-mcp` stdio server, lists the read-only tools, and shows the host's log of recent
// bridge calls (tool, outcome, time; never argument values). Rule S4: every value comes from the host's
// `mcp.manage`; the app never edits a client's configuration file, the user copies the snippet.
import { invoke } from "@tauri-apps/api/core";
import { DataTable } from "../../ui";
import type { WidgetMountContext } from "../../registry/contracts";
import { getLogger } from "../../telemetry/logger";
import { errorCode, errorText, type Invoke } from "../nav/api";
import "../nav/nav.css";
import "../tools/tools.css";
import "./mcp.css";

const log = getLogger("widgets.mcp");
const DASH = "—";
export const REFRESH_MS = 10_000;

export interface McpTool {
  name: string;
  title: string;
  description: string;
}

export interface McpLogRow {
  at: string;
  tool: string;
  outcome: string;
  ms: number;
  bytes: number;
  /** SHA-256 of the call's arguments (never their values); absent from older hosts. */
  args_sha256?: string;
}

export interface McpStatus {
  enabled: boolean;
  ticket_written: boolean;
  ticket_path: string;
  data_root: string;
  server_command: string;
  server_found: boolean;
  calls_last_minute: number;
  calls_last_day: number;
  per_minute: number;
  per_day: number;
  tools: McpTool[];
  log: McpLogRow[];
}

export interface McpApi {
  manage(action: "status" | "enable" | "disable"): Promise<McpStatus>;
}

export function createMcpApi(call: Invoke = invoke): McpApi {
  return {
    manage: async (action) => {
      const text = await call<string>("host_utility_call", { op: "mcp.manage", payloadJson: JSON.stringify({ action }) });
      return JSON.parse(text) as McpStatus;
    },
  };
}

/** The `mcpServers` JSON block most desktop MCP clients read from their configuration file. */
export function configSnippet(s: Pick<McpStatus, "server_command" | "data_root">): string {
  return JSON.stringify({ mcpServers: { sentinel: { command: s.server_command, args: ["--data-root", s.data_root] } } }, null, 2);
}

/** A one-line launch command (for clients configured with a command and its arguments). */
export function commandSnippet(s: Pick<McpStatus, "server_command" | "data_root">): string {
  const q = (x: string): string => (/[\s"]/.test(x) ? `"${x.replace(/"/g, '\\"')}"` : x);
  return `${q(s.server_command)} --data-root ${q(s.data_root)}`;
}

function h<K extends keyof HTMLElementTagNameMap>(tag: K, className = "", ...children: (string | Node)[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (className !== "") el.className = className;
  if (children.length > 0) el.append(...children);
  return el;
}

function btn(label: string, onClick: () => void, cls = "nav__chip"): HTMLButtonElement {
  const b = h("button", cls, label);
  b.type = "button";
  b.addEventListener("click", onClick);
  return b;
}

function fmtTime(iso: string): string {
  const t = Date.parse(iso);
  return Number.isFinite(t) ? new Date(t).toISOString().replace("T", " ").slice(0, 19) + " UTC" : DASH;
}

function row(label: string, value: string | Node, tone?: "up" | "warn"): HTMLElement {
  const v = h("span", "mcp__value", value);
  if (tone !== undefined) v.dataset["tone"] = tone;
  return h("div", "mcp__row", h("span", "nav__muted", label), v);
}

export function mountMcpWith(container: HTMLElement, _ctx: WidgetMountContext, api: McpApi): { unmount(): void; setVisible(visible: boolean): void } {
  const root = h("div", "nav tools mcp");
  const status = h("div", "nav__status");
  status.setAttribute("role", "status");
  const lead = h(
    "p",
    "mcp__lead",
    h("strong", "", "Sentinel MCP bridge. "),
    h(
      "span",
      "nav__muted",
      "A local stdio server (sentinel-mcp) lets an MCP client on this computer read Sentinel's data through a closed list of read-only tools. It talks only to this running app, as its least-privileged role; it never sees your keys, your portfolio or your own estimates. Off by default.",
    ),
  );
  const toggle = btn("Turn on", () => void flip(), "nav__chip mcp__toggle");
  const refresh = btn("Refresh", () => void load("status"), "nav__link");
  const facts = h("div", "mcp__facts");
  const snippetJson = h("pre", "mcp__code");
  const snippetCmd = h("pre", "mcp__code");
  let current: McpStatus | undefined;
  const copy = (get: () => string): HTMLButtonElement =>
    btn("Copy", () => {
      const text = get();
      if (text === "") return;
      void navigator.clipboard?.writeText(text).then(
        () => ((status.textContent = "Copied."), delete status.dataset["tone"]),
        () => ((status.textContent = "Could not copy."), (status.dataset["tone"] = "warn")),
      );
    }, "nav__link");
  const setup = h(
    "div",
    "mcp__setup",
    h("h4", "mcp__h", "Client configuration"),
    h("p", "nav__muted", "Desktop MCP clients: add this entry to the mcpServers block of the client's configuration file, then restart the client."),
    snippetJson,
    copy(() => (current ? configSnippet(current) : "")),
    h("p", "nav__muted", "Clients configured with a launch command:"),
    snippetCmd,
    copy(() => (current ? commandSnippet(current) : "")),
  );
  const tools = DataTable<McpTool>({
    columns: [
      { id: "name", header: "Tool", width: "200px", value: (r) => r.name },
      { id: "title", header: "Title", width: "180px", value: (r) => r.title },
      { id: "desc", header: "What it reads", width: "minmax(200px, 1fr)", value: (r) => r.description },
    ],
    rows: [],
    rowKey: (r) => r.name,
    size: "xs",
  });
  const calls = DataTable<McpLogRow>({
    columns: [
      { id: "at", header: "Time", width: "170px", value: (r) => fmtTime(r.at) },
      { id: "tool", header: "Tool", width: "minmax(160px, 1fr)", value: (r) => r.tool },
      { id: "outcome", header: "Outcome", width: "140px", value: (r) => r.outcome, tone: (r) => (r.outcome === "ok" ? "neutral" : "warn") },
      { id: "ms", header: "ms", width: "70px", align: "right", value: (r) => r.ms },
      { id: "bytes", header: "Bytes", width: "90px", align: "right", value: (r) => r.bytes },
      { id: "args", header: "Args hash", width: "90px", value: (r) => (r.args_sha256 ? r.args_sha256.slice(0, 8) : "—") },
    ],
    rows: [],
    rowKey: (r) => `${r.at}|${r.tool}|${r.ms}|${r.bytes}`,
    size: "xs",
  });
  const logEmpty = h("p", "nav__muted", "No bridge calls yet in this session.");
  root.append(
    status,
    lead,
    h("div", "nav__form", toggle, refresh),
    facts,
    setup,
    h("h4", "mcp__h", "Read-only tools"),
    tools.el,
    h("h4", "mcp__h", "Recent calls"),
    logEmpty,
    calls.el,
  );
  container.append(root);

  let alive = true;
  let visible = true;
  let busy = false;

  const render = (s: McpStatus): void => {
    current = s;
    toggle.textContent = s.enabled ? "Turn off" : "Turn on";
    toggle.dataset["on"] = String(s.enabled);
    facts.replaceChildren(
      row("Bridge", s.enabled ? "On" : "Off", s.enabled ? "up" : undefined),
      row("Ticket for this session", s.ticket_written ? "Written" : s.enabled ? "Pending (host starting)" : "None", s.enabled && !s.ticket_written ? "warn" : undefined),
      row("Server binary", s.server_found ? s.server_command : `${s.server_command} (not found next to the host)`, s.server_found ? undefined : "warn"),
      row("Data root", s.data_root || DASH),
      row("Calls", `${s.calls_last_minute} / ${s.per_minute} per minute · ${s.calls_last_day} / ${s.per_day} per day`),
    );
    snippetJson.textContent = configSnippet(s);
    snippetCmd.textContent = commandSnippet(s);
    tools.update({ rows: s.tools });
    calls.update({ rows: s.log });
    logEmpty.hidden = s.log.length > 0;
  };

  const load = async (action: "status" | "enable" | "disable"): Promise<void> => {
    if (busy) return;
    busy = true;
    try {
      const s = await api.manage(action);
      if (!alive) return;
      render(s);
      status.textContent = action === "enable" ? "Bridge on." : action === "disable" ? "Bridge off: the ticket was removed." : "";
      delete status.dataset["tone"];
    } catch (err) {
      if (!alive) return;
      const code = errorCode(err);
      log.warn("mcp.manage failed", { code });
      status.textContent = errorText(code);
      status.dataset["tone"] = "warn";
    } finally {
      busy = false;
    }
  };
  const flip = (): Promise<void> => load(current?.enabled === true ? "disable" : "enable");

  void load("status");
  const timer = setInterval(() => {
    if (visible) void load("status");
  }, REFRESH_MS);

  return {
    unmount(): void {
      alive = false;
      clearInterval(timer);
      tools.destroy();
      calls.destroy();
      root.remove();
    },
    setVisible(v: boolean): void {
      visible = v;
      if (v) void load("status");
    },
  };
}
