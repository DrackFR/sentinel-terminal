// Core navigation pack (batch F): HELP, CMD, CHANGE, SET, CONNECT, AL, NOTE, CALC, SECF.
// Every durable value (history, notes, alerts, the personal-use switch) lives in the host (Rule S4)
// and reaches the panel through `NavApi`; a panel shows `—` or an empty state when the host has
// nothing, never a made-up value.
import { Button, DataTable, EmptyState, Select, Switch, TextInput, type Column } from "../../ui";
import { h } from "../../ui/types";
import { COMMANDS, type CommandSpec } from "../../command-bar/catalog";
import { KEY_MAP } from "../../shell/HelpSheet";
import { getWorkspaceBridge } from "../../shell/workspace-bridge";
import type { OpenFunctionTarget } from "../../registry/contracts";
import type { FreshnessMeta } from "../../shell/FreshnessBadge";
import { getLogger } from "../../telemetry/logger";
import {
  errorCode,
  errorText,
  parseEntry,
  type Alert,
  type AlertCondition,
  type AlertsAnswer,
  type AppSettings,
  type ChangelogEntry,
  type CommandInfo,
  type NavApi,
  type SecurityHit,
  type StateEntry,
} from "./api";
import { CalcError, FUNCTIONS, evaluate, formatResult } from "./calc";
import "./nav.css";

const log = getLogger("widgets.nav");

/** What a nav panel needs from its mount context (a subset of WidgetMountContext). */
export interface NavContext {
  readonly commandCode: string;
  readonly canonicalFigi?: string;
  readonly symbolDisplay?: string;
  openFunction?(code: string, target?: OpenFunctionTarget): void;
  onFreshnessChange?(meta: FreshnessMeta): void;
}

export interface NavPanel {
  unmount(): void;
  setVisible(visible: boolean): void;
}

export const CMD_HISTORY_NS = "cmd.history";
export const CALC_HISTORY_NS = "calc.history";
export const NOTES_NS = "notes";
export const HISTORY_KEY = "recent";
const HISTORY_MAX = 30;
export const NOTE_MAX_CHARS = 64_000;
export const ALERT_POLL_MS = 15_000;

// --- small helpers ------------------------------------------------------------

class Bag {
  private readonly items: (() => void)[] = [];
  add<T extends { destroy(): void }>(c: T): T {
    this.items.push(() => c.destroy());
    return c;
  }
  on(fn: () => void): void {
    this.items.push(fn);
  }
  destroy(): void {
    for (const f of this.items.splice(0)) f();
  }
}

function frame(container: HTMLElement, kind: string): { root: HTMLElement; status: HTMLElement } {
  const root = h("div", `nav nav--${kind}`);
  const status = h("div", "nav__status");
  status.setAttribute("role", "status");
  root.append(status);
  container.append(root);
  return { root, status };
}

function section(title: string): HTMLElement {
  const s = h("section", "nav__section");
  s.append(h("h3", "nav__title", title));
  return s;
}

function kv(rows: readonly (readonly [string, string])[]): HTMLElement {
  const dl = h("dl", "nav__kv");
  for (const [k, v] of rows) dl.append(h("dt", "", k), h("dd", "", v === "" ? "—" : v));
  return dl;
}

const DASH = "—";

function fmtNum(v: number | null | undefined, dp = 2): string {
  return v === null || v === undefined || !Number.isFinite(v) ? DASH : v.toLocaleString("en-US", { minimumFractionDigits: dp, maximumFractionDigits: dp });
}

function fmtTime(iso: string | null | undefined): string {
  if (iso === null || iso === undefined || iso === "") return DASH;
  const t = Date.parse(iso);
  return Number.isFinite(t) ? new Date(t).toISOString().replace("T", " ").slice(0, 19) + " UTC" : DASH;
}

function statusLabel(s: string | undefined): string {
  switch (s) {
    case "Implemented":
      return "Implemented";
    case "BackendOnly":
      return "Backend only";
    case "Planned":
      return "Planned";
    default:
      return DASH;
  }
}

function domainLabel(d: string): string {
  return d.replace(/([a-z])([A-Z])/g, "$1 $2");
}

function fail(status: HTMLElement, err: unknown): void {
  const code = errorCode(err);
  log.warn("nav call failed", { code });
  status.textContent = errorText(code);
  status.dataset["tone"] = "warn";
}

function ok(status: HTMLElement, text: string): void {
  status.textContent = text;
  delete status.dataset["tone"];
}

async function pushHistory<T>(api: NavApi, ns: string, item: T, same: (a: T, b: T) => boolean): Promise<T[]> {
  const cur = parseEntry<{ v: 1; items: T[] }>(await api.stateGet(ns, HISTORY_KEY));
  const items = [item, ...(cur?.items ?? []).filter((x) => !same(x, item))].slice(0, HISTORY_MAX);
  await api.statePut(ns, HISTORY_KEY, { v: 1, items });
  return items;
}

async function readHistory<T>(api: NavApi, ns: string): Promise<T[]> {
  const cur = parseEntry<{ v: 1; items: T[] }>(await api.stateGet(ns, HISTORY_KEY));
  return Array.isArray(cur?.items) ? cur.items : [];
}

