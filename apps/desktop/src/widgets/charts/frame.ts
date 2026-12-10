// Shared lifecycle of the batch J chart panels: one dataset read through `fetch_dataset_arrow` as of now
// (D3), a host sync of the listing's daily bars once per mount (and of any other listing the panel names),
// and a re-read when a sync brings bars. The UI never fetches (S4); no demo fixture: honest statements.
import { missingSecurityText } from "../core/data/identity-status";
import type { WidgetMountContext } from "../../registry/contracts";
import { isDemoFrozen } from "../core/data/demo-hub";
import { parseListing, syncDailyBars, type HostSyncResult } from "../core/data/host-sync";
import { DEMO_STATEMENT, NO_SECURITY } from "../equities/shared";
import { createMonitorFrame, hostCode, PERSONAL_USE_LABEL, type MonitorFrame } from "../monitors/shared/panel";
import { decode, queryAt, type Decoded } from "./data";

export type Mounted = { unmount(): void; setVisible(visible: boolean): void };

export interface Drawn {
  readonly teardown: () => void;
  readonly detail: string;
  readonly knownAtMs: number | null;
}

export interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Record<string, string>;
}

export interface Toolbar {
  readonly els: HTMLElement[];
  destroy(): void;
}

export interface ChartSpec {
  readonly className: string;
  readonly noun: string;
  /** False for a panel that needs no linked security (CIX). */
  readonly needsSecurity: boolean;
  /** The current read, or a statement when the panel waits for input. */
  query(figi: string): readonly Query[] | { readonly lead: string; readonly rest: string };
  /** `ds[0]` is the first query's answer; the panel draws only when it has rows. */
  draw(ds: readonly Decoded[], el: HTMLElement): Drawn | null;
  readonly emptyRest: string;
  toolbar?(api: PanelApi): Toolbar;
}

export interface PanelApi {
  readonly ctx: WidgetMountContext;
  readonly frame: MonitorFrame;
  reread(): void;
  /** Resolves a typed listing (`VALE3 B3`) to its FIGI and asks the host to sync its bars. */
  addListing(text: string): Promise<{ figi: string; display: string } | { error: string }>;
  alive(): boolean;
}

export function isNotReady(err: unknown): boolean {
  return typeof err === "object" && err !== null && (err as { kind?: unknown }).kind === "not_ready";
}

/** Resolves `text` through the shell's identity resolver (C5); null when unknown. */
export async function resolveListing(ctx: WidgetMountContext, text: string): Promise<{ figi: string; display: string } | null> {
  const listing = parseListing(text);
  if (listing === null || ctx.resolveIdentity === undefined) return null;
  try {
    const id = await ctx.resolveIdentity({ symbol: listing.ticker, ...(listing.exchange === null ? {} : { exchange: listing.exchange }) });
    return id === undefined ? null : { figi: id.figi, display: id.symbolDisplay };
  } catch {
    return null;
  }
}

