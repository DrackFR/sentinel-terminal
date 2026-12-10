// Shell and tools pack (batch I, PersonalBB parity): FAV, RTN, SNAP, CLOCK, IMPORT, XL, FLDS, GLIB,
// WL, MKT. Every durable value (favourites, routines, the chart library, watchlists, snapshots,
// exports, imported prices) is host-owned (Rule S4) and reaches the panel through `ToolsApi` or the
// C4 user-state store; a panel shows `—` or an empty state when the host has nothing.
import { Button, type ButtonProps, DataTable, EmptyState, PanelToolbar, TextInput, fmtDate, fmtNumber, fmtPct, tag, toneOf, type Column } from "../../ui";
import { readEod, type EodRow } from "../core/qm/eod";
import { parseCommandInput } from "../../command-bar/parser";
import { getWorkspaceBridge } from "../../shell/workspace-bridge";
import type { DataHubClient, OpenFunctionTarget, QuoteListDocV1, ResolveIdentityFn, UserStateStore } from "../../registry/contracts";
import type { FreshnessMeta } from "../../shell/FreshnessBadge";
import { getLogger } from "../../telemetry/logger";
import { errorCode, errorText, parseEntry } from "../nav/api";
import { createListsStore } from "../core/qm/lists/doc";
import { MAX_LIST_ITEMS } from "../core/qm/lists/items";
import { createLocalStorageUserState } from "../core/data/user-state";
import { DATASET_INDEX_SNAPSHOT, decodeIndexSnapshot, queryUniverseDataset, type IndexSnapshotRow } from "../monitors/data/datasets";
import type { FieldInfo, ImportResult, MarketClock, SnapshotMeta, TableData, ToolsApi } from "./api";
import { captureTable, openPanels, panelCommand, toTsv, type OpenPanel } from "./capture";
import "../nav/nav.css";
import "./tools.css";

const log = getLogger("widgets.tools");

export interface ToolsContext {
  readonly panelId: string;
  readonly commandCode: string;
  readonly symbolDisplay?: string;
  readonly modifier?: string;
  readonly dataHub?: DataHubClient;
  readonly userState?: UserStateStore;
  readonly resolveIdentity?: ResolveIdentityFn;
  openFunction?(code: string, target?: OpenFunctionTarget): void;
  onFreshnessChange?(meta: FreshnessMeta): void;
}

export interface ToolsPanel {
  unmount(): void;
  setVisible(visible: boolean): void;
}

export const FAV_NS = "fav";
export const FAV_KEY = "list";
export const ROUTINES_NS = "routines";
export const CHART_LIB_NS = "chart.library";
export const CLOCK_NS = "clock";
export const CLOCK_KEY = "markets";
export const MKT_NS = "mkt.board";
export const MKT_KEY = "layout";
export const MAX_FAVS = 50;
export const MAX_WAIT_S = 60;
const DASH = "—";

// --- small helpers ------------------------------------------------------------

/** An element with a class and children (text or nodes). */
function h<K extends keyof HTMLElementTagNameMap>(tag: K, className = "", ...children: (string | Node)[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (className !== "") el.className = className;
  if (children.length > 0) el.append(...children);
  return el;
}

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
  const root = h("div", `nav tools tools--${kind}`);
  const status = h("div", "nav__status");
  status.setAttribute("role", "status");
  root.append(status);
  container.append(root);
  return { root, status };
}

function fail(status: HTMLElement, err: unknown): void {
  const code = errorCode(err);
  log.warn("tools call failed", { code });
  status.textContent = errorText(code);
  status.dataset["tone"] = "warn";
}

function ok(status: HTMLElement, text: string): void {
  status.textContent = text;
  delete status.dataset["tone"];
}

function warn(status: HTMLElement, text: string): void {
  status.textContent = text;
  status.dataset["tone"] = "warn";
}

function btn(label: string, onClick: () => void, cls = "nav__chip"): HTMLButtonElement {
  const b = h("button", cls, label);
  b.type = "button";
  b.addEventListener("click", onClick);
  return b;
}

function field(label: string, value = "", placeholder = ""): { wrap: HTMLElement; input: HTMLInputElement } {
  const wrap = h("label", "tools__field");
  const input = h("input", "tools__input");
  input.value = value;
  input.placeholder = placeholder;
  input.addEventListener("keydown", (ev) => ev.stopPropagation());
  wrap.append(h("span", "nav__muted", label), input);
  return { wrap, input };
}

function select(options: readonly { value: string; label: string }[], value?: string): HTMLSelectElement {
  const s = h("select", "tools__select");
  for (const o of options) {
    const opt = h("option", "", o.label);
    opt.value = o.value;
    s.append(opt);
  }
  if (value !== undefined) s.value = value;
  return s;
}

function fmtTime(iso: string | null | undefined): string {
  if (iso === null || iso === undefined || iso === "") return DASH;
  const t = Date.parse(iso);
  return Number.isFinite(t) ? new Date(t).toISOString().replace("T", " ").slice(0, 16) + " UTC" : DASH;
}

function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

function runLine(line: string): string | undefined {
  const bridge = getWorkspaceBridge();
  if (bridge?.execute === undefined) return "Running commands is not available in this window.";
  return bridge.execute(line);
}

/** A preview row: the row index, then the cells. */
type PRow = (string | null)[];
type Preview = ReturnType<typeof DataTable<PRow>>;

/** A generic preview table of captured text. */
function previewTable(bag: Bag, t: TableData | undefined): Preview {
  const table = bag.add(DataTable<PRow>({ columns: [], rows: [], rowKey: (r) => r[0] ?? "", size: "xs" }));
  setPreview(table, t);
  return table;
}

function setPreview(table: Preview, t: TableData | undefined): void {
  if (t === undefined) {
    table.update({ columns: [], rows: [] });
    return;
  }
  const columns: Column<PRow>[] = t.columns.map((c, i) => ({ id: `c${i}`, header: c, width: "minmax(80px, 1fr)", value: (r) => r[i + 1] ?? null }));
  table.update({ columns, rows: t.rows.slice(0, 200).map((r, i) => [String(i), ...r]) });
}

// --- FAV: favourites ---------------------------------------------------------

export interface FavItem {
  cmd: string;
  label?: string;
}

export interface FavDoc {
  v: 1;
  items: FavItem[];
}

export const DEFAULT_FAVS: readonly FavItem[] = ["TOP", "WEI", "MOST", "GLCO", "QM", "IMAP", "EQS", "ECAL"].map((cmd) => ({ cmd }));

export function parseFavDoc(raw: unknown): FavItem[] | undefined {
  if (raw === null || typeof raw !== "object") return undefined;
  const o = raw as { v?: unknown; items?: unknown };
  if (o.v !== 1 || !Array.isArray(o.items)) return undefined;
  const out: FavItem[] = [];
  for (const it of o.items as unknown[]) {
    if (it === null || typeof it !== "object") continue;
    const x = it as { cmd?: unknown; label?: unknown };
    if (typeof x.cmd !== "string" || x.cmd.trim() === "") continue;
    out.push(typeof x.label === "string" && x.label !== "" ? { cmd: x.cmd.trim(), label: x.label } : { cmd: x.cmd.trim() });
    if (out.length >= MAX_FAVS) break;
  }
  return out;
}

/** A command line FAV/RTN/GLIB can store: something the command bar parses into a function. */
export function checkLine(line: string): string | undefined {
  const r = parseCommandInput(line);
  if (!r.ok) return r.error;
  if (r.value.kind !== "security" && r.value.kind !== "global") return "Only function commands can be saved.";
  return undefined;
}

