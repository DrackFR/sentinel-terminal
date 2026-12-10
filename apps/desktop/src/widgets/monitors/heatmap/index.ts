// IMAP / HMAP: index heatmap (SPEC-0021 §4.11, Amendment A3). A Canvas 2D squarified treemap (Q4): one tile
// per index member sized by market cap, colored on the 7-step heat ramp, grouped in sector frames. Data is
// the host's `mkt.heatmap` (TradingView scanner, personal use, delayed). Tiles without a cap take no area.
import type { WidgetMountContext } from "../../../registry/contracts";
import { fmtCompact, fmtNumber, fmtSigned } from "../../../ui/format";
import { Segmented } from "../../../ui/Segmented";
import { Select } from "../../../ui/Select";
import { readToken } from "../../../ui/tokens";
import { h } from "../../../ui/types";
import { watchTheme } from "../../core/chart/theme";
import { DATASET_HEATMAP, decodeHeatmap, queryUniverseDataset, type Heatmap, type HeatmapRow } from "../data/datasets";
import { withDemoFallback } from "../data/demo";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, needsPersonalUse, NOT_KNOWN_AS_OF, PERSONAL_USE_LABEL, reasonText } from "../shared/panel";
import { heatIndex, hitTest, treemap, type Treemap } from "./layout";

export const IMAP_INDICES: readonly { readonly key: string; readonly label: string }[] = [
  { key: "IDX.SP500", label: "S&P 500" },
  { key: "IDX.NDX", label: "Nasdaq-100" },
  { key: "IDX.DJI", label: "Dow Jones" },
  { key: "IDX.IBOV", label: "Ibovespa" },
];

export type ImapColor = "day" | "relative" | "ytd";
export const IMAP_COLORS: readonly { readonly id: ImapColor; readonly label: string; readonly fullScale: number }[] = [
  { id: "day", label: "Day %", fullScale: 3 },
  { id: "relative", label: "vs Index", fullScale: 3 },
  { id: "ytd", label: "YTD %", fullScale: 30 },
];

export const IMAP_HOST_LEAD = "The heatmap is unavailable.";
export const IMAP_OFF_LEAD = "The heatmap needs personal-use sources.";
export const IMAP_OFF_REST = "Turn on personal-use sources in Settings (TradingView scanner: unofficial, delayed, never redistributed).";
export const IMAP_POLL_MS = 60_000;
export const IMAP_REFRESH_POLL_MS = 2_000;

const HEAT_TOKENS = ["--heat-n3", "--heat-n2", "--heat-n1", "--heat-0", "--heat-p1", "--heat-p2", "--heat-p3"] as const;

export function colorValue(r: HeatmapRow, color: ImapColor): number | null {
  return color === "day" ? r.chgPct : color === "relative" ? r.chgVsIndexPct : r.ytdPct;
}

function indexKeyOf(modifier: string | undefined): string {
  const m = (modifier ?? "").toUpperCase();
  if (m === "NDX") return "IDX.NDX";
  if (m === "DJI" || m === "INDU") return "IDX.DJI";
  if (m === "IBOV") return "IDX.IBOV";
  return "IDX.SP500";
}