// --- HELP / CMD -----------------------------------------------------------------

export interface CatalogRow {
  readonly spec: CommandSpec;
  readonly status: string | undefined;
}

export function catalogRows(info: readonly CommandInfo[] | undefined): CatalogRow[] {
  const byCode = new Map((info ?? []).map((c) => [c.code, c.status]));
  return COMMANDS.map((spec) => ({ spec, status: byCode.get(spec.code) }));
}

export function filterCatalog(rows: readonly CatalogRow[], q: string): CatalogRow[] {
  const needle = q.trim().toLowerCase();
  if (needle === "") return [...rows];
  return rows.filter((r) => {
    const s = r.spec;
    return (
      s.code.toLowerCase().includes(needle) ||
      s.aliases.some((a) => a.toLowerCase().includes(needle)) ||
      s.title.toLowerCase().includes(needle) ||
      s.domain.toLowerCase().includes(needle) ||
      s.keywords.some((k) => k.toLowerCase().includes(needle)) ||
      statusLabel(r.status).toLowerCase() === needle
    );
  });
}

function catalogColumns(): Column<CatalogRow>[] {
  return [
    { id: "code", header: "Code", width: "72px", value: (r) => r.spec.code },
    { id: "title", header: "Description", width: "minmax(160px, 2fr)", value: (r) => r.spec.title },
    { id: "aliases", header: "Aliases", width: "minmax(60px, 1fr)", value: (r) => (r.spec.aliases.length === 0 ? DASH : r.spec.aliases.join(", ")) },
    { id: "domain", header: "Domain", width: "minmax(90px, 1fr)", value: (r) => domainLabel(r.spec.domain) },
    { id: "scope", header: "Scope", width: "70px", value: (r) => r.spec.scope },
    {
      id: "status",
      header: "Status",
      width: "96px",
      value: (r) => statusLabel(r.status),
      tone: (r) => (r.status === "Implemented" ? "up" : r.status === undefined ? "neutral" : "warn"),
    },
  ];
}

function openTarget(ctx: NavContext, spec: CommandSpec): boolean {
  if (ctx.openFunction === undefined) return false;
  if (spec.scope === "security") {
    if (ctx.symbolDisplay === undefined) return false;
    ctx.openFunction(spec.code, { symbolDisplay: ctx.symbolDisplay });
    return true;
  }
  ctx.openFunction(spec.code);
  return true;
}