export function mountFavWith(container: HTMLElement, _ctx: ToolsContext, api: ToolsApi): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "fav");
  let alive = true;
  let items: FavItem[] = [];
  let stored = false;

  const cmd = field("Command line", "", "PETR4 B3 G, WEI, TOP…");
  const label = field("Label (optional)");
  const add = btn("Add", () => void addItem(), "nav__chip tools__primary");
  const list = h("ol", "tools__list");
  root.append(h("div", "nav__form", cmd.wrap, label.wrap, add), h("p", "nav__muted", "Press 1–9 in this panel to run a favourite."), list);

  const save = async (): Promise<void> => {
    try {
      await api.statePut(FAV_NS, FAV_KEY, { v: 1, items } satisfies FavDoc);
      stored = true;
      ok(status, "Saved.");
    } catch (e) {
      fail(status, e);
    }
  };
  const run = (i: number): void => {
    const it = items[i];
    if (it === undefined) return;
    const err = runLine(it.cmd);
    if (err !== undefined) warn(status, err);
    else ok(status, `Ran ${it.cmd}`);
  };
  const render = (): void => {
    list.replaceChildren();
    if (items.length === 0) list.append(h("li", "nav__muted", "No favourites. Add a command line above."));
    items.forEach((it, i) => {
      const row = h("li", "tools__row");
      row.append(
        h("span", "nav__code tools__num", i < 9 ? String(i + 1) : ""),
        btn(it.label ?? it.cmd, () => run(i), "nav__link"),
        h("span", "nav__muted nav__code", it.label !== undefined ? it.cmd : ""),
        h(
          "span",
          "nav__actions",
          btn("↑", () => void move(i, -1)),
          btn("↓", () => void move(i, 1)),
          btn("Rename", () => {
            const name = window.prompt("Label", it.label ?? it.cmd);
            if (name === null) return;
            items[i] = name.trim() === "" || name.trim() === it.cmd ? { cmd: it.cmd } : { cmd: it.cmd, label: name.trim() };
            render();
            void save();
          }),
          btn("Delete", () => {
            items.splice(i, 1);
            render();
            void save();
          }),
        ),
      );
      list.append(row);
    });
  };
  const move = async (i: number, d: number): Promise<void> => {
    const j = i + d;
    if (j < 0 || j >= items.length) return;
    [items[i], items[j]] = [items[j]!, items[i]!];
    render();
    await save();
  };
  const addItem = async (): Promise<void> => {
    const line = cmd.input.value.trim();
    const err = checkLine(line);
    if (err !== undefined) return warn(status, err);
    if (items.length >= MAX_FAVS) return warn(status, `At most ${MAX_FAVS} favourites.`);
    const l = label.input.value.trim();
    items = [...items.filter((x) => x.cmd !== line), l === "" ? { cmd: line } : { cmd: line, label: l }];
    cmd.input.value = "";
    label.input.value = "";
    render();
    await save();
  };
  cmd.input.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") void addItem();
  });
  root.tabIndex = 0;
  root.addEventListener("keydown", (ev) => {
    if (ev.target instanceof HTMLInputElement || ev.ctrlKey || ev.altKey || ev.metaKey) return;
    if (/^[1-9]$/.test(ev.key)) {
      ev.preventDefault();
      ev.stopPropagation();
      run(Number(ev.key) - 1);
    }
  });

  void (async () => {
    try {
      const doc = parseFavDoc(parseEntry<unknown>(await api.stateGet(FAV_NS, FAV_KEY)));
      if (!alive) return;
      stored = doc !== undefined;
      items = doc ?? DEFAULT_FAVS.map((x) => ({ ...x }));
      render();
      ok(status, stored ? "" : "Default favourites (not saved yet).");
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

// --- RTN: routines ---------------------------------------------------------------

export interface RoutineDoc {
  v: 1;
  name: string;
  aliases: string[];
  steps: string[];
}

export const ROUTINE_NAME_RE = /^[A-Z][A-Z0-9_]{0,23}$/;
export const MAX_STEPS = 40;

export type RoutineStep = { kind: "run"; line: string } | { kind: "wait"; seconds: number };

/** Parses a routine script (one step per line, `#` comments, `WAIT n`); errors carry line numbers. */
export function parseRoutine(script: string): { steps: RoutineStep[]; errors: string[] } {
  const steps: RoutineStep[] = [];
  const errors: string[] = [];
  script.split(/\r?\n/).forEach((raw, i) => {
    const line = raw.trim();
    if (line === "" || line.startsWith("#")) return;
    const wait = /^WAIT\s+(\d+(?:\.\d+)?)$/i.exec(line);
    if (wait !== null) {
      const s = Number(wait[1]);
      if (s > MAX_WAIT_S) errors.push(`Line ${i + 1}: WAIT is at most ${MAX_WAIT_S} s.`);
      else steps.push({ kind: "wait", seconds: s });
      return;
    }
    const err = checkLine(line);
    if (err !== undefined) errors.push(`Line ${i + 1}: ${err}`);
    else steps.push({ kind: "run", line });
  });
  if (steps.length > MAX_STEPS) errors.push(`At most ${MAX_STEPS} steps.`);
  return { steps, errors };
}

export function parseRoutineDoc(raw: unknown): RoutineDoc | undefined {
  if (raw === null || typeof raw !== "object") return undefined;
  const o = raw as Partial<RoutineDoc>;
  if (o.v !== 1 || typeof o.name !== "string" || !Array.isArray(o.steps)) return undefined;
  return {
    v: 1,
    name: o.name,
    aliases: Array.isArray(o.aliases) ? o.aliases.filter((a): a is string => typeof a === "string") : [],
    steps: o.steps.filter((s): s is string => typeof s === "string"),
  };
}

/** The routine whose name or alias is `token` (case-insensitive). */
export function findRoutine(docs: readonly RoutineDoc[], token: string): RoutineDoc | undefined {
  const t = token.trim().toUpperCase();
  if (t === "") return undefined;
  return docs.find((d) => d.name === t) ?? docs.find((d) => d.aliases.some((a) => a.toUpperCase() === t));
}

export function mountRtnWith(container: HTMLElement, ctx: ToolsContext, api: ToolsApi, opts: { sleep?: (ms: number) => Promise<void> } = {}): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "rtn");
  let alive = true;
  let docs: RoutineDoc[] = [];
  let running = 0;
  const sleep = opts.sleep ?? ((ms: number) => new Promise<void>((r) => window.setTimeout(r, ms)));

  const side = h("div", "nav__side");
  const name = field("Name", "", "MORNING");
  const aliases = field("Aliases (comma separated)", "", "AM, M");
  const script = h("textarea", "nav__textarea tools__script");
  script.placeholder = "One command per line, e.g.\nWEI\nWAIT 2\nPETR4 B3 G";
  script.addEventListener("keydown", (ev) => ev.stopPropagation());
  const actions = h(
    "div",
    "nav__actions",
    btn("New", () => edit(undefined)),
    btn("Save", () => void saveDoc(), "nav__chip tools__primary"),
    btn("Run", () => void runScript(script.value)),
    btn("Stop", () => {
      running++;
      ok(status, "Stopped.");
    }),
    btn("Delete", () => void del()),
  );
  const main = h("div", "nav__main", h("div", "nav__form", name.wrap, aliases.wrap), script, actions);
  root.append(h("div", "nav__split", side, main));

  const edit = (d: RoutineDoc | undefined): void => {
    name.input.value = d?.name ?? "";
    aliases.input.value = d?.aliases.join(", ") ?? "";
    script.value = d?.steps.join("\n") ?? "";
    renderSide(d?.name);
  };
  const renderSide = (active?: string): void => {
    side.replaceChildren();
    if (docs.length === 0) side.append(h("p", "nav__muted", "No routines yet."));
    for (const d of docs) {
      const b = btn(d.name, () => edit(d), "nav__item");
      if (d.name === active) b.classList.add("is-on");
      if (d.aliases.length > 0) b.append(h("span", "nav__item-kind", d.aliases.join(" ")));
      side.append(b);
    }
  };
  const load = async (): Promise<void> => {
    const entries = await api.stateList(ROUTINES_NS);
    docs = entries.map((e) => parseRoutineDoc(parseEntry<unknown>(e))).filter((d): d is RoutineDoc => d !== undefined);
    docs.sort((a, b) => a.name.localeCompare(b.name));
  };
  const saveDoc = async (): Promise<void> => {
    const n = name.input.value.trim().toUpperCase();
    if (!ROUTINE_NAME_RE.test(n)) return warn(status, "Name: a letter then letters, digits or _ (at most 24).");
    const al = aliases.input.value
      .split(",")
      .map((a) => a.trim().toUpperCase())
      .filter((a) => a !== "");
    if (al.some((a) => !ROUTINE_NAME_RE.test(a))) return warn(status, "Aliases follow the same rule as names.");
    const clash = al.find((a) => docs.some((d) => d.name !== n && (d.name === a || d.aliases.includes(a))));
    if (clash !== undefined) return warn(status, `${clash} is already used by another routine.`);
    const parsed = parseRoutine(script.value);
    if (parsed.errors.length > 0) return warn(status, parsed.errors[0]!);
    if (parsed.steps.length === 0) return warn(status, "Add at least one command.");
    const doc: RoutineDoc = { v: 1, name: n, aliases: al, steps: script.value.split(/\r?\n/).map((l) => l.trim()).filter((l) => l !== "") };
    try {
      await api.statePut(ROUTINES_NS, n, doc);
      await load();
      if (!alive) return;
      edit(docs.find((d) => d.name === n));
      ok(status, `Saved ${n}.`);
    } catch (e) {
      fail(status, e);
    }
  };
  const del = async (): Promise<void> => {
    const n = name.input.value.trim().toUpperCase();
    if (!docs.some((d) => d.name === n)) return;
    try {
      await api.stateDelete(ROUTINES_NS, n);
      await load();
      if (!alive) return;
      edit(undefined);
      ok(status, `Deleted ${n}.`);
    } catch (e) {
      fail(status, e);
    }
  };
  const runScript = async (text: string): Promise<void> => {
    const parsed = parseRoutine(text);
    if (parsed.errors.length > 0) return warn(status, parsed.errors[0]!);
    const mine = ++running;
    let n = 0;
    for (const step of parsed.steps) {
      if (!alive || mine !== running) return;
      if (step.kind === "wait") {
        ok(status, `Waiting ${step.seconds} s…`);
        await sleep(step.seconds * 1000);
        continue;
      }
      const err = runLine(step.line);
      if (err !== undefined) return warn(status, `${step.line}: ${err}`);
      n++;
    }
    if (alive && mine === running) ok(status, `Ran ${n} command${n === 1 ? "" : "s"}.`);
  };

  void (async () => {
    try {
      await load();
      if (!alive) return;
      const hit = findRoutine(docs, ctx.modifier ?? ctx.symbolDisplay?.split(" ")[0] ?? "");
      edit(hit);
      if (hit === undefined) renderSide();
    } catch (e) {
      if (alive) fail(status, e);
    }
  })();

  return {
    unmount: () => {
      alive = false;
      running++;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

// --- SNAP and XL: panel picker -----------------------------------------------------

function panelPicker(ctx: ToolsContext, onChange: (p: OpenPanel | undefined) => void): { el: HTMLElement; current(): OpenPanel | undefined; refresh(): void } {
  let panels: OpenPanel[] = [];
  const sel = select([]);
  sel.addEventListener("change", () => onChange(panels.find((p) => p.id === sel.value)));
  const refresh = (): void => {
    const keep = sel.value;
    panels = openPanels(ctx.panelId);
    sel.replaceChildren();
    if (panels.length === 0) sel.append(h("option", "", "No other panel is open"));
    for (const p of panels) {
      const o = h("option", "", p.label);
      o.value = p.id;
      sel.append(o);
    }
    if (panels.some((p) => p.id === keep)) sel.value = keep;
    onChange(panels.find((p) => p.id === sel.value));
  };
  const el = h("div", "nav__form", h("span", "nav__muted", "Panel"), sel, btn("Refresh", refresh));
  return { el, current: () => panels.find((p) => p.id === sel.value), refresh };
}

// --- SNAP: panel snapshots ----------------------------------------------------------

export function mountSnapWith(container: HTMLElement, ctx: ToolsContext, api: ToolsApi): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "snap");
  let alive = true;
  let items: SnapshotMeta[] = [];
  const picker = panelPicker(ctx, () => undefined);
  const title = field("Title (optional)");
  const take = btn("Take snapshot", () => void snap(), "nav__chip tools__primary");
  const info = h("p", "nav__muted");
  const actions = (m: SnapshotMeta): HTMLElement =>
    h(
      "span",
      "nav__actions",
      btn("View", () => void view(m), "nav__link"),
      btn("Verify", () => void verify(m), "nav__link"),
      btn("CSV", () => void exp(m, "csv"), "nav__link"),
      btn("JSON", () => void exp(m, "json"), "nav__link"),
      btn("Delete", () => void del(m), "nav__link"),
    );
  const table = bag.add(
    DataTable<SnapshotMeta>({
      columns: [
        { id: "id", header: "#", width: "48px", align: "right", value: (r) => r.id },
        { id: "at", header: "Taken", width: "150px", value: (r) => fmtTime(r.created_at) },
        { id: "cmd", header: "Panel", width: "minmax(120px, 1fr)", value: (r) => r.command },
        { id: "title", header: "Title", width: "minmax(100px, 1fr)", value: (r) => r.title || DASH },
        { id: "size", header: "Size", width: "110px", value: (r) => `${r.rows}×${r.cols} · ${fmtBytes(r.bytes)}` },
        { id: "act", header: "", width: "230px", value: () => null, render: actions },
      ],
      rows: [],
      rowKey: (r) => String(r.id),
      size: "xs",
    }),
  );
  const viewHead = h("p", "nav__muted");
  const preview = previewTable(bag, undefined);
  root.append(picker.el, h("div", "nav__form", title.wrap, take), info, table.el, viewHead, preview.el);

  const reload = async (): Promise<void> => {
    const ans = await api.snapshot({ action: "list" });
    if (!alive) return;
    items = ans.items;
    table.update({ rows: items });
    info.textContent = `${items.length} snapshot${items.length === 1 ? "" : "s"} · ${fmtBytes(ans.total_bytes)} · stored by the host with a SHA-256 of each document.`;
  };
  const snap = async (): Promise<void> => {
    const p = picker.current();
    if (p === undefined) return warn(status, "Open the panel to snapshot first.");
    const cap = await captureTable(p);
    if (cap === undefined) return warn(status, "This panel shows no table to capture.");
    try {
      await api.snapshot({ action: "put", command: panelCommand(p), title: title.input.value.trim(), source: cap.via, table: cap.table });
      title.input.value = "";
      await reload();
      ok(status, `Captured ${cap.table.rows.length} rows from ${p.label}.`);
    } catch (e) {
      fail(status, e);
    }
  };
  const view = async (m: SnapshotMeta): Promise<void> => {
    try {
      const ans = await api.snapshot({ action: "get", id: m.id });
      if (!alive || ans.document === null) return;
      const doc = JSON.parse(ans.document) as { columns: string[]; rows: (string | null)[][] };
      setPreview(preview, { columns: doc.columns, rows: doc.rows });
      viewHead.textContent = `#${m.id} ${m.command} · ${fmtTime(m.created_at)} · as captured, never refreshed`;
    } catch (e) {
      fail(status, e);
    }
  };
  const verify = async (m: SnapshotMeta): Promise<void> => {
    try {
      const ans = await api.snapshot({ action: "verify", id: m.id });
      if (ans.verified === true) ok(status, `#${m.id}: SHA-256 matches.`);
      else warn(status, `#${m.id}: the stored document does not match its SHA-256.`);
    } catch (e) {
      fail(status, e);
    }
  };
  const exp = async (m: SnapshotMeta, format: "csv" | "json"): Promise<void> => {
    try {
      const ans = await api.snapshot({ action: "export", id: m.id, format });
      ok(status, ans.path === null ? "Exported." : `Saved ${ans.path}`);
    } catch (e) {
      fail(status, e);
    }
  };
  const del = async (m: SnapshotMeta): Promise<void> => {
    try {
      await api.snapshot({ action: "delete", id: m.id });
      await reload();
      ok(status, `Deleted #${m.id}.`);
    } catch (e) {
      fail(status, e);
    }
  };

  picker.refresh();
  void reload().catch((e: unknown) => alive && fail(status, e));
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: (v) => {
      if (v) picker.refresh();
    },
  };
}

// --- XL: spreadsheet export ---------------------------------------------------------

export function mountXlWith(container: HTMLElement, ctx: ToolsContext, api: ToolsApi, opts: { clipboard?: (text: string) => Promise<void> } = {}): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "xl");
  let alive = true;
  let captured: TableData | undefined;
  let seq = 0;
  const name = field("File name", "", "sentinel-export");
  const head = h("p", "nav__muted");
  const preview = previewTable(bag, undefined);
  const capture = async (p: OpenPanel | undefined): Promise<void> => {
    const mine = ++seq;
    captured = undefined;
    setPreview(preview, undefined);
    if (p === undefined) {
      head.textContent = "Open a panel that shows a table, then pick it here.";
      return;
    }
    const cap = await captureTable(p);
    if (!alive || mine !== seq) return;
    captured = cap?.table;
    setPreview(preview, captured);
    if (name.input.value === "") name.input.value = panelCommand(p).replace(/\s+/g, "-");
    head.textContent = cap === undefined ? `${p.label} shows no table to export.` : `${p.label} · ${cap.table.rows.length} rows × ${cap.table.columns.length} columns (preview: first 200)`;
  };
  const picker = panelPicker(ctx, (p) => void capture(p));
  const write = async (format: "csv" | "tsv"): Promise<void> => {
    if (captured === undefined) return warn(status, "Nothing to export.");
    try {
      const ans = await api.exportTable(name.input.value.trim() || "sentinel-export", format, captured);
      ok(status, `Saved ${ans.rows} rows to ${ans.path ?? ans.folder}`);
      void listFiles();
    } catch (e) {
      fail(status, e);
    }
  };
  const copy = async (): Promise<void> => {
    if (captured === undefined) return warn(status, "Nothing to copy.");
    try {
      await (opts.clipboard ?? ((t: string) => navigator.clipboard.writeText(t)))(toTsv(captured));
      ok(status, "Copied as tab-separated text: paste into a spreadsheet.");
    } catch {
      warn(status, "The clipboard is not available.");
    }
  };
  const files = h("ul", "tools__list");
  const folder = h("p", "nav__muted");
  const listFiles = async (): Promise<void> => {
    try {
      const ans = await api.listExports();
      if (!alive) return;
      folder.textContent = `Exports folder: ${ans.folder}`;
      files.replaceChildren(...(ans.files.length === 0 ? [h("li", "nav__muted", "No exports yet.")] : ans.files.slice(0, 30).map((f) => h("li", "nav__code", `${f.name} · ${fmtBytes(f.bytes)} · ${fmtTime(f.modified)}`))));
    } catch (e) {
      if (alive) fail(status, e);
    }
  };
  root.append(
    picker.el,
    h("div", "nav__form", name.wrap, btn("Save CSV", () => void write("csv"), "nav__chip tools__primary"), btn("Save TSV", () => void write("tsv")), btn("Copy TSV", () => void copy())),
    h("p", "nav__muted", "Excel-ready UTF-8 with BOM; cells starting with = + - @ are written as text."),
    head,
    preview.el,
    folder,
    files,
  );
  picker.refresh();
  void listFiles();
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: (v) => {
      if (v) picker.refresh();
    },
  };
}

