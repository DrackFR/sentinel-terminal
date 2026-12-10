// Sparkline overlay (SPEC-0021 §4.1): the sparkline column is an empty placeholder in Perspective; one canvas
// layered over the grid host paints every visible row's sparkline with the ui kit painter (C7), from the
// Datagrid's row/column geometry. The geometry is only read (getBoundingClientRect): the pack adds no style,
// listener or node inside the Datagrid's shadow root. Redraws are rAF-coalesced bursts after a data,
// selection or size change and while the pointer or wheel moves over the grid (scrolling).
import { paintSparkline } from "../../../ui/Sparkline";
import { readToken } from "../../../ui/tokens";
import type { Tone } from "../../../ui/types";

export interface SparkSeries {
  readonly values: readonly number[];
  /** Reference close (dotted baseline; the line is up/down against it). */
  readonly baseline: number | null;
}

export interface CellBox {
  /** The row's label-column text (maps back to a row key). */
  readonly label: string;
  /** Row box, relative to the host. */
  readonly row: { readonly top: number; readonly height: number; readonly left: number; readonly width: number };
  /** Sparkline cell box relative to the host, or null when the column is not shown. */
  readonly cell: { readonly left: number; readonly width: number } | null;
}

export interface GridGeometry {
  /** Visible body area (header excluded), relative to the host. */
  readonly clipTop: number;
  readonly clipBottom: number;
  readonly rows: readonly CellBox[];
}

/** Burst length after a trigger (follows smooth scrolls and late layouts). */
const BURST_MS = 450;
const INSET_X = 4;
const INSET_Y = 3;

type Rect = { top: number; left: number; width: number; height: number; bottom: number };

function datagridRoot(viewer: HTMLElement): ParentNode | null {
  const plugin = viewer.querySelector("perspective-viewer-datagrid") ?? viewer.shadowRoot?.querySelector("perspective-viewer-datagrid") ?? null;
  if (plugin === null) return null;
  return plugin.shadowRoot ?? plugin;
}

const text = (el: Element): string => (el.textContent ?? "").trim();

/** Reads the visible rows of the Datagrid under `viewer` (read-only). Null before the grid has drawn. */
export function readGridGeometry(host: HTMLElement, viewer: HTMLElement, sparkColumn: string, labelColumn: string): GridGeometry | null {
  const root = datagridRoot(viewer);
  const table = root?.querySelector("regular-table") ?? root?.querySelector("table") ?? null;
  if (table === null) return null;
  const headRows = table.querySelectorAll("thead tr");
  const head = headRows[headRows.length - 1];
  if (head === undefined) return null;
  const names = Array.from(head.children).map(text);
  const sparkAt = names.findIndex((n) => n === sparkColumn || n.startsWith(sparkColumn));
  const labelAt = names.findIndex((n) => n === labelColumn || n.startsWith(labelColumn));
  if (labelAt < 0) return null;
  const hostRect = host.getBoundingClientRect() as Rect;
  const headRect = head.getBoundingClientRect() as Rect;
  const tableRect = table.getBoundingClientRect() as Rect;
  const rows: CellBox[] = [];
  for (const tr of Array.from(table.querySelectorAll("tbody tr"))) {
    const cells = Array.from(tr.children);
    const labelCell = cells[labelAt];
    if (labelCell === undefined) continue;
    const r = tr.getBoundingClientRect() as Rect;
    const c = sparkAt >= 0 ? cells[sparkAt] : undefined;
    const cr = c?.getBoundingClientRect() as Rect | undefined;
    rows.push({
      label: text(labelCell),
      row: { top: r.top - hostRect.top, height: r.height, left: r.left - hostRect.left, width: r.width },
      cell: cr === undefined ? null : { left: cr.left - hostRect.left, width: cr.width },
    });
  }
  return { clipTop: headRect.bottom - hostRect.top, clipBottom: Math.min(tableRect.bottom, hostRect.bottom) - hostRect.top, rows };
}

/** y of `v` in a `[lo, hi]` box (the painter's own scaling, so the baseline lines up with the line). */
function scaleY(v: number, lo: number, hi: number, y: number, h: number): number {
  const span = hi - lo || 1;
  return y + h - ((v - lo) / span) * h;
}