export function mountCatalogWith(container: HTMLElement, ctx: NavContext, api: NavApi, mode: "help" | "cmd"): NavPanel {
  const bag = new Bag();
  const { root, status } = frame(container, mode);
  let rows: CatalogRow[] = catalogRows(undefined);
  let query = "";
  let selected: string | undefined;
  let recent: string[] = [];
  let alive = true;

  const bar = h("div", "nav__bar");
  const filter = bag.add(
    TextInput({
      value: "",
      size: "sm",
      placeholder: mode === "help" ? "Filter: code, alias, word, status…" : "Filter functions…",
      label: "Filter functions",
      onInput: (v) => {
        query = v;
        render();
      },
    }),
  );
  filter.input.addEventListener("keydown", (ev) => ev.stopPropagation());
  const count = h("span", "nav__muted");
  bar.append(filter.el, count);

  const recentRow = h("div", "nav__chips");
  const table = bag.add(
    DataTable<CatalogRow>({
      columns: catalogColumns(),
      rows: [],
      rowKey: (r) => r.spec.code,
      size: "xs",
      ...(mode === "cmd" ? { groupBy: (r: CatalogRow) => domainLabel(r.spec.domain) } : {}),
      onSelect: (code) => {
        selected = code;
        renderDetail();
      },
      onActivate: (code) => {
        selected = code;
        if (mode === "cmd") void launch(code);
        renderDetail();
      },
    }),
  );
  const detail = h("div", "nav__detail");
  root.append(bar);
  if (mode === "cmd") root.append(recentRow);
  root.append(table.el, detail);

  if (mode === "help") {
    const keys = section("Keyboard shortcuts");
    keys.append(kv(KEY_MAP));
    root.append(keys);
  }

  const launch = async (code: string): Promise<void> => {
    const spec = COMMANDS.find((c) => c.code === code);
    if (spec === undefined) return;
    if (!openTarget(ctx, spec)) {
      ok(status, spec.scope === "security" ? `${code} needs a security: type “TICKER EXCH ${code}”.` : "Opening functions is not available here.");
      return;
    }
    if (mode !== "cmd") return;
    try {
      recent = await pushHistory<string>(api, CMD_HISTORY_NS, code, (a, b) => a === b);
      if (alive) renderRecent();
    } catch (e) {
      if (alive) fail(status, e);
    }
  };

  function renderRecent(): void {
    recentRow.replaceChildren(h("span", "nav__muted", recent.length === 0 ? "No recent functions." : "Recent:"));
    for (const code of recent.slice(0, 12)) {
      const b = h("button", "nav__chip", code);
      b.type = "button";
      b.addEventListener("click", () => void launch(code));
      recentRow.append(b);
    }
  }

  function renderDetail(): void {
    detail.replaceChildren();
    const row = rows.find((r) => r.spec.code === selected);
    if (row === undefined) {
      if (mode === "help") detail.append(h("p", "nav__muted", "Select a function to read its help page."));
      return;
    }
    const s = row.spec;
    const head = h("div", "nav__detail-head");
    head.append(h("strong", "nav__code", s.code), h("span", "", s.title));
    const open = bag.add(
      Button({
        label: `Open ${s.code}`,
        variant: "outline",
        size: "sm",
        disabled: ctx.openFunction === undefined || (s.scope === "security" && ctx.symbolDisplay === undefined),
        title: s.scope === "security" ? `Needs a security: TICKER EXCH ${s.code}` : `Open ${s.code}`,
        onClick: () => void launch(s.code),
      }),
    );
    head.append(open.el);
    detail.append(
      head,
      kv([
        ["Aliases", s.aliases.join(", ")],
        ["Domain", domainLabel(s.domain)],
        ["Scope", s.scope === "security" ? "Needs a security (TICKER EXCH CODE)" : s.scope === "either" ? "With or without a security" : "Global"],
        ["Asset classes", s.assetClasses.join(" ")],
        ["Status", statusLabel(row.status)],
        ["Keywords", s.keywords.join(", ")],
        ["Usage", s.scope === "security" ? `AAPL US ${s.code}` : s.code],
      ]),
    );
  }

  function render(): void {
    const shown = filterCatalog(rows, query);
    table.update({ rows: shown });
    const done = rows.filter((r) => r.status === "Implemented").length;
    count.textContent = `${shown.length} of ${rows.length} functions · ${rows[0]?.status === undefined ? "status —" : `${done} implemented`}`;
    renderDetail();
  }

  render();
  void (async () => {
    try {
      const info = await api.appInfo(false);
      if (!alive) return;
      rows = catalogRows(info.commands);
      ok(status, `Sentinel ${info.version}`);
      render();
    } catch (e) {
      if (alive) fail(status, e);
    }
    if (mode === "cmd") {
      try {
        recent = await readHistory<string>(api, CMD_HISTORY_NS);
      } catch {
        recent = [];
      }
      if (alive) renderRecent();
    }
  })();

  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

// --- CHANGE ---------------------------------------------------------------------

export function mountChangeWith(container: HTMLElement, ctx: NavContext, api: NavApi): NavPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "change");
  let alive = true;
  const body = h("div", "nav__fill");
  root.append(body);
  const cols: Column<ChangelogEntry>[] = [
    { id: "date", header: "Date", width: "92px", value: (r) => r.date },
    { id: "ref", header: "Ref", width: "60px", value: (r) => r.reference },
    { id: "title", header: "Change", width: "minmax(200px, 3fr)", value: (r) => r.title },
    { id: "codes", header: "Functions", width: "minmax(80px, 1fr)", value: (r) => (r.codes.length === 0 ? DASH : r.codes.join(" ")) },
  ];
  void (async () => {
    try {
      const info = await api.appInfo(true);
      if (!alive) return;
      ok(status, `Sentinel ${info.version} · ${info.changelog.length} entries`);
      if (info.changelog.length === 0) {
        body.append(bag.add(EmptyState({ lead: "No change log.", rest: "This build carries no change entries." })).el);
        return;
      }
      const table = bag.add(
        DataTable<ChangelogEntry>({
          columns: cols,
          rows: info.changelog,
          rowKey: (r) => `${r.date}|${r.reference}|${r.title}`,
          size: "xs",
          onActivate: (key) => {
            const e = info.changelog.find((r) => `${r.date}|${r.reference}|${r.title}` === key);
            const code = e?.codes[0];
            if (code !== undefined && ctx.openFunction !== undefined) {
              const spec = COMMANDS.find((c) => c.code === code);
              if (spec !== undefined && spec.scope !== "security") ctx.openFunction(code);
            }
          },
        }),
      );
      body.append(table.el);
    } catch (e) {
      if (alive) fail(status, e);
    }
  })();
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

// --- SET ------------------------------------------------------------------------