export function mountChartPanel(container: HTMLElement, ctx: WidgetMountContext, spec: ChartSpec): Mounted {
  const frame = createMonitorFrame(container, ctx, { className: `cj ${spec.className}`, label: spec.noun });
  const view = document.createElement("div");
  view.className = "cj-view";
  frame.content.append(view);
  const figi = ctx.canonicalFigi ?? "";
  if (spec.needsSecurity && figi === "") {
    frame.showEmpty(missingSecurityText(ctx) ?? NO_SECURITY(spec.noun, ctx.commandCode));
    return { unmount: () => frame.destroy(), setVisible: () => undefined };
  }
  const frozen = isDemoFrozen();
  let disposed = false;
  let teardown: (() => void) | null = null;
  let syncing = 0;
  let syncFail: Extract<HostSyncResult, { kind: "error" }> | null = null;
  let seq = 0;
  let drawn = false;

  const clear = (): void => {
    teardown?.();
    teardown = null;
    view.replaceChildren();
  };

  async function read(): Promise<void> {
    const my = ++seq;
    const q = spec.query(figi);
    if (!Array.isArray(q)) {
      clear();
      drawn = false;
      frame.showEmpty(q as { lead: string; rest: string });
      frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: syncing > 0 });
      return;
    }
    let ds: Decoded[];
    try {
      const now = Date.now();
      ds = (await Promise.all((q as readonly Query[]).map((x) => queryAt(ctx.dataHub, x.dataset, x.key, now, x.params)))).map(decode);
    } catch (err) {
      if (disposed || my !== seq) return;
      clear();
      drawn = false;
      let st: { lead: string; rest: string };
      if (syncFail !== null) st = { lead: syncFail.lead, rest: syncFail.rest };
      else if (isNotReady(err)) st = syncing > 0 ? { lead: `Fetching daily bars for ${spec.noun.toLowerCase()}.`, rest: "The data host is syncing this listing." } : { lead: "Not synced yet.", rest: `${spec.noun} appears after the first sync of the listing.` };
      else if (hostCode(err) === "invalid_argument") st = { lead: `${spec.noun}: check the inputs.`, rest: "The host refused one of the settings." };
      else st = { lead: `${spec.noun} is unavailable.`, rest: "Storage did not answer. The panel reads again after the next sync." };
      frame.showEmpty(st);
      frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: syncing > 0 });
      return;
    }
    if (disposed || my !== seq) return;
    clear();
    const first = ds[0];
    const out = first === undefined || first.rows.length === 0 ? null : spec.draw(ds, view);
    if (out === null) {
      drawn = false;
      frame.showEmpty(syncing > 0 ? { lead: `Fetching daily bars for ${spec.noun.toLowerCase()}.`, rest: "The data host is syncing this listing." } : { lead: `${spec.noun}: nothing to show.`, rest: spec.emptyRest });
      frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: syncing > 0 });
      return;
    }
    drawn = true;
    teardown = out.teardown;
    frame.showEmpty(null);
    const personal = ds.some((d) => d.personalUse);
    const detail = personal ? `${out.detail} · ${PERSONAL_USE_LABEL}` : out.detail;
    frame.setDetail(syncFail === null ? detail : `${detail} · ${syncFail.lead}`);
    frame.setProvenance({ demo: false, personalUse: personal, knownAtMs: out.knownAtMs, refreshing: syncing > 0 });
  }

  async function sync(run: () => Promise<HostSyncResult>): Promise<void> {
    if (frozen || disposed) return;
    syncing += 1;
    let res: HostSyncResult;
    try {
      res = await run();
    } finally {
      syncing -= 1;
    }
    if (disposed) return;
    if (res.kind === "error") syncFail = res;
    if (res.kind === "reload" || res.kind === "error" || !drawn) await read();
  }

  const alive = (): boolean => !disposed;
  const api: PanelApi = {
    ctx,
    frame,
    reread: () => void read(),
    alive,
    async addListing(text) {
      const id = await resolveListing(ctx, text);
      if (id === null) return { error: `${text.trim().toUpperCase()} is not a known listing. Type it with its exchange, e.g. VALE3 B3.` };
      void sync(() => syncDailyBars(ctx.dataHub, id.figi, id.display, alive));
      return id;
    },
  };
  const tb = spec.toolbar?.(api);
  if (tb !== undefined) frame.setToolbar(tb.els);
  if (frozen) {
    frame.showEmpty(DEMO_STATEMENT(spec.noun));
  } else {
    frame.showEmpty({ lead: `Loading ${ctx.symbolDisplay ?? ""}…`, rest: `Reading ${spec.noun.toLowerCase()} from storage.` });
    void read();
    if (figi !== "") void sync(() => syncDailyBars(ctx.dataHub, figi, ctx.symbolDisplay ?? "", alive));
  }
  return {
    setVisible() {
      /* end-of-day data: no timers */
    },
    unmount() {
      disposed = true;
      clear();
      tb?.destroy();
      frame.destroy();
    },
  };
}

/** A small labelled text field that commits on Enter (a listing, a list of listings, a number). */
export function field(label: string, value: string, placeholder: string, onCommit: (v: string) => void): { el: HTMLElement; set(v: string): void; destroy(): void } {
  const el = document.createElement("label");
  el.className = "cj-field";
  const span = document.createElement("span");
  span.textContent = label;
  const input = document.createElement("input");
  input.className = "cj-field__input";
  input.value = value;
  input.placeholder = placeholder;
  input.spellcheck = false;
  const onKey = (ev: KeyboardEvent): void => {
    ev.stopPropagation();
    if (ev.key === "Enter") onCommit(input.value);
  };
  input.addEventListener("keydown", onKey);
  el.append(span, input);
  return {
    el,
    set(v) {
      input.value = v;
    },
    destroy() {
      input.removeEventListener("keydown", onKey);
    },
  };
}
