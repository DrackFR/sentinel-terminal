// GRID: a grid of mini charts (SPEC-0021 §4.7, Amendment A3). One Canvas 2D surface draws a cell per
// instrument of the chosen universe (world indices, commodities, US mega caps, Ibovespa top 20) from the
// host's `mkt.grid_bars` (C1, key `GRID.<universe>`, the visible ids and the range). Bars come from a
// personal-use source when it is on; otherwise each cell says why it is empty.
import type { WidgetMountContext } from "../../../registry/contracts";
import { fmtNumber, fmtSigned } from "../../../ui/format";
import { Segmented } from "../../../ui/Segmented";
import { Select } from "../../../ui/Select";
import { paintSparkline } from "../../../ui/Sparkline";
import { readToken } from "../../../ui/tokens";
import { h } from "../../../ui/types";
import { watchTheme } from "../../core/chart/theme";
import { DATASET_GRID_BARS, decodeGridBars, queryUniverseDataset, type GridBars } from "../data/datasets";
import { withDemoFallback } from "../data/demo";
import { GRID_UNIVERSES, gridUniverse } from "../data/universes/grid";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, needsPersonalUse, NOT_KNOWN_AS_OF, PERSONAL_USE_LABEL } from "../shared/panel";
import { cellLayout, cellSummary, GRID_RANGES, type CellSummary } from "./model";

export const GRID_HOST_LEAD = "Charts are unavailable.";
export const GRID_OFF_LEAD = "GRID needs personal-use sources.";
export const GRID_OFF_REST = "Turn on personal-use sources in Settings for delayed bars (unofficial, never redistributed).";
export const GRID_POLL_MS = 60_000;
export const GRID_REFRESH_POLL_MS = 2_500;