export function mountSettingsWith(container: HTMLElement, _ctx: NavContext, api: NavApi, opts: { retryMs?: number } = {}): NavPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "set");
  let alive = true;
  let busy = false;
  const sources = section("Data sources");
  const appearance = section("Appearance");
  const storage = section("Storage");
  root.append(sources, appearance, storage);
  appearance.append(
    kv([
      ["Theme", "UI 2.0 dark (the only theme in this build)"],
      ["Density", "Standard (fixed in this build)"],
    ]),
  );

  const sw = bag.add(
    Switch({
      on: false,
      label: "Personal-use sources (Yahoo, TradingView)",
      disabled: true,
      onChange: (on) => void apply(on),
    }),
  );
  const note = h("p", "nav__muted");
  const restart = bag.add(
    Button({
      label: "Restart data host",
      variant: "outline",
      size: "sm",
      onClick: () => void doRestart(),
    }),
  );
  restart.el.hidden = true;
  sources.append(sw.el, note, restart.el);
  const storeKv = h("div");
  storage.append(storeKv);

  const paint = (s: AppSettings): void => {
    sw.update({ on: s.personal_use_configured, disabled: !s.personal_use_allowed || busy });
    if (!s.personal_use_allowed) {
      note.textContent = "Not available in a distributed build.";
    } else if (s.restart_required) {
      note.textContent = `Saved as ${s.personal_use_configured ? "on" : "off"}; now ${s.personal_use_effective ? "on" : "off"}. Applies after a data host restart.`;
    } else {
      note.textContent = s.personal_use_effective
        ? "On. Personal-use quotes and search are labelled “Personal use” wherever they appear."
        : "Off. Turning it on applies after a data host restart.";
    }
    restart.el.hidden = !s.restart_required;
    storeKv.replaceChildren(
      kv([
        ["Data folder", s.data_root],
        ["Config file", s.config_path ?? ""],
        ["Profile", s.profile],
      ]),
    );
  };

  const load = async (): Promise<void> => {
    try {
      const s = await api.settings();
      if (!alive) return;
      ok(status, "");
      paint(s);
    } catch (e) {
      if (alive) fail(status, e);
    }
  };

  const apply = async (on: boolean): Promise<void> => {
    if (busy) return;
    busy = true;
    try {
      const s = await api.settings(on);
      if (!alive) return;
      busy = false;
      ok(status, "Saved to the host configuration.");
      paint(s);
    } catch (e) {
      busy = false;
      if (alive) {
        fail(status, e);
        await load();
      }
    }
  };

  const doRestart = async (): Promise<void> => {
    try {
      ok(status, "Restarting the data host…");
      restart.update({ disabled: true });
      await api.restartHost();
    } catch (e) {
      restart.update({ disabled: false });
      if (alive) fail(status, e);
      return;
    }
    // The host stops, then starts again: wait for it to answer (bounded).
    const wait = opts.retryMs ?? 1000;
    for (let i = 0; i < 30 && alive; i++) {
      await new Promise((r) => setTimeout(r, wait));
      try {
        const s = await api.settings();
        if (!alive) return;
        restart.update({ disabled: false });
        ok(status, "Data host restarted.");
        paint(s);
        return;
      } catch {
        // still starting
      }
    }
    restart.update({ disabled: false });
    if (alive) fail(status, { kind: "not_ready" });
  };

  void load();
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

// --- CONNECT --------------------------------------------------------------------

export const PERSONAL_USE_PROVIDERS: ReadonlySet<string> = new Set(["yahoo", "tradingview", "youtube"]);

export function mountConnectWith(container: HTMLElement, _ctx: NavContext, api: NavApi): NavPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "connect");
  let alive = true;
  const bar = h("div", "nav__bar");
  bar.append(bag.add(Button({ label: "Refresh", variant: "outline", size: "sm", onClick: () => void load() })).el);
  const hostBox = section("Data host");
  const provBox = section("Providers");
  root.append(bar, hostBox, provBox);

  interface Row {
    id: string;
    region: string;
    classes: string;
    key: string;
    state: string;
    use: string;
  }
  const table = bag.add(
    DataTable<Row>({
      columns: [
        { id: "id", header: "Provider", width: "minmax(90px, 1fr)", value: (r) => r.id },
        { id: "region", header: "Region", width: "70px", value: (r) => r.region },
        { id: "classes", header: "Asset classes", width: "minmax(90px, 1fr)", value: (r) => r.classes },
        { id: "key", header: "Key", width: "90px", value: (r) => r.key },
        { id: "state", header: "Health", width: "90px", value: (r) => r.state, tone: (r) => (r.state === "healthy" || r.state === "Healthy" ? "up" : r.state === DASH ? "neutral" : "warn") },
        { id: "use", header: "Use", width: "100px", value: (r) => r.use },
      ],
      rows: [],
      rowKey: (r) => r.id,
      size: "xs",
    }),
  );
  provBox.append(table.el);

  const load = async (): Promise<void> => {
    const [hs, provs, keys, settings] = await Promise.allSettled([api.hostStatus(), api.providers(), api.listKeys(), api.settings()]);
    if (!alive) return;
    if (hs.status === "fulfilled") {
      hostBox.replaceChildren(
        h("h3", "nav__title", "Data host"),
        kv([
          ["State", hs.value.state],
          ["Vault", hs.value.vaultUnlocked ? "Unlocked" : "Locked"],
          ["Last heartbeat", fmtTime(hs.value.lastHeartbeatUtc)],
          ["Personal use", settings.status === "fulfilled" ? (settings.value.personal_use_effective ? "On" : "Off") : DASH],
        ]),
      );
    } else {
      hostBox.replaceChildren(h("h3", "nav__title", "Data host"), h("p", "nav__muted", "Data host offline."));
    }
    if (provs.status === "fulfilled") {
      const keyed = new Set(keys.status === "fulfilled" ? keys.value.map((k) => k.providerId) : []);
      const rows: Row[] = provs.value.map((p) => ({
        id: p.provider_id,
        region: p.region || DASH,
        classes: p.asset_classes.length === 0 ? DASH : p.asset_classes.join(" "),
        key: !p.byok_required ? "Not needed" : keys.status !== "fulfilled" ? DASH : keyed.has(p.provider_id) ? "Key set" : "Not set",
        state: typeof p.state === "string" ? p.state : DASH,
        use: PERSONAL_USE_PROVIDERS.has(p.provider_id) ? "Personal use" : "Standard",
      }));
      table.update({ rows });
      ok(status, `${rows.length} providers`);
    } else {
      table.update({ rows: [] });
      fail(status, provs.reason);
    }
  };
  void load();
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

