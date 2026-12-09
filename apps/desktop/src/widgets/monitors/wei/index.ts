// WEI / WEIF: world equity indices (SPEC-0021 §4.3, Amendment A2). One Perspective grid (shared engine,
// A1.2) grouped by region in the fixed order Americas, EMEA, APAC, fed by the host's `mkt.index_snapshot`
// and `mkt.bars_sparse` (C1, universe `WEI.CASH`) through the pack's DEMO adapter. Values are never invented
// on a live row: index volume (Δ AVAT) and breadth (Adv/Dec) need constituent data and show "—"; index
// futures need a licensed feed and show the §4.3 statement. Personal-use levels carry a trailing `*` and
// the "Personal use" label; DEMO fixtures carry "Demo data".
import type { WidgetMountContext } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import { Button } from "../../../ui/Button";
import { Checkbox } from "../../../ui/Checkbox";
import { DemoBadge } from "../../../ui/DemoBadge";
import { EmptyState } from "../../../ui/EmptyState";
import { PanelToolbar } from "../../../ui/PanelToolbar";
import { Select } from "../../../ui/Select";
import { Statement } from "../../../ui/Statement";
import { TextInput } from "../../../ui/TextInput";
import type { PerspectiveLease } from "../../../ui/engines/perspective";
import { h } from "../../../ui/types";
import {
  DATASET_BARS_SPARSE,
  DATASET_INDEX_SNAPSHOT,
  decodeBarsSparse,
  decodeIndexSnapshot,
  queryUniverseDataset,
  type IndexSnapshotRow,
} from "../data/datasets";
import { DEMO_INSTANT_ISO, DEMO_INSTANT_MS, withDemoFallback } from "../data/demo";
import { WEI_CASH, WEI_REGIONS, type WeiRegion } from "../data/universes/wei";
import { loadPerspectiveEngine } from "../shared/engine";
import { fmtLevel } from "../shared/format";
import { createPspGrid, type PspGrid } from "../shared/psp-grid";
import { createSparkOverlay, type SparkOverlay, type SparkSeries } from "../shared/sparkline-overlay";
import {
  AVAT_WINDOWS,
  COL,
  DEFAULT_TOGGLES,
  KEY_COLUMN,
  TABLE_SCHEMA,
  WEI_VIEWS,
  WEI_VIEW_LABEL,
  columnsFor,
  displayRows,
  nextView,
  sourceStatement,
  tableColumns,
  viewConfig,
  type AvatWindow,
  type DisplayRow,
  type WeiToggles,
  type WeiView,
} from "./model";

const log = getLogger("widgets.monitors");

export const WEI_ENGINE_LEAD = "Grid engine unavailable.";
export const WEI_ENGINE_REST = "Other panels keep working; restart Sentinel to retry.";
export const WEI_FUTURES_LEAD = "Index futures need a licensed feed.";
export const WEI_FUTURES_REST = "Add a BYOK futures provider in KEYS.";
export const WEI_NO_MATCH_LEAD = "No indices match.";
export const WEI_NO_MATCH_REST = "Clear the filter or change the view.";
export const WEI_HOST_LEAD = "Index levels are unavailable.";
export const WEI_HOST_REST = "The Sentinel host did not answer; WEI asks again on its own.";
export const PERSONAL_USE_LABEL = "Personal use";
export const PERSONAL_USE_NOTE = "Personal use: unofficial source, never redistributed";
const DEMO_NOTE = "Demo data: deterministic fixture, not market data";

/** Poll cadence while visible (the host answers from memory and paces its own fetches). */
export const WEI_POLL_MS = 15_000;
/** Re-ask cadence while the host reports a refresh in progress. */
export const WEI_REFRESH_POLL_MS = 2_000;

/** Keys WEI consumes (SPEC-0021 §4.3); everything else bubbles to the shell. */
const KEYS: ReadonlySet<string> = new Set(["ArrowUp", "ArrowDown", "Enter", " ", "f", "F", "v", "V", "/"]);