/** Paints `geometry` onto `ctx` (CSS px scaled by `dpr`). Pure apart from the canvas calls. */
export function paintOverlay(
  ctx: CanvasRenderingContext2D,
  geometry: GridGeometry,
  seriesOf: (label: string) => SparkSeries | undefined,
  selectedLabel: string | null,
  dpr: number,
): void {
  ctx.save();
  ctx.beginPath();
  ctx.rect(0, geometry.clipTop * dpr, ctx.canvas.width, Math.max(0, geometry.clipBottom - geometry.clipTop) * dpr);
  ctx.clip();
  for (const r of geometry.rows) {
    if (r.row.top + r.row.height <= geometry.clipTop || r.row.top >= geometry.clipBottom) continue;
    if (selectedLabel !== null && r.label === selectedLabel) {
      ctx.fillStyle = readToken("--accent-dim");
      ctx.fillRect(r.row.left * dpr, r.row.top * dpr, r.row.width * dpr, r.row.height * dpr);
      ctx.fillStyle = readToken("--accent");
      ctx.fillRect(r.row.left * dpr, r.row.top * dpr, dpr, r.row.height * dpr);
    }
    const s = seriesOf(r.label);
    if (r.cell === null || s === undefined || s.values.length < 2) continue;
    const x = r.cell.left + INSET_X;
    const y = r.row.top + INSET_Y;
    const width = r.cell.width - 2 * INSET_X;
    const height = r.row.height - 2 * INSET_Y;
    if (width <= 0 || height <= 0) continue;
    const last = s.values[s.values.length - 1] ?? Number.NaN;
    const tone: Tone = s.baseline === null || last === s.baseline ? "neutral" : last > s.baseline ? "up" : "down";
    if (s.baseline !== null && Number.isFinite(s.baseline)) {
      let lo = s.baseline;
      let hi = s.baseline;
      for (const v of s.values) {
        if (Number.isFinite(v)) {
          lo = Math.min(lo, v);
          hi = Math.max(hi, v);
        }
      }
      const by = Math.round(scaleY(s.baseline, lo, hi, y, height) * dpr) + 0.5;
      ctx.save();
      ctx.setLineDash([dpr, 2 * dpr]);
      ctx.strokeStyle = readToken("--line");
      ctx.lineWidth = dpr;
      ctx.beginPath();
      ctx.moveTo(x * dpr, by);
      ctx.lineTo((x + width) * dpr, by);
      ctx.stroke();
      ctx.restore();
    }
    paintSparkline(ctx, s.values, { x, y, width, height, tone, dpr, ...(s.baseline !== null ? { baseline: s.baseline } : {}) });
  }
  ctx.restore();
}

export interface SparkOverlayOptions {
  readonly host: HTMLElement;
  readonly viewer: HTMLElement;
  readonly sparkColumn: string;
  readonly labelColumn: string;
}

export interface SparkOverlay {
  readonly canvas: HTMLCanvasElement;
  /** Series by row label. */
  setSeries(byLabel: ReadonlyMap<string, SparkSeries>): void;
  setSelected(label: string | null): void;
  setVisible(visible: boolean): void;
  /** Starts a redraw burst (after a data or layout change). */
  schedule(): void;
  dispose(): void;
}

const raf = (cb: () => void): number =>
  typeof requestAnimationFrame === "function" ? requestAnimationFrame(cb) : (setTimeout(cb, 16) as unknown as number);
const cancelRaf = (id: number): void => {
  if (typeof cancelAnimationFrame === "function") cancelAnimationFrame(id);
  else clearTimeout(id);
};

export function createSparkOverlay(opts: SparkOverlayOptions): SparkOverlay {
  const canvas = document.createElement("canvas");
  canvas.className = "mon-spark-overlay";
  canvas.setAttribute("aria-hidden", "true");
  opts.host.append(canvas);
  let series: ReadonlyMap<string, SparkSeries> = new Map();
  let selected: string | null = null;
  let visible = true;
  let disposed = false;
  let frame: number | null = null;
  let until = 0;

  const draw = (): void => {
    const ctx = canvas.getContext("2d");
    if (ctx === null) return;
    const dpr = typeof devicePixelRatio === "number" && devicePixelRatio > 0 ? devicePixelRatio : 1;
    const w = opts.host.clientWidth;
    const h = opts.host.clientHeight;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
      canvas.style.width = `${w}px`;
      canvas.style.height = `${h}px`;
    }
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    const geometry = readGridGeometry(opts.host, opts.viewer, opts.sparkColumn, opts.labelColumn);
    if (geometry === null) return;
    paintOverlay(ctx, geometry, (label) => series.get(label), selected, dpr);
  };

  const tick = (): void => {
    frame = null;
    if (disposed || !visible) return;
    draw();
    if (performance.now() < until) frame = raf(tick);
  };

  const schedule = (): void => {
    if (disposed || !visible) return;
    until = performance.now() + BURST_MS;
    if (frame === null) frame = raf(tick);
  };

  const onMove = (): void => schedule();
  opts.host.addEventListener("wheel", onMove, { passive: true });
  opts.host.addEventListener("pointermove", onMove, { passive: true });
  opts.host.addEventListener("pointerdown", onMove, { passive: true });
  const resize = typeof ResizeObserver === "function" ? new ResizeObserver(() => schedule()) : undefined;
  resize?.observe(opts.host);
  // Theme, colour or font change: a redraw burst re-reads the tokens (and outlasts the grid's own restyle).
  const THEME_EVENT = "sentinel:themechange";
  document.addEventListener(THEME_EVENT, onMove);

  return {
    canvas,
    setSeries(next) {
      series = next;
      schedule();
    },
    setSelected(label) {
      selected = label;
      schedule();
    },
    setVisible(next) {
      visible = next;
      if (!next && frame !== null) {
        cancelRaf(frame);
        frame = null;
      }
      if (next) schedule();
    },
    schedule,
    dispose() {
      if (disposed) return;
      disposed = true;
      if (frame !== null) cancelRaf(frame);
      frame = null;
      opts.host.removeEventListener("wheel", onMove);
      opts.host.removeEventListener("pointermove", onMove);
      opts.host.removeEventListener("pointerdown", onMove);
      document.removeEventListener(THEME_EVENT, onMove);
      resize?.disconnect();
      canvas.remove();
    },
  };
}