// --- AL -------------------------------------------------------------------------

export const CONDITION_LABELS: Record<AlertCondition, string> = {
  price_above: "Price ≥",
  price_below: "Price ≤",
  change_pct_above: "Day change % ≥",
  change_pct_below: "Day change % ≤",
};

export function alertStatusText(a: Alert): string {
  switch (a.status_code) {
    case null:
    case undefined:
      if (a.last_known_at !== null) return "OK";
      return a.state === "triggered" ? DASH : "Waiting for a quote";
    case "NO_SOURCE":
      return "No quote source";
    case "NO_QUOTE":
      return "No quote";
    case "BAD_SYMBOL":
      return "Unknown symbol";
    default:
      return a.status_code;
  }
}

export interface AlertsPanelOptions {
  readonly pollMs?: number;
  readonly setInterval?: (fn: () => void, ms: number) => number;
  readonly clearInterval?: (id: number) => void;
}

export function mountAlertsWith(container: HTMLElement, ctx: NavContext, api: NavApi, opts: AlertsPanelOptions = {}): NavPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "al");
  let alive = true;
  let visible = true;
  let last: AlertsAnswer | undefined;
  const setI = opts.setInterval ?? ((fn, ms) => window.setInterval(fn, ms));
  const clearI = opts.clearInterval ?? ((id) => window.clearInterval(id));

  const banner = h("p", "nav__banner");
  banner.hidden = true;
  const form = h("div", "nav__form");
  const defaultSym = ctx.symbolDisplay?.split(/\s+/) ?? [];
  const ticker = bag.add(TextInput({ value: defaultSym[0] ?? "", size: "sm", label: "Ticker", placeholder: "Ticker" }));
  const exch = bag.add(TextInput({ value: defaultSym[1] ?? "US", size: "sm", label: "Exchange", placeholder: "Exch" }));
  let cond: AlertCondition = "price_above";
  const condSel = bag.add(
    Select<AlertCondition>({
      options: (Object.keys(CONDITION_LABELS) as AlertCondition[]).map((v) => ({ value: v, label: CONDITION_LABELS[v] })),
      value: cond,
      label: "Condition",
      onChange: (v) => {
        cond = v;
      },
    }),
  );
  const threshold = bag.add(TextInput({ value: "", size: "sm", kind: "number", label: "Threshold", placeholder: "Level" }));
  const noteIn = bag.add(TextInput({ value: "", size: "sm", label: "Note", placeholder: "Note (optional)" }));
  const add = bag.add(Button({ label: "Add alert", variant: "primary", size: "sm", onClick: () => void create() }));
  for (const i of [ticker, exch, threshold, noteIn]) {
    i.input.addEventListener("keydown", (ev) => {
      ev.stopPropagation();
      if (ev.key === "Enter") void create();
    });
  }
  form.append(ticker.el, exch.el, condSel.el, threshold.el, noteIn.el, add.el);

  const actions = (a: Alert): HTMLElement => {
    const box = h("span", "nav__actions");
    if (a.state === "triggered") {
      const re = h("button", "nav__link", "Re-arm");
      re.type = "button";
      re.addEventListener("click", () => void run({ action: "rearm", id: a.spec.id }));
      box.append(re);
    }
    const del = h("button", "nav__link", "Delete");
    del.type = "button";
    del.addEventListener("click", () => void run({ action: "delete", id: a.spec.id }));
    box.append(del);
    return box;
  };
  const table = bag.add(
    DataTable<Alert>({
      columns: [
        { id: "sym", header: "Security", width: "minmax(80px, 1fr)", value: (a) => `${a.spec.ticker} ${a.spec.exchange}` },
        { id: "cond", header: "Condition", width: "minmax(110px, 1fr)", value: (a) => `${CONDITION_LABELS[a.spec.condition]} ${fmtNum(a.spec.threshold)}` },
        { id: "state", header: "State", width: "80px", value: (a) => (a.state === "triggered" ? "Triggered" : "Armed"), tone: (a) => (a.state === "triggered" ? "accent" : "neutral") },
        { id: "last", header: "Last", width: "80px", align: "right", value: (a) => (a.last_price === null ? null : fmtNum(a.last_price)) },
        { id: "chg", header: "Chg %", width: "64px", align: "right", value: (a) => (a.last_change_pct === null ? null : `${a.last_change_pct >= 0 ? "+" : ""}${fmtNum(a.last_change_pct)}`), tone: (a) => (a.last_change_pct === null ? "neutral" : a.last_change_pct >= 0 ? "up" : "down") },
        { id: "status", header: "Status", width: "minmax(90px, 1fr)", value: (a) => alertStatusText(a) },
        { id: "when", header: "Triggered", width: "150px", value: (a) => (a.triggered_at === null ? DASH : `${fmtTime(a.triggered_at)} @ ${fmtNum(a.trigger_price)}`) },
        { id: "note", header: "Note", width: "minmax(60px, 1fr)", value: (a) => (a.spec.note === "" ? DASH : a.spec.note) },
        { id: "act", header: "", width: "110px", value: () => null, render: actions },
      ],
      rows: [],
      rowKey: (a) => a.spec.id,
      size: "xs",
    }),
  );
  const empty = h("div", "nav__muted", "No alerts yet. Add a price or day-change alert above; the data host checks it every minute.");
  root.append(banner, form, table.el, empty);

  const paint = (ans: AlertsAnswer): void => {
    last = ans;
    table.update({ rows: ans.alerts });
    empty.hidden = ans.alerts.length > 0;
    table.el.hidden = ans.alerts.length === 0;
    banner.hidden = ans.personal_use;
    banner.textContent = ans.personal_use
      ? ""
      : "No quote source: alerts are kept by the host but not checked until personal-use sources are on (SET).";
    const known = ans.alerts.map((a) => a.last_known_at).filter((t): t is string => t !== null).sort();
    const newest = known[known.length - 1];
    if (newest !== undefined && ctx.onFreshnessChange !== undefined) {
      ctx.onFreshnessChange({ code: "*", sourceProvider: ans.source ?? "yahoo", updatedAtUtc: newest });
    }
    const armed = ans.alerts.filter((a) => a.state === "armed").length;
    ok(status, `${armed} armed · ${ans.alerts.length - armed} triggered${ans.source !== null ? ` · quotes: ${ans.source}${ans.personal_use ? " (Personal use)" : ""}` : ""}`);
  };

  const run = async (req: Parameters<NavApi["alerts"]>[0]): Promise<boolean> => {
    try {
      const ans = await api.alerts(req);
      if (alive) paint(ans);
      return true;
    } catch (e) {
      if (alive) fail(status, e);
      return false;
    }
  };

  const create = async (): Promise<void> => {
    const t = ticker.input.value.trim().toUpperCase();
    const x = exch.input.value.trim().toUpperCase();
    const v = Number(threshold.input.value.trim());
    if (t === "" || x === "" || threshold.input.value.trim() === "" || !Number.isFinite(v)) {
      ok(status, "Enter a ticker, an exchange and a numeric level.");
      status.dataset["tone"] = "warn";
      return;
    }
    const done = await run({
      action: "put",
      alert: { id: "", ticker: t, exchange: x, figi: ctx.canonicalFigi !== undefined && ctx.symbolDisplay === `${t} ${x}` ? ctx.canonicalFigi : null, condition: cond, threshold: v, note: noteIn.input.value.trim() },
    });
    if (done) {
      threshold.input.value = "";
      noteIn.input.value = "";
    }
  };

  void run({ action: "list" });
  const timer = setI(() => {
    if (alive && visible) void run({ action: "list" });
  }, opts.pollMs ?? ALERT_POLL_MS);
  bag.on(() => clearI(timer));
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: (v) => {
      const was = visible;
      visible = v;
      if (v && !was && last !== undefined) void run({ action: "list" });
    },
  };
}

