// Shared frame of the SPEC-0021 A3 monitors (GLCO, MOST, IMAP, GRID): toolbar, body, empty state, a footer
// with the honest labels (Demo data, Personal use, Refreshing…), the freshness report and a visibility-aware
// poller. WEI keeps its own frame (A2); these monitors are plain DOM or canvas, no grid engine.
import type { WidgetMountContext } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import { DemoBadge } from "../../../ui/DemoBadge";
import { EmptyState } from "../../../ui/EmptyState";
import { PanelToolbar } from "../../../ui/PanelToolbar";
import { h } from "../../../ui/types";
import { DEMO_INSTANT_ISO } from "../data/demo";

const log = getLogger("widgets.monitors");

export const PERSONAL_USE_LABEL = "Personal use";
export const PERSONAL_USE_NOTE = "Personal use: unofficial source, never redistributed";
export const DEMO_NOTE = "Demo data: deterministic fixture, not market data";
export const HOST_DOWN_REST = "The Sentinel host did not answer; the panel asks again on its own.";

/** The host error code of a rejected query (`kind` or `detail.code`). */
export function hostCode(err: unknown): string {
  if (typeof err === "object" && err !== null) {
    const e = err as { kind?: unknown; detail?: { code?: unknown } };
    if (e.kind === "host" && typeof e.detail?.code === "string") return e.detail.code;
    if (typeof e.kind === "string") return e.kind;
  }
  return "unknown";
}

/**
 * The host withheld a value captured after the request's `asOfUtc` (Rule D3). For a "now" query this means
 * the first fetch finished during the request: the widget re-asks at the refresh cadence with a fresh cutoff.
 */
export const NOT_KNOWN_AS_OF = "NOT_KNOWN_AS_OF";

/** The host's "no source is on" reasons: these monitors' only sources are personal use (switched off in SET). */
export function needsPersonalUse(reason: string | null): boolean {
  return reason === "NO_SOURCE" || reason === "OPT_IN_REQUIRED";
}

/** A reason code as words (`NO_SOURCE` → "no source"). */
export function reasonText(reason: string | null): string {
  return (reason ?? "unavailable").toLowerCase().replace(/_/g, " ");
}

export interface Provenance {
  readonly demo: boolean;
  readonly personalUse: boolean;
  /** Latest capture time (epoch ms) of the shown values, or null when nothing is shown. */
  readonly knownAtMs: number | null;
  readonly refreshing: boolean;
  /** Provider label when not personal use (e.g. "FRED"). */
  readonly provider?: string;
  /** Extra footer tags (e.g. "FRED close · end of day *"). */
  readonly extraTags?: readonly string[];
}

export interface MonitorFrame {
  readonly root: HTMLElement;
  readonly body: HTMLElement;
  readonly content: HTMLElement;
  setToolbar(left: HTMLElement[], right?: HTMLElement[]): void;
  /** Shows a statement over the content (null hides it). */
  showEmpty(state: { lead: string; rest: string } | null): void;
  setDetail(text: string): void;
  setProvenance(p: Provenance): void;
  destroy(): void;
}