// --- CLOCK: world market clocks ----------------------------------------------------

export const PHASE_LABELS: Record<MarketClock["phase"], string> = {
  open: "Open",
  before_open: "Pre-open",
  break: "Break",
  after_close: "Closed",
  weekend: "Weekend",
  holiday: "Holiday",
};

export function localTime(zone: string, now: Date): string {
  try {
    return new Intl.DateTimeFormat("en-GB", { timeZone: zone, hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" }).format(now);
  } catch {
    return DASH;
  }
}

export function mountClockWith(container: HTMLElement, _ctx: ToolsContext, api: ToolsApi, opts: { refreshMs?: number } = {}): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "clock");
  let alive = true;
  let chosen: string[] = [];
  let all: MarketClock[] = [];
  let markets: MarketClock[] = [];
  const grid = h("div", "tools__cards");
  const pick = h("details", "tools__pick");
  pick.append(h("summary", "nav__muted", "Markets shown"));
  root.append(grid, pick);

  const render = (): void => {
    const now = new Date();
    grid.replaceChildren();
    for (const m of markets) {
      const card = h("div", "tools__card");
      card.dataset["phase"] = m.phase;
      card.append(
        h("div", "tools__card-head", h("strong", "", m.name), h("span", "tools__phase", PHASE_LABELS[m.phase])),
        h("div", "tools__clock", localTime(m.zone, now)),
        h("div", "nav__muted", `${m.zone} · UTC${m.utc_offset}`),
        h("div", "nav__muted", m.phase === "open" || m.phase === "break" ? `Closes ${fmtTime(m.next_close)}` : `Opens ${fmtTime(m.next_open)}`),
        h("div", "nav__muted", m.sessions.join(" · ") || DASH),
      );
      if (m.coverage !== "full") card.append(h("div", "nav__banner", `Holiday calendar: ${m.coverage}`));
      grid.append(card);
    }
  };
  const renderPick = (): void => {
    pick.replaceChildren(h("summary", "nav__muted", "Markets shown"));
    const box = h("div", "nav__chips");
    for (const m of all) {
      const l = h("label", "nav__chip");
      const c = h("input");
      c.type = "checkbox";
      c.checked = chosen.length === 0 || chosen.includes(m.id);
      c.addEventListener("change", () => {
        const cur = chosen.length === 0 ? all.map((x) => x.id) : [...chosen];
        chosen = c.checked ? [...cur, m.id] : cur.filter((x) => x !== m.id);
        if (chosen.length === all.length) chosen = [];
        void api.statePut(CLOCK_NS, CLOCK_KEY, { v: 1, markets: chosen }).catch((e: unknown) => fail(status, e));
        void refresh();
      });
      l.append(c, document.createTextNode(` ${m.id}`));
      box.append(l);
    }
    pick.append(box);
  };
  const refresh = async (): Promise<void> => {
    try {
      const ans = await api.clock([]);
      if (!alive) return;
      all = ans.markets;
      markets = chosen.length === 0 ? all : all.filter((m) => chosen.includes(m.id));
      render();
      renderPick();
      ok(status, `Host clock ${fmtTime(ans.now)} · sessions from Sentinel's exchange calendars`);
    } catch (e) {
      if (alive) fail(status, e);
    }
  };
  void (async () => {
    try {
      const saved = parseEntry<{ v: 1; markets: unknown }>(await api.stateGet(CLOCK_NS, CLOCK_KEY));
      if (saved !== undefined && Array.isArray(saved.markets)) chosen = saved.markets.filter((x): x is string => typeof x === "string");
    } catch {
      // first run: all markets
    }
    await refresh();
  })();
  const tick = window.setInterval(render, 1000);
  const poll = window.setInterval(() => void refresh(), opts.refreshMs ?? 60_000);
  bag.on(() => {
    window.clearInterval(tick);
    window.clearInterval(poll);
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

// --- IMPORT: local COTAHIST files -------------------------------------------------

export function parseTickers(text: string): string[] {
  const out: string[] = [];
  for (const t of text.split(/[\s,;]+/)) {
    const u = t.trim().toUpperCase();
    if (/^[A-Z0-9]{4,12}$/.test(u) && !out.includes(u)) out.push(u);
  }
  return out.slice(0, 100);
}

export function mountImportWith(container: HTMLElement, ctx: ToolsContext, api: ToolsApi): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "import");
  let alive = true;
  const folder = h("p", "nav__muted");
  const file = select([]);
  const tickers = h("textarea", "nav__textarea tools__tickers");
  tickers.placeholder = "B3 tickers, e.g. PETR4 VALE3 ITUB4";
  tickers.addEventListener("keydown", (ev) => ev.stopPropagation());
  const results = bag.add(
    DataTable<ImportResult>({
      columns: [
        { id: "t", header: "Ticker", width: "80px", value: (r) => r.ticker },
        { id: "found", header: "In file", width: "70px", align: "right", value: (r) => r.found },
        { id: "w", header: "Written", width: "70px", align: "right", value: (r) => r.written },
        { id: "s", header: "Already stored", width: "100px", align: "right", value: (r) => r.skipped_covered },
        { id: "first", header: "First", width: "100px", value: (r) => r.first ?? DASH },
        { id: "last", header: "Last", width: "100px", value: (r) => r.last ?? DASH },
        { id: "e", header: "Note", width: "minmax(120px, 1fr)", value: (r) => r.error ?? "" },
      ],
      rows: [],
      rowKey: (r) => r.ticker,
      size: "xs",
    }),
  );
  const list = async (): Promise<void> => {
    try {
      const ans = await api.importList();
      if (!alive) return;
      folder.textContent = `Put B3 COTAHIST files (COTAHIST_A2025.ZIP, …) in ${ans.folder}. Sentinel reads them locally; it never downloads them.`;
      file.replaceChildren();
      if (ans.files.length === 0) file.append(h("option", "", "No COTAHIST file in the folder"));
      for (const f of ans.files) {
        const o = h("option", "", `${f.name} · ${fmtBytes(f.bytes)}`);
        o.value = f.name;
        file.append(o);
      }
    } catch (e) {
      if (alive) fail(status, e);
    }
  };
  const resolve = async (t: string): Promise<{ figi: string; ticker: string } | string> => {
    if (ctx.resolveIdentity !== undefined) {
      try {
        const id = await ctx.resolveIdentity({ symbol: t, exchange: "B3" });
        if (id !== null && id !== undefined) return { figi: id.figi, ticker: t };
      } catch {
        // fall through to search
      }
    }
    const hits = (await api.search(t, 5)).hits.filter((x) => x.ticker === t && x.exchange === "B3" && x.figi !== null && x.figi !== undefined && x.figi !== "");
    return hits[0] !== undefined ? { figi: hits[0].figi!, ticker: t } : "no FIGI found";
  };
  const run = async (): Promise<void> => {
    const name = file.value;
    if (!/^COTAHIST_/i.test(name)) return warn(status, "Pick a COTAHIST file first.");
    const ts = parseTickers(tickers.value);
    if (ts.length === 0) return warn(status, "Enter at least one ticker.");
    ok(status, `Resolving ${ts.length} tickers…`);
    const items: { figi: string; ticker: string }[] = [];
    const missing: ImportResult[] = [];
    for (const t of ts) {
      const r = await resolve(t).catch(() => "lookup failed");
      if (typeof r === "string") missing.push({ ticker: t, figi: "", found: 0, written: 0, skipped_covered: 0, first: null, last: null, error: r });
      else items.push(r);
    }
    if (!alive) return;
    if (items.length === 0) {
      results.update({ rows: missing });
      return warn(status, "No ticker could be resolved.");
    }
    ok(status, `Reading ${name}…`);
    try {
      const ans = await api.importRun(name, items);
      if (!alive) return;
      results.update({ rows: [...ans.results, ...missing] });
      const w = ans.results.reduce((s, r) => s + r.written, 0);
      ok(status, `${ans.records.toLocaleString("en-US")} quote records read · ${w} daily bars written (dates already stored are kept).`);
    } catch (e) {
      fail(status, e);
    }
  };
  root.append(folder, h("div", "nav__form", h("span", "nav__muted", "File"), file, btn("Refresh", () => void list())), tickers, h("div", "nav__actions", btn("Import", () => void run(), "nav__chip tools__primary")), results.el);
  void list();
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

// --- FLDS: field dictionary -----------------------------------------------------------

export function mountFldsWith(container: HTMLElement, ctx: ToolsContext, api: ToolsApi, opts: { debounceMs?: number } = {}): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "flds");
  let alive = true;
  let seq = 0;
  let category: string | undefined;
  let rows: FieldInfo[] = [];
  let timer: number | undefined;
  const q = field("Search fields", "", "price, dividend yield, P/L, selic…");
  const chips = h("div", "nav__chips");
  const detail = h("p", "nav__muted");
  const basis = (b: FieldInfo["basis"]): string => (b === "source" ? "Source" : b === "computed" ? "Computed" : "Third party");
  const table = bag.add(
    DataTable<FieldInfo>({
      columns: [
        { id: "id", header: "Field", width: "150px", value: (r) => r.id },
        { id: "name", header: "Name", width: "minmax(140px, 1fr)", value: (r) => r.name },
        { id: "cat", header: "Category", width: "110px", value: (r) => r.category },
        { id: "unit", header: "Unit", width: "70px", value: (r) => r.unit || DASH },
        { id: "freq", header: "Freq", width: "70px", value: (r) => r.freq || DASH },
        { id: "basis", header: "Basis", width: "90px", value: (r) => basis(r.basis) },
        { id: "fn", header: "Function", width: "70px", value: (r) => r.function },
      ],
      rows: [],
      rowKey: (r) => r.id,
      size: "xs",
      onSelect: (k) => {
        const r = rows.find((x) => x.id === k);
        if (r !== undefined) detail.textContent = `${r.name}: ${r.definition} Markets: ${r.markets}. Source: ${r.source}.`;
      },
      onActivate: (k) => {
        const r = rows.find((x) => x.id === k);
        if (r !== undefined && ctx.openFunction !== undefined) ctx.openFunction(r.function);
      },
    }),
  );
  root.append(q.wrap, chips, table.el, detail);
  const search = async (): Promise<void> => {
    const mine = ++seq;
    try {
      const ans = await api.fields(q.input.value.trim(), category);
      if (!alive || mine !== seq) return;
      rows = ans.fields;
      table.update({ rows });
      chips.replaceChildren(
        btn(`All`, () => {
          category = undefined;
          void search();
        }, category === undefined ? "nav__chip is-on" : "nav__chip"),
        ...ans.categories.map((c) =>
          btn(`${c.key} ${c.count}`, () => {
            category = c.key;
            void search();
          }, category === c.key ? "nav__chip is-on" : "nav__chip"),
        ),
      );
      ok(status, `${rows.length} of ${ans.total} fields · double-click opens the function that shows it`);
    } catch (e) {
      if (alive && mine === seq) fail(status, e);
    }
  };
  q.input.addEventListener("input", () => {
    if (timer !== undefined) window.clearTimeout(timer);
    timer = window.setTimeout(() => void search(), opts.debounceMs ?? 200);
  });
  bag.on(() => {
    if (timer !== undefined) window.clearTimeout(timer);
  });
  void search();
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: () => undefined,
  };
}