// --- NOTE -----------------------------------------------------------------------

export interface NoteDoc {
  v: 1;
  subject: string;
  text: string;
}

export function noteKeyFor(kind: "security" | "workspace", label: string): string {
  return `${kind === "security" ? "sec" : "ws"}:${label.trim().toUpperCase() === "" ? "GENERAL" : kind === "security" ? label.trim().toUpperCase() : label.trim()}`.slice(0, 256);
}

function currentWorkspaceLabel(): string {
  const snap = getWorkspaceBridge()?.snapshot();
  const tab = snap?.tabs.find((t) => t.id === snap.activeTabId);
  return tab?.title ?? "Workspace";
}

export interface NotesPanelOptions {
  readonly saveDelayMs?: number;
}

export function mountNotesWith(container: HTMLElement, ctx: NavContext, api: NavApi, opts: NotesPanelOptions = {}): NavPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "note");
  let alive = true;
  let entries: StateEntry[] = [];
  let key: string | undefined;
  let dirty = false;
  let timer: number | undefined;

  const layout = h("div", "nav__split");
  const side = h("div", "nav__side");
  const main = h("div", "nav__main");
  layout.append(side, main);
  const bar = h("div", "nav__bar");
  const secIn = bag.add(TextInput({ value: ctx.symbolDisplay ?? "", size: "sm", label: "Security", placeholder: "TICKER EXCH" }));
  const openSec = (): void => {
    const sym = secIn.input.value.trim().toUpperCase();
    if (sym !== "") void open(noteKeyFor("security", sym), sym);
  };
  secIn.input.addEventListener("keydown", (ev) => {
    ev.stopPropagation();
    if (ev.key === "Enter") openSec();
  });
  const newSec = bag.add(Button({ label: "Security note", variant: "outline", size: "sm", onClick: openSec }));
  const newWs = bag.add(
    Button({
      label: "Workspace note",
      variant: "outline",
      size: "sm",
      onClick: () => {
        const label = currentWorkspaceLabel();
        void open(noteKeyFor("workspace", label), label);
      },
    }),
  );
  bar.append(secIn.el, newSec.el, newWs.el);
  const head = h("div", "nav__detail-head");
  const area = h("textarea", "nav__textarea");
  area.maxLength = NOTE_MAX_CHARS;
  area.disabled = true;
  area.placeholder = "Pick or start a note.";
  area.addEventListener("keydown", (ev) => ev.stopPropagation());
  const del = bag.add(Button({ label: "Delete note", variant: "ghost", size: "sm", disabled: true, onClick: () => void remove() }));
  main.append(head, area, del.el);
  root.append(bar, layout);

  const subjectOf = (e: StateEntry): string => parseEntry<NoteDoc>(e)?.subject ?? e.key;

  const renderList = (): void => {
    side.replaceChildren();
    if (entries.length === 0) side.append(h("p", "nav__muted", "No notes yet."));
    for (const e of entries) {
      const b = h("button", `nav__item${e.key === key ? " is-on" : ""}`);
      b.type = "button";
      b.append(h("span", "nav__item-kind", e.key.startsWith("sec:") ? "SEC" : "WS"), h("span", "", subjectOf(e)));
      b.addEventListener("click", () => void open(e.key, subjectOf(e)));
      side.append(b);
    }
  };

  const save = async (): Promise<void> => {
    if (key === undefined || !dirty) return;
    const k = key;
    const subject = head.textContent ?? k;
    const text = area.value;
    dirty = false;
    try {
      if (text.trim() === "") {
        await api.stateDelete(NOTES_NS, k);
      } else {
        await api.statePut(NOTES_NS, k, { v: 1, subject, text } satisfies NoteDoc);
      }
      if (!alive) return;
      entries = await api.stateList(NOTES_NS);
      if (!alive) return;
      renderList();
      const e = entries.find((x) => x.key === k);
      ok(status, e === undefined ? "Empty note removed." : `Saved ${fmtTime(e.updated_at)}`);
    } catch (e) {
      dirty = true;
      if (alive) fail(status, e);
    }
  };

  const flush = (): void => {
    if (timer !== undefined) window.clearTimeout(timer);
    timer = undefined;
    void save();
  };

  area.addEventListener("input", () => {
    dirty = true;
    ok(status, "Editing…");
    if (timer !== undefined) window.clearTimeout(timer);
    timer = window.setTimeout(() => {
      timer = undefined;
      void save();
    }, opts.saveDelayMs ?? 800);
  });
  area.addEventListener("blur", flush);

  const open = async (k: string, subject: string): Promise<void> => {
    flush();
    key = k;
    head.textContent = subject;
    area.disabled = false;
    del.update({ disabled: false });
    const e = entries.find((x) => x.key === k);
    area.value = parseEntry<NoteDoc>(e)?.text ?? "";
    ok(status, e === undefined ? "New note: it is saved as you type." : `Saved ${fmtTime(e.updated_at)}`);
    renderList();
    area.focus();
  };

  const remove = async (): Promise<void> => {
    if (key === undefined) return;
    const k = key;
    if (timer !== undefined) window.clearTimeout(timer);
    timer = undefined;
    dirty = false;
    try {
      await api.stateDelete(NOTES_NS, k);
      entries = await api.stateList(NOTES_NS);
      if (!alive) return;
      key = undefined;
      head.textContent = "";
      area.value = "";
      area.disabled = true;
      del.update({ disabled: true });
      renderList();
      ok(status, "Note deleted.");
    } catch (e) {
      if (alive) fail(status, e);
    }
  };

  void (async () => {
    try {
      entries = await api.stateList(NOTES_NS);
      if (!alive) return;
      renderList();
      ok(status, `${entries.length} notes`);
      if (ctx.symbolDisplay !== undefined) {
        const k = noteKeyFor("security", ctx.symbolDisplay);
        if (entries.some((e) => e.key === k)) await open(k, ctx.symbolDisplay.toUpperCase());
      }
    } catch (e) {
      if (alive) fail(status, e);
    }
  })();

  return {
    unmount: () => {
      flush();
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: (v) => {
      if (!v) flush();
    },
  };
}