export function mountGrid(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = withDemoFallback(ctx.dataHub);
  const frame = createMonitorFrame(container, ctx, { className: "mon-gridc", label: "Chart grid" });
  let universeKey = (GRID_UNIVERSES[0] as { key: string }).key;
  let range = "1D";
  let bars: GridBars | null = null;
  let demo = false;
  let hostError: string | null = null;
  let unmounted = false;
  let seq = 0;

  const universeSelect = Select<string>({
    options: GRID_UNIVERSES.map((u) => ({ value: u.key, label: u.label })),
    value: universeKey,
    label: "Universe",
    onChange: (v) => {
      universeKey = v;
      bars = null;
      render();
      poller.now();
    },
  });
  const rangeSeg = Segmented({
    items: GRID_RANGES.map((r) => ({ id: r, label: r })),
    activeId: range,
    size: "sm",
    onSelect: (id) => {
      range = id;
      bars = null;
      render();
      poller.now();
    },
  });
  frame.setToolbar([universeSelect.el, rangeSeg.el]);

  const scroller = h("div", "mon-scroll");
  const canvas = h("canvas", "mon-canvas mon-canvas--flow");
  scroller.append(canvas);
  frame.content.append(scroller);

  const summaries = (): CellSummary[] => gridUniverse(universeKey).items.map((it) => cellSummary(it, bars?.series.get(it.id)));

  function draw(): void {
    if (unmounted) return;
    const cells = summaries();
    const width = scroller.clientWidth;
    const { cells: rects, height } = cellLayout(width, cells.length);
    const dpr = typeof devicePixelRatio === "number" && devicePixelRatio > 0 ? devicePixelRatio : 1;
    canvas.width = Math.max(1, Math.round(width * dpr));
    canvas.height = Math.max(1, Math.round(height * dpr));
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    const g = canvas.getContext("2d");
    if (g === null) return;
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.clearRect(0, 0, canvas.width, canvas.height);
    const line = readToken("--line-soft");
    const text = readToken("--text");
    const muted = readToken("--text-muted");
    const up = readToken("--up");
    const down = readToken("--down");
    const font = readToken("--font-ui");
    cells.forEach((c, i) => {
      const r = rects[i];
      if (r === undefined) return;
      const px = (v: number): number => v * dpr;
      g.strokeStyle = line;
      g.lineWidth = dpr;
      g.strokeRect(px(r.x) + 0.5, px(r.y) + 0.5, px(r.w) - 1, px(r.h) - 1);
      g.textBaseline = "top";
      g.textAlign = "left";
      g.fillStyle = text;
      g.font = `600 ${px(11)}px ${font}`;
      g.fillText(c.item.label, px(r.x + 6), px(r.y + 5), px(r.w * 0.5));
      g.fillStyle = muted;
      g.font = `${px(9)}px ${font}`;
      if (c.item.name !== c.item.label) g.fillText(c.item.name, px(r.x + 6), px(r.y + 19), px(r.w * 0.55));
      g.textAlign = "right";
      g.fillStyle = text;
      g.font = `${px(11)}px ${font}`;
      g.fillText(c.last === null ? "—" : fmtNumber(c.last, { dp: Math.abs(c.last) < 10 ? 3 : 2 }), px(r.x + r.w - 6), px(r.y + 5));
      g.fillStyle = c.tone === "up" ? up : c.tone === "down" ? down : muted;
      g.fillText(c.chgPct === null ? "—" : `${fmtSigned(c.chgPct, 2)}%`, px(r.x + r.w - 6), px(r.y + 19));
      g.textAlign = "left";
      if (c.status !== null) {
        g.fillStyle = muted;
        g.font = `${px(10)}px ${font}`;
        g.fillText(c.status, px(r.x + 6), px(r.y + r.h / 2 + 6), px(r.w - 12));
        return;
      }
      paintSparkline(g, c.closes, {
        x: r.x + 6,
        y: r.y + 34,
        width: r.w - 12,
        height: r.h - 42,
        tone: c.tone,
        area: true,
        ...(c.base !== null ? { baseline: c.base } : {}),
        dpr,
      });
    });
  }

  const emptyState = (): { lead: string; rest: string } | null => {
    if (bars === null) return hostError !== null ? { lead: GRID_HOST_LEAD, rest: HOST_DOWN_REST } : null;
    const all = [...bars.series.values()];
    if (all.length > 0 && all.every((s) => s.state === "unavailable" && needsPersonalUse(s.reason))) return { lead: GRID_OFF_LEAD, rest: GRID_OFF_REST };
    return null;
  };

  function render(): void {
    if (unmounted) return;
    universeSelect.update({ value: universeKey });
    rangeSeg.update({ activeId: range });
    frame.showEmpty(emptyState());
    const served = [...(bars?.series.values() ?? [])].filter((s) => s.close.length > 0);
    const known = served.reduce((m, s) => Math.max(m, s.knownAtMs ?? 0), 0);
    const personal = served.some((s) => s.personalUse);
    frame.setProvenance({ demo, personalUse: personal, knownAtMs: known > 0 ? known : null, refreshing: bars?.refreshing === true });
    const total = gridUniverse(universeKey).items.length;
    frame.setDetail(demo ? "Demo data" : bars === null ? "" : `${served.length} of ${total} charts · ${range}${personal ? ` · ${PERSONAL_USE_LABEL}, delayed` : ""}`);
    draw();
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      const u = gridUniverse(universeKey);
      try {
        const ids = u.items.map((i) => i.id).join(",");
        const buf = await queryUniverseDataset(hub, DATASET_GRID_BARS, u.key, Date.now(), { ids, range });
        if (unmounted || mine !== seq) return false;
        bars = decodeGridBars(buf);
        demo = hub.isDemoBuffer(buf);
        hostError = null;
      } catch (err) {
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
      return bars.refreshing || [...bars.series.values()].some((s) => s.state === "pending" || s.reason === NOT_KNOWN_AS_OF);
    },
    { everyMs: GRID_POLL_MS, refreshMs: GRID_REFRESH_POLL_MS, name: "GRID" },
  );

  const resize =
    typeof ResizeObserver === "function"
      ? new ResizeObserver(() => {
          if (!unmounted) draw();
        })
      : undefined;
  resize?.observe(scroller);
  // Theme, colour or font changes: tokens are re-read on the next draw.
  const theme = watchTheme(() => {
    if (!unmounted) draw();
  });

  render();
  poller.now();

  return {
    setVisible(next) {
      poller.setVisible(next);
      theme.setVisible(next);
    },
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      resize?.disconnect();
      theme.dispose();
      universeSelect.destroy();
      rangeSeg.destroy();
      frame.destroy();
    },
  };
}