function hostCode(err: unknown): string {
  if (typeof err === "object" && err !== null) {
    const e = err as { kind?: unknown; detail?: { code?: unknown } };
    if (e.kind === "host" && typeof e.detail?.code === "string") return e.detail.code;
    if (typeof e.kind === "string") return e.kind;
  }
  return "unknown";
}

export function mountWei(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = withDemoFallback(ctx.dataHub);
  const futuresFirst = ctx.commandCode.toUpperCase() === "WEIF" || ctx.invokedCode.toUpperCase() === "WEIF";

  // ---- state -------------------------------------------------------------------------------------------
  let view: WeiView = "standard";
  let toggles: WeiToggles = { ...DEFAULT_TOGGLES, futures: futuresFirst };
  let avatWindow: AvatWindow = "10D";
  let filter = "";
  let filterOpen = false;
  const collapsed = new Set<WeiRegion>();
  let rowsById = new Map<string, IndexSnapshotRow>();
  let sparks = new Map<string, { ms: number[]; close: number[] }>();
  let demo = false;
  let loaded = false;
  let hostError: string | null = null;
  let refreshing = false;
  let display: DisplayRow[] = [];
  let selectedKey: string | null = null;
  let visible = true;
  let unmounted = false;
  let pollTimer: ReturnType<typeof setTimeout> | undefined;
  let polling = false;
  let lease: PerspectiveLease | undefined;
  let grid: PspGrid | undefined;
  let overlay: SparkOverlay | undefined;
  let engineDown = false;
  let appliedColumns = "";
  let appliedWidth = -1;
  let tableSeq = 0;
  let lastFreshness = "";
  let lastLoggedError: string | null = null;
  let renderQueue: Promise<void> = Promise.resolve();

  // ---- DOM ---------------------------------------------------------------------------------------------
  const root = h("div", "mon mon-wei");
  root.tabIndex = 0;
  root.setAttribute("aria-label", "World equity indices");
  const gridHost = h("div", "mon-grid");
  const empty = h("div", "mon-empty");
  empty.hidden = true;
  const body = h("div", "mon-body");
  body.append(gridHost, empty);
  const note = h("div", "mon-note");
  note.hidden = true;
  const filterRow = h("div", "mon-filter");
  filterRow.hidden = true;
  const footer = h("div", "mon-footer");
  const footerDetail = h("span", "mon-footer__detail");
  const footerTags = h("span", "mon-footer__tags");
  footer.append(footerDetail, footerTags);

  const parts: { destroy(): void }[] = [];
  const keep = <T extends { destroy(): void }>(c: T): T => {
    parts.push(c);
    return c;
  };

  const newsSelect = keep(
    Select<"news" | WeiRegion>({
      options: [{ value: "news", label: "News" }, ...WEI_REGIONS.map((r) => ({ value: r, label: r }))],
      value: "news",
      label: "News by region",
      onChange: (v) => {
        if (v !== "news") ctx.openFunction?.("N", { modifier: v });
        newsSelect.update({ value: "news" });
      },
    }),
  );
  const viewSelect = keep(
    Select<WeiView>({
      options: WEI_VIEWS.map((v) => ({ value: v, label: WEI_VIEW_LABEL[v] })),
      value: view,
      label: "View",
      onChange: (v) => {
        view = v;
        void rerender();
      },
    }),
  );
  const check = (label: string, key: keyof WeiToggles): ReturnType<typeof Checkbox> =>
    keep(
      Checkbox({
        label,
        checked: toggles[key],
        onChange: (checked) => {
          toggles = { ...toggles, [key]: checked };
          void rerender();
        },
      }),
    );
  const tradingBox = check("+Trading", "trading");
  const volBox = check("Volatility", "volatility");
  const indexBox = check("Index", "index");
  const futuresBox = check("Futures", "futures");
  const avatBox = check("Δ AVAT", "avat");
  const windowSelect = keep(
    Select<AvatWindow>({
      options: AVAT_WINDOWS.map((w) => ({ value: w, label: w })),
      value: avatWindow,
      label: "Δ AVAT window",
      onChange: (w) => {
        // Δ AVAT needs index volume (constituent data, BYOK): the window is kept for when it is served.
        avatWindow = w;
        windowSelect.update({ value: avatWindow });
      },
    }),
  );
  const filterInput = keep(
    TextInput({
      value: "",
      placeholder: "Filter indices",
      size: "sm",
      label: "Filter indices",
      onInput: (v) => {
        filter = v;
        void rerender();
      },
      onCancel: () => closeFilter(),
    }),
  );
  filterRow.append(filterInput.el);
  const searchButton = keep(
    Button({
      icon: "search",
      iconOnly: true,
      variant: "ghost",
      size: "sm",
      title: "Filter (/)",
      onClick: () => (filterOpen ? closeFilter() : openFilter()),
    }),
  );
  const toolbar = keep(
    PanelToolbar({
      left: [newsSelect.el, viewSelect.el, tradingBox.el, volBox.el, indexBox.el, futuresBox.el, avatBox.el, windowSelect.el],
      right: [searchButton.el],
    }),
  );
  root.append(toolbar.el, filterRow, body, note, footer);
  container.append(root);

  function openFilter(): void {
    filterOpen = true;
    filterRow.hidden = false;
    filterInput.input.focus();
  }

  function closeFilter(): void {
    filterOpen = false;
    filterRow.hidden = true;
    if (filter !== "") {
      filter = "";
      filterInput.update({ value: "" });
      void rerender();
    }
    root.focus({ preventScroll: true });
  }

  // ---- empty states ------------------------------------------------------------------------------------
  let emptyState: ReturnType<typeof EmptyState> | undefined;
  const showEmpty = (lead: string | null, rest = ""): void => {
    emptyState?.destroy();
    emptyState = undefined;
    if (lead === null) {
      empty.hidden = true;
      return;
    }
    emptyState = EmptyState({ lead, rest });
    empty.replaceChildren(emptyState.el);
    empty.hidden = false;
  };

  let noteStatement: ReturnType<typeof Statement> | undefined;
  const showNote = (s: { lead: string; rest: string } | null): void => {
    noteStatement?.destroy();
    noteStatement = undefined;
    note.hidden = s === null;
    if (s === null) return;
    noteStatement = Statement({ lead: s.lead, rest: s.rest, size: "sm" });
    note.replaceChildren(noteStatement.el);
  };

  // ---- freshness and labels ----------------------------------------------------------------------------
  const reportFreshness = (): void => {
    const rows = [...rowsById.values()].filter((r) => r.last !== null && (r.state === "live" || r.state === "eod"));
    let meta: Parameters<WidgetMountContext["onFreshnessChange"]>[0] | null = null;
    if (demo) meta = { code: "*", sourceProvider: "demo", updatedAtUtc: DEMO_INSTANT_ISO, entitlementNote: DEMO_NOTE };
    else if (rows.length > 0) {
      const known = Math.max(...rows.map((r) => r.knownAtMs ?? 0));
      const personal = rows.some((r) => r.personalUse);
      meta = {
        code: "*",
        sourceProvider: personal ? "personal use" : "FRED",
        updatedAtUtc: new Date(known > 0 ? known : Date.now()).toISOString(),
        ...(personal ? { entitlementNote: PERSONAL_USE_NOTE } : {}),
      };
    }
    if (meta === null) return;
    const sig = JSON.stringify(meta);
    if (sig === lastFreshness) return;
    lastFreshness = sig;
    ctx.onFreshnessChange(meta);
  };

  const renderFooter = (): void => {
    const tags: HTMLElement[] = [];
    if (demo) tags.push(DemoBadge().el);
    else {
      const rows = [...rowsById.values()];
      if (rows.some((r) => r.personalUse && r.last !== null)) {
        const tag = h("span", "mon-tag mon-tag--personal", `${PERSONAL_USE_LABEL} · delayed *`);
        tag.title = PERSONAL_USE_NOTE;
        tags.push(tag);
      }
      if (rows.some((r) => r.state === "eod" && r.last !== null)) tags.push(h("span", "mon-tag", "FRED close · end of day *"));
      if (refreshing) tags.push(h("span", "mon-tag mon-tag--muted", "Refreshing…"));
    }
    footerTags.replaceChildren(...tags);
    const sel = display.find((r) => r.key === selectedKey);
    if (sel === undefined || sel.index === undefined) {
      footerDetail.textContent = "";
      return;
    }
    const r = rowsById.get(sel.index.id);
    const bits = [sel.index.name];
    if (r !== undefined && r.last !== null) {
      bits.push(fmtLevel(r.last));
      if (r.sessionDate !== null) bits.push(`session ${r.sessionDate}`);
      bits.push(r.personalUse ? `${PERSONAL_USE_LABEL}, delayed` : r.state === "eod" ? "FRED end of day" : demo ? "Demo data" : "");
    } else if (r !== undefined) {
      bits.push(r.state === "pending" ? "loading" : `no level (${(r.reason ?? "unavailable").toLowerCase().replace(/_/g, " ")})`);
    }
    footerDetail.textContent = bits.filter((b) => b !== "").join(" · ");
  };

  // ---- grid --------------------------------------------------------------------------------------------
  const labelToKey = (): Map<string, string> => new Map(display.map((r) => [r.label, r.key] as const));

  const sparkSeries = (): Map<string, SparkSeries> => {
    const out = new Map<string, SparkSeries>();
    for (const r of display) {
      if (r.index === undefined) continue;
      const s = sparks.get(r.index.id);
      const snap = rowsById.get(r.index.id);
      if (s === undefined || s.close.length < 2 || snap === undefined || snap.last === null) continue;
      out.set(r.label, { values: s.close, baseline: snap.prevClose });
    }
    return out;
  };

  const selectedLabel = (): string | null => display.find((r) => r.key === selectedKey)?.label ?? null;

  const ensureGrid = async (): Promise<void> => {
    if (grid !== undefined || engineDown || unmounted || lease !== undefined) return;
    let leased: PerspectiveLease;
    try {
      leased = await (await loadPerspectiveEngine()).acquirePerspective();
    } catch {
      if (!unmounted) engineUnavailable();
      return;
    }
    if (unmounted) {
      leased.release();
      return;
    }
    lease = leased;
    leased.lost.then(undefined, () => onLost());
    const cols = columnsFor(view, toggles);
    try {
      const created = await createPspGrid(
        {
          host: gridHost,
          lease: leased,
          tableName: `wei-${ctx.panelId}-${++tableSeq}`,
          schema: TABLE_SCHEMA,
          index: KEY_COLUMN,
          onRowClick: (row) => {
            const key = labelToKey().get(String(row[COL.index] ?? ""));
            if (key === undefined) return;
            root.focus({ preventScroll: true });
            select(key);
            const clicked = display.find((r) => r.key === key);
            if (clicked?.kind === "group") toggleGroup(clicked.region);
          },
        },
        viewConfig("", cols, gridHost.clientWidth),
      );
      if (unmounted || engineDown) {
        created.abandon();
        return;
      }
      grid = created;
      appliedColumns = JSON.stringify(cols);
      appliedWidth = gridHost.clientWidth;
      overlay = createSparkOverlay({ host: gridHost, viewer: created.viewer, sparkColumn: COL.spark, labelColumn: COL.index });
      overlay.setVisible(visible);
    } catch {
      if (!unmounted) engineUnavailable();
    }
  };

  function engineUnavailable(): void {
    if (engineDown) return;
    engineDown = true;
    log.warn("perspective engine unavailable", { panel: "WEI" });
    overlay?.dispose();
    overlay = undefined;
    grid?.abandon();
    grid = undefined;
    lease?.release();
    lease = undefined;
    renderStates();
  }

  function onLost(): void {
    if (unmounted) return;
    engineUnavailable();
  }

  /** The empty state of the grid area, or null when the grid shows. */
  const gridState = (): { lead: string; rest: string } | null => {
    if (toggles.futures) return { lead: WEI_FUTURES_LEAD, rest: WEI_FUTURES_REST };
    if (engineDown) return { lead: WEI_ENGINE_LEAD, rest: WEI_ENGINE_REST };
    if (hostError !== null && !loaded) return { lead: WEI_HOST_LEAD, rest: WEI_HOST_REST };
    if (loaded && display.length === 0) return { lead: WEI_NO_MATCH_LEAD, rest: WEI_NO_MATCH_REST };
    return null;
  };

  const renderStates = (): void => {
    const state = gridState();
    showEmpty(state?.lead ?? null, state?.rest ?? "");
    gridHost.hidden = state !== null;
    showNote(state === null && loaded && !demo ? sourceStatement([...rowsById.values()]) : null);
    renderFooter();
  };

  const renderNow = async (): Promise<void> => {
    if (unmounted) return;
    display = displayRows(filter, collapsed, rowsById);
    if (selectedKey !== null && !display.some((r) => r.key === selectedKey)) selectedKey = null;
    renderStates();
    if (toggles.futures || !loaded) return;
    await ensureGrid();
    if (grid === undefined || unmounted) return;
    const cols = columnsFor(view, toggles);
    const width = gridHost.clientWidth;
    if (JSON.stringify(cols) !== appliedColumns || width !== appliedWidth) {
      appliedColumns = JSON.stringify(cols);
      appliedWidth = width;
      await grid.configure(viewConfig("", cols, width));
    }
    await grid.replace(tableColumns(display, rowsById, demo ? DEMO_INSTANT_MS : Date.now()));
    overlay?.setSeries(sparkSeries());
    overlay?.setSelected(selectedLabel());
  };

  /** Serialised render (a grid call never overlaps the previous one). */
  function rerender(): Promise<void> {
    viewSelect.update({ value: view });
    futuresBox.update({ checked: toggles.futures });
    renderQueue = renderQueue.then(renderNow).catch(() => log.warn("wei render failed"));
    return renderQueue;
  }

  function select(key: string | null): void {
    selectedKey = key;
    overlay?.setSelected(selectedLabel());
    renderFooter();
  }

  // ---- polling -----------------------------------------------------------------------------------------
  const schedulePoll = (ms: number): void => {
    if (pollTimer !== undefined) clearTimeout(pollTimer);
    pollTimer = undefined;
    if (unmounted || !visible) return;
    pollTimer = setTimeout(() => {
      pollTimer = undefined;
      void poll();
    }, ms);
  };

  async function poll(): Promise<void> {
    if (unmounted || !visible || polling) return;
    polling = true;
    let next = WEI_POLL_MS;
    try {
      const now = Date.now();
      const [snapBuf, sparkBuf] = await Promise.all([
        queryUniverseDataset(hub, DATASET_INDEX_SNAPSHOT, WEI_CASH, now),
        queryUniverseDataset(hub, DATASET_BARS_SPARSE, WEI_CASH, now, { interval: "15m", sessions: "2" }),
      ]);
      if (unmounted) return;
      const snapshot = decodeIndexSnapshot(snapBuf);
      demo = hub.isDemoBuffer(snapBuf);
      rowsById = new Map(snapshot.rows.map((r) => [r.instrument, r] as const));
      sparks = decodeBarsSparse(sparkBuf);
      refreshing = snapshot.refreshing;
      hostError = null;
      lastLoggedError = null;
      loaded = true;
      if (refreshing) next = WEI_REFRESH_POLL_MS;
      reportFreshness();
    } catch (err) {
      if (unmounted) return;
      hostError = hostCode(err);
      // The panel states the failure itself; the log line is informational (a host still starting is
      // routine) and written once per distinct code, never once per poll.
      if (hostError !== lastLoggedError) log.info("wei snapshot unavailable", { code: hostError });
      lastLoggedError = hostError;
    } finally {
      polling = false;
    }
    await rerender();
    schedulePoll(next);
  }

  // ---- keyboard ----------------------------------------------------------------------------------------
  const moveSelection = (delta: number): void => {
    if (display.length === 0) return;
    const at = display.findIndex((r) => r.key === selectedKey);
    const nextAt = at < 0 ? (delta > 0 ? 0 : display.length - 1) : Math.min(display.length - 1, Math.max(0, at + delta));
    select(display[nextAt]?.key ?? null);
  };

  const toggleGroup = (region: WeiRegion): void => {
    if (collapsed.has(region)) collapsed.delete(region);
    else collapsed.add(region);
    void rerender();
  };

  const onKeyDown = (ev: KeyboardEvent): void => {
    if (ev.ctrlKey || ev.metaKey || ev.altKey) return;
    const target = ev.target as HTMLElement | null;
    if (target !== null && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)) {
      if (ev.key === "Escape" && filterOpen) {
        ev.preventDefault();
        ev.stopPropagation();
        closeFilter();
      }
      return;
    }
    if (!KEYS.has(ev.key) || (ev.shiftKey && ev.key !== "F" && ev.key !== "V")) return;
    const sel = display.find((r) => r.key === selectedKey);
    switch (ev.key) {
      case "ArrowUp":
        moveSelection(-1);
        break;
      case "ArrowDown":
        moveSelection(1);
        break;
      case " ":
      case "Enter":
        if (sel?.kind === "group") toggleGroup(sel.region);
        else if (sel === undefined) return;
        else renderFooter(); // Enter on an index row focuses its detail line (indices carry no FIGI to link).
        break;
      case "f":
      case "F":
        toggles = { ...toggles, futures: !toggles.futures };
        void rerender();
        break;
      case "v":
      case "V":
        view = nextView(view);
        void rerender();
        break;
      case "/":
        openFilter();
        break;
      default:
        return;
    }
    ev.preventDefault();
    ev.stopPropagation();
  };
  root.addEventListener("keydown", onKeyDown);

  // ---- lifecycle ---------------------------------------------------------------------------------------
  const resize =
    typeof ResizeObserver === "function"
      ? new ResizeObserver(() => {
          if (!unmounted && grid !== undefined && gridHost.clientWidth !== appliedWidth) void rerender();
        })
      : undefined;
  resize?.observe(gridHost);

  renderStates();
  void poll();

  return {
    setVisible(next) {
      if (unmounted || visible === next) return;
      visible = next;
      overlay?.setVisible(next);
      if (next) void poll();
      else if (pollTimer !== undefined) {
        clearTimeout(pollTimer);
        pollTimer = undefined;
      }
    },
    unmount() {
      if (unmounted) return;
      unmounted = true;
      if (pollTimer !== undefined) clearTimeout(pollTimer);
      pollTimer = undefined;
      root.removeEventListener("keydown", onKeyDown);
      resize?.disconnect();
      overlay?.dispose();
      overlay = undefined;
      const g = grid;
      grid = undefined;
      const l = lease;
      lease = undefined;
      if (g !== undefined) {
        void g.dispose().finally(() => l?.release());
      } else {
        l?.release();
      }
      emptyState?.destroy();
      noteStatement?.destroy();
      for (const p of parts) p.destroy();
      root.remove();
    },
  };
}