// --- CALC -----------------------------------------------------------------------

export interface CalcLine {
  expr: string;
  result: string;
}

export function mountCalcWith(container: HTMLElement, _ctx: NavContext, api: NavApi): NavPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "calc");
  let alive = true;
  let ans: number | undefined;
  let history: CalcLine[] = [];

  const input = bag.add(TextInput({ value: "", size: "md", label: "Expression", placeholder: "e.g. chg(48.2, 51.9) · cagr(100, 180, 5) · 2.5k * 3%" }));
  const out = h("div", "nav__result", DASH);
  const hist = section("History");
  const histList = h("div", "nav__history");
  hist.append(histList);
  const ref = section("Functions");
  ref.append(
    kv([
      ...FUNCTIONS.map((f) => [`${f.name}(${f.args})`, f.help] as const),
      ["Numbers", "1_000, 2.5k, 3m, 1.2b, 4t; pi, e; ans = last result"],
      ["Operators", "+ − × / ^, parentheses; x% means x/100"],
    ]),
  );
  root.append(input.el, out, hist, ref);

  const renderHistory = (): void => {
    histList.replaceChildren();
    if (history.length === 0) histList.append(h("p", "nav__muted", "No calculations yet."));
    for (const line of history) {
      const b = h("button", "nav__history-row");
      b.type = "button";
      b.append(h("span", "", line.expr), h("span", "nav__muted", `= ${line.result}`));
      b.addEventListener("click", () => {
        input.input.value = line.expr;
        input.input.focus();
      });
      histList.append(b);
    }
  };

  const run = async (): Promise<void> => {
    const expr = input.input.value.trim();
    if (expr === "") return;
    let v: number;
    try {
      v = evaluate(expr, ans === undefined ? {} : { ans });
    } catch (e) {
      out.textContent = e instanceof CalcError ? e.message : "Could not evaluate.";
      out.dataset["tone"] = "warn";
      return;
    }
    ans = v;
    const result = formatResult(v);
    out.textContent = result;
    delete out.dataset["tone"];
    try {
      history = await pushHistory<CalcLine>(api, CALC_HISTORY_NS, { expr, result }, (a, b) => a.expr === b.expr);
      if (alive) {
        renderHistory();
        ok(status, "");
      }
    } catch (e) {
      if (alive) fail(status, e);
    }
  };

  input.input.addEventListener("keydown", (ev) => {
    ev.stopPropagation();
    if (ev.key === "Enter") void run();
  });

  renderHistory();
  void (async () => {
    try {
      history = await readHistory<CalcLine>(api, CALC_HISTORY_NS);
      if (alive) renderHistory();
    } catch (e) {
      if (alive) fail(status, e);
    }
  })();

  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