// --- GLIB: saved chart library --------------------------------------------------------

export const CHART_CODES: ReadonlySet<string> = new Set(["G", "GP", "GIP", "GPO", "GPC", "GRR", "GC", "HP"]);

export interface ChartDoc {
  v: 1;
  name: string;
  line: string;
  code: string;
  tags: string[];
  saved_at: string;
}

export function parseChartDoc(raw: unknown): ChartDoc | undefined {
  if (raw === null || typeof raw !== "object") return undefined;
  const o = raw as Partial<ChartDoc>;
  if (o.v !== 1 || typeof o.name !== "string" || typeof o.line !== "string") return undefined;
  return {
    v: 1,
    name: o.name,
    line: o.line,
    code: typeof o.code === "string" ? o.code : "",
    tags: Array.isArray(o.tags) ? o.tags.filter((t): t is string => typeof t === "string") : [],
    saved_at: typeof o.saved_at === "string" ? o.saved_at : "",
  };
}

/** The chart panels of the current workspace as command lines (`PETR4 B3 GIP5`). */
export function openCharts(): { title: string; line: string; code: string }[] {
  const ws = getWorkspaceBridge()?.snapshot();
  if (ws === undefined) return [];
  const out: { title: string; line: string; code: string }[] = [];
  for (const tab of ws.tabs) {
    for (const page of tab.pages) {
      for (const p of page.panels) {
        if (!CHART_CODES.has(p.commandCode)) continue;
        const sym = p.symbol !== undefined ? [p.symbol, p.exchange].filter((x) => x !== undefined && x !== "").join(" ") : "";
        const line = [sym, p.invokedCode || p.commandCode].filter((x) => x !== "").join(" ");
        if (!out.some((o) => o.line === line)) out.push({ title: p.title || line, line, code: p.commandCode });
      }
    }
  }
  return out;
}

