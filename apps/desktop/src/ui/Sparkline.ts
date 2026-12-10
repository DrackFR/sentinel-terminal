// Sparkline (SPEC-0020 §4.12): canvas 2D, DPR-aware, token colors via readToken; no timers.
import { readToken } from "./tokens";
import { type Tone, type UiComponent, h } from "./types";

export interface SparkPaintOptions {
  x: number;
  y: number;
  width: number;
  height: number;
  tone?: Tone;
  area?: boolean;
  baseline?: number;
  dpr?: number;
}

const TONE_TOKEN: Readonly<Record<Tone, `--${string}`>> = {
  neutral: "--text-muted",
  accent: "--accent",
  up: "--up",
  down: "--down",
  warn: "--warn",
};
const FILL_TOKEN: Readonly<Record<Tone, `--${string}`>> = {
  neutral: "--glass",
  accent: "--accent-dim",
  up: "--up-fill",
  down: "--down-fill",
  warn: "--glass",
};

/** Pure painter: identical inputs give an identical canvas call sequence. */
export function paintSparkline(ctx: CanvasRenderingContext2D, values: Float64Array | readonly number[], o: SparkPaintOptions): void {
  const n = values.length;
  if (n < 2 || o.width <= 0 || o.height <= 0) return;
  const dpr = o.dpr ?? 1;
  let lo = Number.POSITIVE_INFINITY;
  let hi = Number.NEGATIVE_INFINITY;
  for (let i = 0; i < n; i += 1) {
    const v = values[i] as number;
    if (Number.isFinite(v)) {
      lo = Math.min(lo, v);
      hi = Math.max(hi, v);
    }
  }
  if (o.baseline !== undefined) {
    lo = Math.min(lo, o.baseline);
    hi = Math.max(hi, o.baseline);
  }
  if (!Number.isFinite(lo)) return;
  const span = hi - lo || 1;
  const px = (i: number): number => (o.x + (i / (n - 1)) * o.width) * dpr;
  const py = (v: number): number => (o.y + o.height - ((v - lo) / span) * o.height) * dpr;
  const tone = o.tone ?? "neutral";
  ctx.beginPath();
  for (let i = 0; i < n; i += 1) {
    const v = values[i] as number;
    if (i === 0) ctx.moveTo(px(i), py(v));
    else ctx.lineTo(px(i), py(v));
  }
  if (o.area === true) {
    ctx.save();
    ctx.lineTo(px(n - 1), (o.y + o.height) * dpr);
    ctx.lineTo(px(0), (o.y + o.height) * dpr);
    ctx.closePath();
    // The one allowed gradient: canvas-only area fade to transparent.
    const g = ctx.createLinearGradient(0, o.y * dpr, 0, (o.y + o.height) * dpr);
    g.addColorStop(0, readToken(FILL_TOKEN[tone]));
    g.addColorStop(1, "transparent");
    ctx.fillStyle = g;
    ctx.fill();
    ctx.restore();
    ctx.beginPath();
    for (let i = 0; i < n; i += 1) {
      const v = values[i] as number;
      if (i === 0) ctx.moveTo(px(i), py(v));
      else ctx.lineTo(px(i), py(v));
    }
  }
  ctx.strokeStyle = readToken(TONE_TOKEN[tone]);
  ctx.lineWidth = dpr;
  ctx.stroke();
}

export interface SparklineProps {
  values: readonly number[];
  width: number;
  height: number;
  tone?: Tone;
  area?: boolean;
  baseline?: number;
}

export function Sparkline(props: SparklineProps): UiComponent<SparklineProps> {
  let p = { ...props };
  const el = h("span", "ui-spark");
  const canvas = h("canvas", "ui-spark__canvas");
  el.append(canvas);
  el.setAttribute("role", "img");
  const render = (): void => {
    const dpr = globalThis.devicePixelRatio || 1;
    canvas.width = Math.round(p.width * dpr);
    canvas.height = Math.round(p.height * dpr);
    canvas.style.setProperty("width", `${p.width}px`);
    canvas.style.setProperty("height", `${p.height}px`);
    const ctx = canvas.getContext("2d");
    if (ctx === null) return;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    paintSparkline(ctx, p.values, {
      x: 0.5,
      y: 0.5,
      width: p.width - 1,
      height: p.height - 1,
      dpr,
      ...(p.tone !== undefined ? { tone: p.tone } : {}),
      ...(p.area !== undefined ? { area: p.area } : {}),
      ...(p.baseline !== undefined ? { baseline: p.baseline } : {}),
    });
  };
  render();
  // Theme, colour or font change: repaint with the new tokens (the token cache is already cleared).
  const onTheme = (): void => render();
  document.addEventListener("sentinel:themechange", onTheme);
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      document.removeEventListener("sentinel:themechange", onTheme);
      el.remove();
    },
  };
}