// --- SECF -----------------------------------------------------------------------

export function mountSecfWith(container: HTMLElement, ctx: NavContext, api: NavApi, opts: { debounceMs?: number } = {}): NavPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "secf");
  let alive = true;
  let seq = 0;
  let timer: number | undefined;
  let hits: SecurityHit[] = [];

  const input = bag.add(TextInput({ value: "", size: "md", label: "Find a security", placeholder: "Ticker (PETR4 B3, AAPL US) or name" }));
  const note = h("p", "nav__muted");
  const keyOf = (r: SecurityHit): string => `${r.ticker}|${r.exchange}`;
  const openHit = (r: SecurityHit, code: string): void => {
    if (ctx.openFunction === undefined) {
      ok(status, "Opening functions is not available here.");
      return;
    }
    ctx.openFunction(code, { symbolDisplay: `${r.ticker} ${r.exchange}` });
  };
  const btns = (r: SecurityHit): HTMLElement => {
    const box = h("span", "nav__actions");
    for (const code of ["DES", "G"]) {
      const b = h("button", "nav__link", code);
      b.type = "button";
      b.addEventListener("click", () => openHit(r, code));
      box.append(b);
    }
    return box;
  };
  const table = bag.add(
    DataTable<SecurityHit>({
      columns: [
        { id: "ticker", header: "Ticker", width: "80px", value: (r) => r.ticker },
        { id: "exch", header: "Exch", width: "56px", value: (r) => r.exchange },
        { id: "name", header: "Name", width: "minmax(140px, 2fr)", value: (r) => (r.name === "" ? DASH : r.name) },
        { id: "class", header: "Class", width: "56px", value: (r) => r.asset_class || DASH },
        { id: "source", header: "Source", width: "110px", value: (r) => (r.source === "identity" ? "Identity" : `${r.source} · Personal use`) },
        { id: "open", header: "", width: "80px", value: () => null, render: btns },
      ],
      rows: [],
      rowKey: keyOf,
      size: "xs",
      onActivate: (k) => {
        const r = hits.find((x) => keyOf(x) === k);
        if (r !== undefined) openHit(r, "DES");
      },
    }),
  );
  root.append(input.el, note, table.el);

  const search = async (q: string): Promise<void> => {
    const mine = ++seq;
    if (q.trim().length < 1) {
      hits = [];
      table.update({ rows: [] });
      ok(status, "");
      return;
    }
    try {
      const ans = await api.search(q.trim());
      if (!alive || mine !== seq) return;
      hits = ans.hits;
      table.update({ rows: hits });
      note.textContent = ans.personal_use ? "" : "Name search needs personal-use sources (SET). Ticker lookup works through the identity service.";
      ok(status, hits.length === 0 ? "No match." : `${hits.length} matches`);
    } catch (e) {
      if (alive && mine === seq) fail(status, e);
    }
  };

  input.input.addEventListener("keydown", (ev) => {
    ev.stopPropagation();
    if (ev.key === "Enter") {
      if (timer !== undefined) window.clearTimeout(timer);
      timer = undefined;
      void search(input.input.value);
    }
  });
  input.input.addEventListener("input", () => {
    if (timer !== undefined) window.clearTimeout(timer);
    timer = window.setTimeout(() => {
      timer = undefined;
      void search(input.input.value);
    }, opts.debounceMs ?? 350);
  });
  bag.on(() => {
    if (timer !== undefined) window.clearTimeout(timer);
  });

  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