export function mountGlibWith(container: HTMLElement, _ctx: ToolsContext, api: ToolsApi): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "glib");
  let alive = true;
  let docs: { key: string; doc: ChartDoc }[] = [];
  let tag = "";
  const openSel = select([]);
  const name = field("Name");
  const tags = field("Tags (comma separated)");
  const tagBar = h("div", "nav__chips");
  const list = h("ul", "tools__list");
  const refreshOpen = (): void => {
    const charts = openCharts();
    openSel.replaceChildren();
    if (charts.length === 0) openSel.append(h("option", "", "No chart panel is open"));
    for (const c of charts) {
      const o = h("option", "", `${c.title} (${c.line})`);
      o.value = c.line;
      o.dataset["code"] = c.code;
      openSel.append(o);
    }
  };
  const load = async (): Promise<void> => {
    const entries = await api.stateList(CHART_LIB_NS);
    docs = entries.map((e) => ({ key: e.key, doc: parseChartDoc(parseEntry<unknown>(e)) })).filter((d): d is { key: string; doc: ChartDoc } => d.doc !== undefined);
    docs.sort((a, b) => b.doc.saved_at.localeCompare(a.doc.saved_at));
  };
  const render = (): void => {
    const allTags = [...new Set(docs.flatMap((d) => d.doc.tags))].sort();
    tagBar.replaceChildren(
      btn("All", () => {
        tag = "";
        render();
      }, tag === "" ? "nav__chip is-on" : "nav__chip"),
      ...allTags.map((t) =>
        btn(t, () => {
          tag = t;
          render();
        }, tag === t ? "nav__chip is-on" : "nav__chip"),
      ),
    );
    list.replaceChildren();
    const shown = docs.filter((d) => tag === "" || d.doc.tags.includes(tag));
    if (shown.length === 0) list.append(h("li", "nav__muted", "No saved charts. Open a chart (G, GIP…) and save it here."));
    for (const { key, doc } of shown) {
      list.append(
        h(
          "li",
          "tools__row",
          btn(doc.name, () => openChart(doc), "nav__link"),
          h("span", "nav__muted nav__code", doc.line),
          h("span", "nav__muted", doc.tags.join(", ")),
          h(
            "span",
            "nav__actions",
            btn("Open", () => openChart(doc)),
            btn("Rename", () => {
              const n = window.prompt("Name", doc.name);
              if (n !== null && n.trim() !== "") void put(key, { ...doc, name: n.trim().slice(0, 80) });
            }),
            btn("Tags", () => {
              const t = window.prompt("Tags (comma separated)", doc.tags.join(", "));
              if (t !== null) void put(key, { ...doc, tags: splitTags(t) });
            }),
            btn("Delete", () => void remove(key)),
          ),
        ),
      );
    }
  };
  const splitTags = (t: string): string[] => [...new Set(t.split(",").map((x) => x.trim().toLowerCase()).filter((x) => x !== ""))].slice(0, 8);
  const openChart = (doc: ChartDoc): void => {
    const err = runLine(doc.line);
    if (err !== undefined) warn(status, err);
    else ok(status, `Opened ${doc.line}`);
  };
  const put = async (key: string, doc: ChartDoc): Promise<void> => {
    try {
      await api.statePut(CHART_LIB_NS, key, doc);
      await load();
      if (alive) render();
    } catch (e) {
      fail(status, e);
    }
  };
  const remove = async (key: string): Promise<void> => {
    try {
      await api.stateDelete(CHART_LIB_NS, key);
      await load();
      if (alive) render();
    } catch (e) {
      fail(status, e);
    }
  };
  const save = async (): Promise<void> => {
    const line = openSel.value;
    if (checkLine(line) !== undefined) return warn(status, "Open a chart panel first.");
    const code = openSel.selectedOptions[0]?.dataset["code"] ?? "";
    const key = `c${Date.now().toString(36)}`;
    await put(key, { v: 1, name: name.input.value.trim() || line, line, code, tags: splitTags(tags.input.value), saved_at: new Date().toISOString() });
    name.input.value = "";
    tags.input.value = "";
    ok(status, `Saved ${line}.`);
  };
  root.append(
    h("div", "nav__form", h("span", "nav__muted", "Open chart"), openSel, btn("Refresh", refreshOpen)),
    h("div", "nav__form", name.wrap, tags.wrap, btn("Save to library", () => void save(), "nav__chip tools__primary")),
    h("p", "nav__muted", "The library stores the chart's command line (security, function, period); opening it re-reads current data."),
    tagBar,
    list,
  );
  refreshOpen();
  void (async () => {
    try {
      await load();
      if (alive) render();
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
    setVisible: (v) => {
      if (v) refreshOpen();
    },
  };
}

// --- WL: host-owned watchlists (the QM lists) --------------------------------------------

/** One WL row: the stored list item plus its last stored daily close (EOD, never a local cache). */
interface WlRow {
  readonly figi: string;
  readonly symbol: string;
  last: number | null;
  chg: number | null;
  asOf: string | null;
}

export function mountWlWith(container: HTMLElement, ctx: ToolsContext, api: ToolsApi): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "wl");
  root.classList.add("wl");
  let alive = true;
  const store = createListsStore(ctx.userState ?? createLocalStorageUserState());
  let names: string[] = [];
  let active: QuoteListDocV1 | null = null;
  let rows: WlRow[] = [];
  let selected: string | undefined;
  const side = h("div", "wl__side");
  const sideHead = h("div", "wl__side-head", h("span", "wl__label", "Lists"));
  const sideList = h("div", "wl__side-list");
  side.append(sideHead, sideList);
  const title = h("span", "wl__title");
  const count = h("span", "wl__count");
  const mk = (label: string, onClick: () => void, extra: Partial<ButtonProps> = {}): HTMLButtonElement =>
    bag.add(Button({ label, variant: "ghost", size: "sm", onClick, ...extra })).el;
  const newBtn = mk("New list", () => void create(), { icon: "plus", variant: "glass" });
  sideHead.append(newBtn);
  const upBtn = mk("Move list up", () => void move(-1), { icon: "chevron-down", iconOnly: true, title: "Move list up" });
  upBtn.classList.add("wl__up");
  const downBtn = mk("Move list down", () => void move(1), { icon: "chevron-down", iconOnly: true, title: "Move list down" });
  const toolbar = bag.add(
    PanelToolbar({
      left: [title, count],
      right: [
        upBtn,
        downBtn,
        mk("Rename", () => void rename(), { icon: "pen" }),
        mk("Delete", () => void remove()),
        mk("Open in QM", () => ctx.openFunction?.("QM"), { icon: "table" }),
      ],
    }),
  );
  const add = bag.add(TextInput({ value: "", placeholder: "Add security: PETR4, AAPL US, VALE3 B3", size: "md", onCommit: () => void addSec() }));
  add.input.classList.add("tools__input");
  add.el.classList.add("wl__add");
  add.input.addEventListener("keydown", (ev) => ev.stopPropagation());
  const addBtn = bag.add(Button({ label: "Add", icon: "plus", variant: "accent", size: "md", onClick: () => void addSec() })).el;
  addBtn.classList.add("tools__primary");
  const addRow = h("div", "wl__addrow", add.el, addBtn);
  const tableHost = h("div", "wl__table");
  const empty = bag.add(EmptyState({ lead: "No lists yet.", rest: "Create one with New list, then add securities by ticker." }));
  const main = h("div", "wl__main", toolbar.el, addRow, tableHost);
  const note = h("p", "wl__note", ctx.userState !== undefined ? "Lists are stored by the host and shared with QM." : "Lists are stored in this window (no host connection).");
  root.append(h("div", "wl__split", side, main), note);

  const columns: Column<WlRow>[] = [
    {
      id: "sym",
      header: "Security",
      width: "minmax(120px, 1.4fr)",
      value: (r) => r.symbol,
      render: (r) => {
        const [t, ...rest] = r.symbol.split(/\s+/);
        const cell = h("span", "wl__sym", tag(t ?? r.symbol, "ticker"));
        if (rest.length > 0) cell.append(tag(rest.join(" "), "country"));
        return cell;
      },
    },
    { id: "last", header: "Last", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.last, render: (r) => h("span", "wl__num", r.last === null ? DASH : fmtNumber(r.last, { dp: 2 })) },
    {
      id: "chg",
      header: "Chg %",
      align: "right",
      width: "minmax(70px, 1fr)",
      value: (r) => r.chg,
      tone: (r) => toneOf(r.chg),
      render: (r) => h("span", "wl__num", r.chg === null ? DASH : `${r.chg > 0 ? "+" : ""}${fmtPct(r.chg, 2)}`),
    },
    { id: "asof", header: "As of", align: "right", width: "minmax(64px, 0.8fr)", value: (r) => r.asOf, render: (r) => h("span", "wl__muted", r.asOf ?? DASH) },
    { id: "figi", header: "FIGI", width: "minmax(100px, 1fr)", value: (r) => r.figi, render: (r) => h("span", "wl__figi", r.figi) },
    {
      id: "act",
      header: "",
      align: "right",
      width: "28px",
      value: () => null,
      render: (r) => {
        const b = Button({
          label: `Remove ${r.symbol}`,
          icon: "close",
          iconOnly: true,
          variant: "ghost",
          size: "sm",
          title: `Remove ${r.symbol}`,
          onClick: (ev) => {
            ev.stopPropagation();
            if (active === null) return;
            void saveDoc({ ...active, items: active.items.filter((x) => x.figi !== r.figi) });
          },
        });
        b.el.classList.add("wl__remove");
        return b.el;
      },
    },
  ];
  const table = bag.add(
    DataTable<WlRow>({
      columns,
      rows: [],
      rowKey: (r) => r.figi,
      onSelect: (k) => {
        selected = k;
        table.update({ selectedKey: k });
      },
      onActivate: (k) => {
        const r = rows.find((x) => x.figi === k);
        if (r !== undefined) ctx.openFunction?.("DES", { symbolDisplay: r.symbol, figi: r.figi });
      },
    }),
  );
  tableHost.append(table.el);
  const listEmpty = bag.add(EmptyState({ lead: "Empty list.", rest: "Type a ticker above and press Enter. Double-click a row to open DES." }));

  const loadQuotes = async (doc: QuoteListDocV1): Promise<void> => {
    const hub = ctx.dataHub;
    if (hub === undefined) return;
    await Promise.all(
      doc.items.map(async (it) => {
        let row: EodRow | null = null;
        try {
          row = await readEod(hub, it.figi, Date.now());
        } catch {
          return; // nothing stored or storage not ready: the row keeps its dashes
        }
        if (!alive || active !== doc || row === null) return;
        const r = rows.find((x) => x.figi === it.figi);
        if (r === undefined) return;
        r.last = row.last;
        r.chg = row.prevClose !== null ? (row.last / row.prevClose - 1) * 100 : null;
        r.asOf = fmtDate(new Date(row.tsNs / 1e6).toISOString(), "date");
      }),
    );
    if (alive && active === doc) table.update({ rows: [...rows] });
  };

  const render = (): void => {
    sideList.replaceChildren(
      ...names.map((n) => {
        const b = btn(n, () => void select(n), "wl__item");
        if (n === active?.name) b.classList.add("is-on");
        return b;
      }),
    );
    title.textContent = active === null ? "No list" : active.name;
    count.textContent = active === null ? "" : `${active.items.length} ${active.items.length === 1 ? "security" : "securities"}`;
    for (const b of [upBtn, downBtn]) b.disabled = active === null || names.length < 2;
    addBtn.disabled = active === null;
    rows = (active?.items ?? []).map((it) => ({ figi: it.figi, symbol: it.symbol, last: null, chg: null, asOf: null }));
    table.update({ rows: [...rows], ...(selected !== undefined ? { selectedKey: selected } : {}) });
    if (active === null) tableHost.replaceChildren(empty.el);
    else if (active.items.length === 0) tableHost.replaceChildren(listEmpty.el);
    else tableHost.replaceChildren(table.el);
    if (active !== null && active.items.length > 0) void loadQuotes(active);
  };
  const refresh = async (pick?: string): Promise<void> => {
    names = await store.names();
    const want = pick !== undefined && names.includes(pick) ? pick : active !== null && names.includes(active.name) ? active.name : names[0];
    active = want === undefined ? null : await store.load(want);
    if (alive) render();
  };
  const select = async (n: string): Promise<void> => {
    try {
      active = await store.load(n);
      if (alive) render();
    } catch (e) {
      fail(status, e);
    }
  };
  const saveDoc = async (doc: QuoteListDocV1): Promise<void> => {
    try {
      await store.save(doc);
      await refresh(doc.name);
      ok(status, "Saved.");
    } catch (e) {
      fail(status, e);
    }
  };
  /** An inline name editor in the toolbar title slot (no browser prompt). */
  const askName = (initial: string, onDone: (name: string) => void): void => {
    const input = TextInput({
      value: initial,
      placeholder: "List name",
      size: "sm",
      onCommit: (v) => {
        finish();
        if (v.trim() !== "") onDone(v.trim());
      },
      onCancel: () => finish(),
    });
    input.input.addEventListener("keydown", (ev) => ev.stopPropagation());
    input.el.classList.add("wl__name");
    let done = false;
    const finish = (): void => {
      if (done) return;
      done = true;
      input.destroy();
      title.hidden = false;
    };
    title.hidden = true;
    title.after(input.el);
    input.input.focus();
    input.input.select();
    input.input.addEventListener("blur", () => finish(), { once: true });
  };
  const create = (): void => {
    askName("", (n) => {
      void (async () => {
        try {
          const r = await store.create(n);
          if (!r.ok) return warn(status, r.statement);
          await refresh(r.doc.name);
        } catch (e) {
          fail(status, e);
        }
      })();
    });
  };
  const rename = (): void => {
    if (active === null) return;
    const from = active.name;
    askName(from, (n) => {
      void (async () => {
        try {
          const r = await store.rename(from, n);
          if (!r.ok) return warn(status, r.statement);
          await refresh(r.name);
        } catch (e) {
          fail(status, e);
        }
      })();
    });
  };
  const remove = async (): Promise<void> => {
    if (active === null) return;
    try {
      await store.delete(active.name);
      active = null;
      await refresh();
    } catch (e) {
      fail(status, e);
    }
  };
  const move = async (d: number): Promise<void> => {
    if (active === null) return;
    const i = names.indexOf(active.name);
    const j = i + d;
    if (i < 0 || j < 0 || j >= names.length) return;
    const next = [...names];
    [next[i], next[j]] = [next[j]!, next[i]!];
    try {
      names = await store.reorder(next);
      render();
    } catch (e) {
      fail(status, e);
    }
  };
  const addSec = async (): Promise<void> => {
    if (active === null) return;
    const raw = add.input.value.trim().toUpperCase();
    const [symbol, exchange] = raw.split(/\s+/);
    if (symbol === undefined || symbol === "") return;
    if (active.items.length >= MAX_LIST_ITEMS) return warn(status, `At most ${MAX_LIST_ITEMS} securities per list.`);
    let figi: string | undefined;
    let display = raw;
    try {
      if (ctx.resolveIdentity !== undefined) {
        const id = await ctx.resolveIdentity(exchange !== undefined ? { symbol, exchange } : { symbol });
        if (id !== null && id !== undefined) {
          figi = id.figi;
          display = id.exchange !== undefined && !id.symbolDisplay.includes(" ") ? `${id.symbolDisplay} ${listingCode(id.exchange)}` : id.symbolDisplay;
        }
      }
      if (figi === undefined) {
        const hit = (await api.search(raw, 5)).hits.find((x) => x.ticker === symbol && (exchange === undefined || x.exchange === exchange) && x.figi !== null && x.figi !== undefined && x.figi !== "");
        if (hit !== undefined) {
          figi = hit.figi!;
          display = `${hit.ticker} ${hit.exchange}`;
        }
      }
    } catch {
      // reported below
    }
    if (!alive || active === null) return;
    if (figi === undefined) return warn(status, `${raw}: no listing found. Try the exchange too, e.g. ${symbol} B3 or ${symbol} US.`);
    if (active.items.some((x) => x.figi === figi)) return ok(status, `${display} is already in ${active.name}.`);
    add.input.value = "";
    await saveDoc({ ...active, items: [...active.items, { figi, symbol: display }] });
  };
  void refresh().catch((e: unknown) => alive && fail(status, e));
  return {
    unmount: () => {
      alive = false;
      bag.destroy();
      root.remove();
    },
    setVisible: (v) => {
      if (v) void refresh().catch(() => undefined);
    },
  };
}