export function mountHeatmap(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = withDemoFallback(ctx.dataHub);
  const frame = createMonitorFrame(container, ctx, { className: "mon-imap", label: "Index heatmap" });
  let indexKey = indexKeyOf(ctx.modifier);
  let color: ImapColor = "day";
  let data: Heatmap | null = null;
  let demo = false;
  let hostError: string | null = null;
  let layout: Treemap = { groups: [], tiles: new Map() };
  let byKey = new Map<string, HeatmapRow>();
  let hover: string | null = null;
  let unmounted = false;
  let seq = 0;

  const indexSelect = Select<string>({
    options: IMAP_INDICES.map((i) => ({ value: i.key, label: i.label })),
    value: indexKey,
    label: "Index",
    onChange: (v) => {
      indexKey = v;
      data = null;
      render();
      poller.now();
    },
  });
  const colorSeg = Segmented({
    items: IMAP_COLORS.map((c) => ({ id: c.id, label: c.label })),
    activeId: color,
    size: "sm",
    onSelect: (id) => {
      color = id as ImapColor;
      draw();
      renderTip();
    },
  });
  const indexMove = h("span", "mon-imap__move");
  frame.setToolbar([indexSelect.el, colorSeg.el], [indexMove]);

  const canvas = h("canvas", "mon-canvas");
  const tip = h("div", "mon-tip");
  tip.hidden = true;
  frame.content.append(canvas, tip);

  function draw(): void {
    if (unmounted) return;
    const w = frame.content.clientWidth;
    const hgt = frame.content.clientHeight;
    const dpr = typeof devicePixelRatio === "number" && devicePixelRatio > 0 ? devicePixelRatio : 1;
    canvas.width = Math.max(1, Math.round(w * dpr));
    canvas.height = Math.max(1, Math.round(hgt * dpr));
    canvas.style.width = `${w}px`;
    canvas.style.height = `${hgt}px`;
    const rows = data?.rows ?? [];
    layout = treemap(
      rows.map((r) => ({ key: r.instrument, group: r.sector, value: r.mcap })),
      { x: 0, y: 0, w, h: hgt },
    );
    const g = canvas.getContext("2d");
    if (g === null) return;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, hgt);
    // v2 market map: black ground, sector captions with the cap-weighted move, tiles split by 1px of ground.
    const heat = HEAT_TOKENS.map((t) => readToken(t));
    const ground = readToken("--bg");
    const text = readToken("--text-strong");
    const caption = readToken("--text");
    const up = readToken("--up");
    const down = readToken("--down");
    const font = readToken("--font-ui");
    const full = IMAP_COLORS.find((c) => c.id === color)?.fullScale ?? 3;
    g.fillStyle = ground;
    g.fillRect(0, 0, w, hgt);
    for (const box of layout.groups) {
      if (box.inner.y <= box.rect.y + 2) continue;
      let wsum = 0;
      let vsum = 0;
      for (const [key] of layout.tiles) {
        const row = byKey.get(key);
        if (row === undefined || row.sector !== box.name) continue;
        const v = colorValue(row, color);
        if (v === null || row.mcap === null) continue;
        wsum += row.mcap;
        vsum += row.mcap * v;
      }
      const avg = wsum > 0 ? vsum / wsum : null;
      const label = box.name.toUpperCase();
      g.font = `500 10px ${font}`;
      g.textBaseline = "middle";
      g.textAlign = "left";
      g.fillStyle = caption;
      const maxW = Math.max(0, box.rect.w - 8);
      g.fillText(label, box.rect.x + 4, box.rect.y + 8, maxW);
      if (avg !== null) {
        const lw = Math.min(maxW, g.measureText(`${label} `).width);
        g.fillStyle = avg > 0 ? up : avg < 0 ? down : caption;
        g.fillText(`${fmtSigned(avg, 2)}%`, box.rect.x + 4 + lw, box.rect.y + 8, Math.max(0, maxW - lw));
      }
    }
    for (const [key, r] of layout.tiles) {
      const row = byKey.get(key);
      if (row === undefined) continue;
      g.fillStyle = heat[heatIndex(colorValue(row, color), full) + 3] ?? heat[3] ?? ground;
      g.fillRect(r.x, r.y, r.w, r.h);
      g.strokeStyle = ground;
      g.strokeRect(r.x + 0.5, r.y + 0.5, Math.max(0, r.w - 1), Math.max(0, r.h - 1));
      if (key === hover) {
        g.strokeStyle = text;
        g.strokeRect(r.x + 1, r.y + 1, Math.max(0, r.w - 2), Math.max(0, r.h - 2));
      }
      if (r.w < 34 || r.h < 18) continue;
      const big = r.w > 70 && r.h > 40;
      g.fillStyle = text;
      g.textAlign = "center";
      g.textBaseline = "middle";
      g.font = `600 ${big ? 12 : 10}px ${font}`;
      const cx = r.x + r.w / 2;
      const cy = r.y + r.h / 2;
      const v = colorValue(row, color);
      if (r.h >= 30) {
        g.fillText(row.symbol, cx, cy - 6, r.w - 4);
        g.font = `${big ? 11 : 9}px ${font}`;
        g.fillText(v === null ? "—" : `${fmtSigned(v, 2)}%`, cx, cy + 7, r.w - 4);
      } else g.fillText(row.symbol, cx, cy, r.w - 4);
      g.textAlign = "start";
    }
  }

  function renderTip(): void {
    const row = hover === null ? undefined : byKey.get(hover);
    const r = hover === null ? undefined : layout.tiles.get(hover);
    if (row === undefined || r === undefined) {
      tip.hidden = true;
      frame.setDetail(detailLine());
      return;
    }
    const pct = (v: number | null): string => (v === null ? "—" : `${fmtSigned(v, 2)}%`);
    tip.replaceChildren(
      h("div", "mon-tip__title", `${row.symbol} · ${row.name}`),
      h("div", "", `${row.sector}${row.industry ? ` · ${row.industry}` : ""}`),
      h("div", "", `Last ${fmtNumber(row.last, { dp: 2 })} ${row.currency ?? ""}`),
      h("div", "", `Day ${pct(row.chgPct)} · vs index ${pct(row.chgVsIndexPct)} · YTD ${pct(row.ytdPct)}`),
      h("div", "", `Mkt cap ${fmtCompact(row.mcap)} · volume ${fmtCompact(row.volume)}`),
    );
    tip.hidden = false;
    const cw = frame.content.clientWidth;
    const left = Math.min(Math.max(0, r.x + r.w + 4), Math.max(0, cw - 240));
    tip.style.left = `${left}px`;
    tip.style.top = `${Math.max(0, r.y)}px`;
    frame.setDetail(`${row.symbol} · ${row.name} · ${pct(colorValue(row, color))}`);
  }

  const detailLine = (): string => {
    if (data === null || demo) return demo ? "Demo data" : "";
    const sized = data.rows.filter((r) => r.mcap !== null && r.mcap > 0).length;
    const bits = [`${sized} of ${data.rows.length} members sized by market cap`];
    if (data.source.personalUse) bits.push(`${PERSONAL_USE_LABEL}, delayed`);
    return bits.join(" · ");
  };

  const onMove = (ev: MouseEvent): void => {
    const box = canvas.getBoundingClientRect();
    const key = hitTest(layout.tiles, ev.clientX - box.left, ev.clientY - box.top);
    if (key === hover) return;
    hover = key;
    draw();
    renderTip();
  };
  const onLeave = (): void => {
    hover = null;
    draw();
    renderTip();
  };
  canvas.addEventListener("mousemove", onMove);
  canvas.addEventListener("mouseleave", onLeave);

  const emptyState = (): { lead: string; rest: string } | null => {
    if (data === null) return hostError !== null ? { lead: IMAP_HOST_LEAD, rest: HOST_DOWN_REST } : null;
    if (data.rows.length > 0) return null;
    const s = data.source;
    if (s.state === "pending" || s.reason === NOT_KNOWN_AS_OF) return { lead: "Loading the heatmap…", rest: "The first scan is running; the panel asks again on its own." };
    if (needsPersonalUse(s.reason)) return { lead: IMAP_OFF_LEAD, rest: IMAP_OFF_REST };
    return { lead: IMAP_HOST_LEAD, rest: `The source did not answer (${reasonText(s.reason)}).` };
  };

  function render(): void {
    if (unmounted) return;
    indexSelect.update({ value: indexKey });
    colorSeg.update({ activeId: color });
    byKey = new Map((data?.rows ?? []).map((r) => [r.instrument, r] as const));
    const move = data?.indexChgPct ?? null;
    const label = IMAP_INDICES.find((i) => i.key === indexKey)?.label ?? "";
    indexMove.textContent = data === null ? "" : `${label} ${move === null ? "—" : `${fmtSigned(move, 2)}%`}`;
    indexMove.className = `mon-imap__move ui-tone--${move === null || move === 0 ? "neutral" : move > 0 ? "up" : "down"}`;
    frame.showEmpty(emptyState());
    frame.setProvenance({
      demo,
      personalUse: data?.source.personalUse === true && (data?.rows.length ?? 0) > 0,
      knownAtMs: (data?.rows.length ?? 0) > 0 ? (data?.source.knownAtMs ?? null) : null,
      refreshing: data?.refreshing === true,
    });
    draw();
    renderTip();
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      const key = indexKey;
      try {
        const buf = await queryUniverseDataset(hub, DATASET_HEATMAP, key, Date.now());
        if (unmounted || mine !== seq) return false;
        data = decodeHeatmap(buf);
        demo = hub.isDemoBuffer(buf);
        hostError = null;
      } catch (err) {
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
      return data.refreshing || data.source.state === "pending" || data.source.reason === NOT_KNOWN_AS_OF;
    },
    { everyMs: IMAP_POLL_MS, refreshMs: IMAP_REFRESH_POLL_MS, name: "IMAP" },
  );

  const resize =
    typeof ResizeObserver === "function"
      ? new ResizeObserver(() => {
          if (!unmounted) draw();
        })
      : undefined;
  resize?.observe(frame.content);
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
      canvas.removeEventListener("mousemove", onMove);
      canvas.removeEventListener("mouseleave", onLeave);
      indexSelect.destroy();
      colorSeg.destroy();
      frame.destroy();
    },
  };
}
