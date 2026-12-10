// Shared lifecycle of the security-scoped equity panels (ANR, EE, EEG, ERN, DVD, HDS, SI): the panel's
// linked security names the listing, one dataset query per poll, and the host's answer drives either a
// view or an honest statement (no security, personal use off, not covered, no data, host down). No demo
// fixture: outside a live host the panel says so. The shell remounts the panel when its security changes.
import { missingSecurityText } from "../core/data/identity-status";
import type { WidgetMountContext } from "../../registry/contracts";
import { fmtDate, DASH } from "../../ui/format";
import { isDemoFrozen } from "../core/data/demo-hub";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, needsPersonalUse, NOT_KNOWN_AS_OF, reasonText } from "../monitors/shared/panel";
import { listingOf, querySection, unsettled, type EqStatus, type Listing } from "./data";

export const SECTION_POLL_MS = 600_000;
export const SECTION_REFRESH_POLL_MS = 2_000;
export const PERSONAL_USE_REST = "Turn on personal-use sources in Settings (unofficial, delayed, never redistributed).";
export const NOT_COVERED = "NOT_COVERED";
export const NO_DATA = "NO_DATA";

export interface Statement {
  readonly lead: string;
  readonly rest: string;
}

export interface SectionSpec<D extends { status: EqStatus }> {
  readonly className: string;
  /** Panel name, e.g. "Analyst recommendations". */
  readonly noun: string;
  readonly dataset: string;
  decode(buffer: ArrayBuffer): D;
  /** `true` when the answer has something to show. */
  hasData(d: D): boolean;
  /** Draws the view into `el` (emptied first); returns its teardown. */
  render(d: D, el: HTMLElement, listing: Listing): () => void;
  /** Why a covered listing has nothing (e.g. SI on B3). */
  notCoveredRest?: string;
  /** Footer detail after the name (e.g. "12 analysts"). */
  detail?(d: D): string;
}

/**
 * The statement for an answer with nothing to show, or null when it should keep waiting (the host is
 * still fetching). Pure.
 */
export function statementOf(spec: { noun: string; notCoveredRest?: string }, status: EqStatus, listing: Listing): Statement | null {
  const reason = status.reason;
  const label = `${listing.ticker} ${listing.exchange}`;
  if (needsPersonalUse(reason)) return { lead: `${spec.noun} needs personal-use sources.`, rest: PERSONAL_USE_REST };
  if (reason === NOT_COVERED) return { lead: `${spec.noun}: not covered for ${label}.`, rest: spec.notCoveredRest ?? "The source publishes no such data for this listing." };
  if (reason === NO_DATA) return { lead: `${spec.noun}: nothing for ${label}.`, rest: "The source has no record of this listing." };
  if (reason === NOT_KNOWN_AS_OF || unsettled(status)) return null;
  if (reason !== null) return { lead: `${spec.noun} is unavailable.`, rest: `The source answered: ${reasonText(reason)}. The panel asks again on its own.` };
  return { lead: `${spec.noun}: nothing for ${label}.`, rest: "The source returned no values for this section." };
}

/** Footer detail: `Apple Inc. · AAPL · USD · as of 2026-12-09`. */
export function detailOf(status: EqStatus, extra: string): string {
  const parts = [status.name, status.symbol, status.financialCurrency ?? status.currency].filter((p): p is string => p !== null && p !== "");
  if (status.knownAtMs !== null) parts.push(`as of ${fmtDate(new Date(status.knownAtMs).toISOString(), "datetime")}`);
  if (extra !== "") parts.push(extra);
  return parts.join(" · ");
}

export const NO_SECURITY = (noun: string, code: string): Statement => ({
  lead: `${noun} needs a security.`,
  rest: `Load a stock into this panel, e.g. AAPL US ${code} or PETR4 B3 ${code}.`,
});

export const DEMO_STATEMENT = (noun: string): Statement => ({
  lead: `${noun} has no demo data.`,
  rest: "This panel shows live data only. Open it outside the demo workspace.",
});

export function mountSection<D extends { status: EqStatus }>(container: HTMLElement, ctx: WidgetMountContext, spec: SectionSpec<D>): { unmount(): void; setVisible(visible: boolean): void } {
  const frame = createMonitorFrame(container, ctx, { className: `eq ${spec.className}`, label: spec.noun });
  const view = document.createElement("div");
  view.className = "eq-view";
  frame.content.append(view);
  const figi = ctx.canonicalFigi;
  const listing = figi === undefined || figi === "" ? null : listingOf(ctx.symbolDisplay);
  let teardown: (() => void) | null = null;
  let unmounted = false;
  let shown = false;

  const clearView = (): void => {
    teardown?.();
    teardown = null;
    view.replaceChildren();
  };

  const idle = { unmount: () => frame.destroy(), setVisible: () => undefined };
  if (figi === undefined || figi === "" || listing === null) {
    frame.showEmpty(missingSecurityText(ctx) ?? NO_SECURITY(spec.noun, ctx.commandCode));
    return idle;
  }
  if (isDemoFrozen()) {
    frame.showEmpty(DEMO_STATEMENT(spec.noun));
    return idle;
  }
  frame.showEmpty({ lead: `Loading ${listing.ticker} ${listing.exchange}…`, rest: `Fetching ${spec.noun.toLowerCase()} from the source.` });

  const run = async (): Promise<boolean> => {
    let buf: ArrayBuffer;
    try {
      buf = await querySection(ctx.dataHub, spec.dataset, figi, listing, Date.now());
    } catch (err) {
      if (unmounted) return false;
      if (!shown) frame.showEmpty({ lead: `${spec.noun} is unavailable.`, rest: hostCode(err) === "unknown" ? HOST_DOWN_REST : `${HOST_DOWN_REST} (${hostCode(err)})` });
      throw err;
    }
    if (unmounted) return false;
    const d = spec.decode(buf);
    const st = d.status;
    if (spec.hasData(d)) {
      clearView();
      teardown = spec.render(d, view, listing);
      frame.showEmpty(null);
      shown = true;
      frame.setDetail(detailOf(st, spec.detail?.(d) ?? ""));
      frame.setProvenance({ demo: false, personalUse: st.personalUse, knownAtMs: st.knownAtMs, refreshing: st.refreshing });
      return unsettled(st);
    }
    const statement = statementOf(spec, st, listing);
    if (statement === null) {
      // Still fetching: keep what is shown (or the loading statement) and ask again shortly.
      frame.setProvenance({ demo: false, personalUse: st.personalUse, knownAtMs: shown ? st.knownAtMs : null, refreshing: true });
      return true;
    }
    clearView();
    shown = false;
    frame.showEmpty(statement);
    frame.setDetail(detailOf(st, ""));
    frame.setProvenance({ demo: false, personalUse: st.personalUse, knownAtMs: null, refreshing: st.refreshing });
    return st.refreshing;
  };

  const poller = createPoller(run, { everyMs: SECTION_POLL_MS, refreshMs: SECTION_REFRESH_POLL_MS, name: spec.className });
  poller.now();
  return {
    setVisible(v) {
      poller.setVisible(v);
    },
    unmount() {
      unmounted = true;
      poller.stop();
      clearView();
      frame.destroy();
    },
  };
}

/** A small titled block inside a view. */
export function block(title: string, ...children: HTMLElement[]): HTMLElement {
  const el = document.createElement("section");
  el.className = "eq-block";
  const t = document.createElement("div");
  t.className = "eq-block__title";
  t.textContent = title;
  el.append(t, ...children);
  return el;
}

export const orDash = (v: string | null | undefined): string => (v === null || v === undefined || v === "" ? DASH : v);