/** The short exchange code shown after a ticker: BVMF -> B3, US MICs -> US, else the code. */
export function listingCode(exchange: string): string {
  const e = exchange.toUpperCase();
  if (e === "BVMF" || e === "B3" || e === "BZ") return "B3";
  if (["XNYS", "XNAS", "ARCX", "BATS", "XASE", "US", "UN", "UW", "UQ", "UA", "UP"].includes(e)) return "US";
  return e;
}

// --- MKT: market overview board ---------------------------------------------------------

export interface MktSection {
  title: string;
  universe: string;
  open: string;
}

export const MKT_SECTIONS: readonly MktSection[] = [
  { title: "Equity indices", universe: "WEI.CASH", open: "WEI" },
  { title: "Commodities", universe: "GLCO.DEFAULT", open: "GLCO" },
];

export function changePct(r: IndexSnapshotRow): number | null {
  return r.last !== null && r.prevClose !== null && r.prevClose !== 0 ? (r.last / r.prevClose - 1) * 100 : null;
}

export function mountMktWith(container: HTMLElement, ctx: ToolsContext, _api: ToolsApi, opts: { refreshMs?: number; now?: () => number } = {}): ToolsPanel {
  const bag = new Bag();
  const { root, status } = frame(container, "mkt");
  let alive = true;
  let retry: number | undefined;
  const boards = MKT_SECTIONS.map((s) => {
    const grid = h("div", "tools__tiles");
    const sec = h("section", "nav__section", h("div", "nav__bar", h("h3", "nav__title", s.title), btn(`Open ${s.open}`, () => ctx.openFunction?.(s.open), "nav__link")), grid);
    root.append(sec);
    return { s, grid };
  });
  const tile = (r: IndexSnapshotRow, open: string): HTMLElement => {
    const chg = changePct(r);
    const t = h("button", "tools__tile");
    t.type = "button";
    t.dataset["tone"] = chg === null ? "flat" : chg > 0 ? "up" : chg < 0 ? "down" : "flat";
    t.addEventListener("click", () => ctx.openFunction?.(open));
    const name = r.instrument.replace(/^[a-z]+:/, "");
    t.append(
      h("span", "tools__tile-name", name),
      h("span", "tools__tile-last", r.last === null ? DASH : r.last.toLocaleString("en-US", { maximumFractionDigits: 2 })),
      h("span", "tools__tile-chg", chg === null ? DASH : `${chg >= 0 ? "+" : ""}${chg.toFixed(2)}%`),
      h("span", "nav__muted", r.state === "unavailable" ? (r.reason ?? "Unavailable") : `${r.state.toUpperCase()}${r.personalUse ? " · Personal use" : ""}${r.source !== null ? ` · ${r.source}` : ""}`),
    );
    return t;
  };
  const refresh = async (): Promise<void> => {
    if (retry !== undefined) window.clearTimeout(retry);
    retry = undefined;
    if (ctx.dataHub === undefined) return warn(status, "No data connection.");
    let pending = false;
    let failures = 0;
    for (const b of boards) {
      try {
        const snap = decodeIndexSnapshot(await queryUniverseDataset(ctx.dataHub, DATASET_INDEX_SNAPSHOT, b.s.universe, (opts.now ?? Date.now)()));
        if (!alive) return;
        pending ||= snap.refreshing;
        b.grid.replaceChildren(...(snap.rows.length === 0 ? [h("p", "nav__muted", DASH)] : snap.rows.map((r) => tile(r, b.s.open))));
      } catch (e) {
        failures++;
        log.warn("mkt query failed", { universe: b.s.universe, code: errorCode(e) });
        if (alive) b.grid.replaceChildren(h("p", "nav__muted", `${DASH} unavailable`));
      }
    }
    if (!alive) return;
    if (failures === boards.length) warn(status, "Market data is unavailable.");
    else ok(status, pending ? "The host is still fetching…" : `Updated ${new Date().toISOString().slice(11, 19)} UTC · click a tile for the full monitor`);
    if (pending) retry = window.setTimeout(() => void refresh(), 5000);
  };
  void refresh();
  const poll = window.setInterval(() => void refresh(), opts.refreshMs ?? 60_000);
  bag.on(() => {
    window.clearInterval(poll);
    if (retry !== undefined) window.clearTimeout(retry);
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