export function createMonitorFrame(container: HTMLElement, ctx: WidgetMountContext, opts: { className: string; label: string }): MonitorFrame {
  const root = h("div", `mon ${opts.className}`);
  root.tabIndex = 0;
  root.setAttribute("aria-label", opts.label);
  const toolbar = PanelToolbar({ left: [] });
  const content = h("div", "mon-content");
  const empty = h("div", "mon-empty");
  empty.hidden = true;
  const body = h("div", "mon-body");
  body.append(content, empty);
  const footer = h("div", "mon-footer");
  const detail = h("span", "mon-footer__detail");
  const tags = h("span", "mon-footer__tags");
  footer.append(detail, tags);
  root.append(toolbar.el, body, footer);
  container.append(root);

  let emptyState: ReturnType<typeof EmptyState> | undefined;
  let badge: ReturnType<typeof DemoBadge> | undefined;
  let lastFreshness = "";

  return {
    root,
    body,
    content,
    setToolbar(left, right = []) {
      toolbar.update({ left, right });
    },
    showEmpty(state) {
      emptyState?.destroy();
      emptyState = undefined;
      empty.hidden = state === null;
      content.hidden = state !== null;
      if (state === null) return;
      emptyState = EmptyState({ lead: state.lead, rest: state.rest });
      empty.replaceChildren(emptyState.el);
    },
    setDetail(text) {
      detail.textContent = text;
    },
    setProvenance(p) {
      badge?.destroy();
      badge = undefined;
      const out: HTMLElement[] = [];
      if (p.demo) {
        badge = DemoBadge();
        out.push(badge.el);
      } else {
        if (p.personalUse && p.knownAtMs !== null) {
          const tag = h("span", "mon-tag mon-tag--personal", `${PERSONAL_USE_LABEL} · delayed *`);
          tag.title = PERSONAL_USE_NOTE;
          out.push(tag);
        }
        for (const t of p.extraTags ?? []) out.push(h("span", "mon-tag", t));
      }
      if (p.refreshing && !p.demo) out.push(h("span", "mon-tag mon-tag--muted", "Refreshing…"));
      tags.replaceChildren(...out);
      let meta: Parameters<WidgetMountContext["onFreshnessChange"]>[0] | null = null;
      if (p.demo) meta = { code: "*", sourceProvider: "demo", updatedAtUtc: DEMO_INSTANT_ISO, entitlementNote: DEMO_NOTE };
      else if (p.knownAtMs !== null) {
        meta = {
          code: "*",
          sourceProvider: p.personalUse ? "personal use" : (p.provider ?? "host"),
          updatedAtUtc: new Date(p.knownAtMs).toISOString(),
          ...(p.personalUse ? { entitlementNote: PERSONAL_USE_NOTE } : {}),
        };
      }
      if (meta === null) return;
      const sig = JSON.stringify(meta);
      if (sig === lastFreshness) return;
      lastFreshness = sig;
      ctx.onFreshnessChange(meta);
    },
    destroy() {
      emptyState?.destroy();
      badge?.destroy();
      toolbar.destroy();
      root.remove();
    },
  };
}

export interface Poller {
  /** Polls now (coalesced with a poll in flight: the latest request wins once it ends). */
  now(): void;
  setVisible(visible: boolean): void;
  stop(): void;
}

/** Retry delay after a failed poll (e.g. the host still starting): short, never longer than the cadence. */
export const POLL_ERROR_RETRY_MS = 5_000;

/**
 * Visibility-aware polling: `run` returns true while the host reports a refresh in progress, which
 * shortens the next delay; a failed run retries after {@link POLL_ERROR_RETRY_MS}. Never overlaps two
 * runs; a `now()` during a run re-polls after it.
 */
export function createPoller(run: () => Promise<boolean>, opts: { everyMs: number; refreshMs: number; name: string }): Poller {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let busy = false;
  let again = false;
  let visible = true;
  let stopped = false;
  const clear = (): void => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  };
  const schedule = (ms: number): void => {
    clear();
    if (stopped || !visible) return;
    timer = setTimeout(() => {
      timer = undefined;
      void tick();
    }, ms);
  };
  async function tick(): Promise<void> {
    if (stopped || !visible) return;
    if (busy) {
      again = true;
      return;
    }
    busy = true;
    clear();
    let refreshing = false;
    let failed = false;
    try {
      refreshing = await run();
    } catch (err) {
      failed = true;
      log.warn("monitor poll failed", { panel: opts.name, code: hostCode(err) });
    } finally {
      busy = false;
    }
    if (again) {
      again = false;
      void tick();
      return;
    }
    schedule(failed ? Math.min(opts.everyMs, POLL_ERROR_RETRY_MS) : refreshing ? opts.refreshMs : opts.everyMs);
  }
  return {
    now() {
      void tick();
    },
    setVisible(next) {
      if (visible === next) return;
      visible = next;
      if (next) void tick();
      else clear();
    },
    stop() {
      stopped = true;
      clear();
    },
  };
}
