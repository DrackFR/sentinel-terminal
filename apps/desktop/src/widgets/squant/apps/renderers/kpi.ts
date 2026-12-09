// `Kpi` renderer (SPEC-0016 §4.5): a row of kit StatFigures. Arrow shape: `label` (Utf8), `value`
// (F64), optional `display` (Utf8, preformatted), `sub` (Utf8, small caption under the figure) and,
// for hero tiles, `delta` (Utf8, e.g. "+12.8 vs Nov"), `delta_tone` (Utf8: up | down | neutral |
// accent | warn; default from the delta's sign) and `spark` (Utf8 "84.3,71.5,…" or a list column,
// oldest first) drawn as a kit Sparkline beside the figure, with `spark_label` (Utf8 caption, e.g.
// "12m"). Any delta or spark switches the row to hero tiles (option `tiles: false` keeps the plain
// row). Option `size: "h2" | "h3"`.
import { Sparkline, StatFigure, type Tone, fmtNumber } from "../../../../ui";
import { type DecodedTable, decodeArrow, strings } from "../../shared/arrow";
import { el } from "../../shared/dom";
import type { OutputRenderer } from "../contracts";
import { sanitizeOptions } from "./options";

const TONES: ReadonlySet<string> = new Set(["up", "down", "neutral", "accent", "warn"]);

/** Numbers of a spark cell: comma/space-separated text or a list value. */
export function sparkValues(v: unknown): number[] {
  if (v === null || v === undefined) return [];
  if (Array.isArray(v)) return v.map(Number).filter((x) => Number.isFinite(x));
  const text = String(v);
  return (text.match(/[-−]?\d+(?:\.\d+)?(?:e[-+]?\d+)?/gi) ?? []).map((s) => Number(s.replace("−", "-"))).filter((x) => Number.isFinite(x));
}

function optStrings(t: DecodedTable, name: string): string[] | undefined {
  return t.columns.some((c) => c.name === name) ? strings(t, name) : undefined;
}

function toneOfDelta(text: string): Tone {
  const s = text.trim();
  if (s.startsWith("+")) return "up";
  if (s.startsWith("−") || s.startsWith("-")) return "down";
  return "neutral";
}

export const KPI_RENDERER: OutputRenderer = {
  kind: "Kpi",
  render(container, arrow, options) {
    const root = el("div", "sq-out-kpi");
    container.append(root);
    let parts: { destroy(): void }[] = [];
    const o = sanitizeOptions("Kpi", options);
    const size = o.size === "h3" ? "h3" : "h2";
    const paint = (buf: ArrayBuffer): void => {
      for (const f of parts) f.destroy();
      parts = [];
      const t = decodeArrow(buf);
      const labels = strings(t, "label");
      const display = optStrings(t, "display");
      const subs = optStrings(t, "sub");
      const deltas = optStrings(t, "delta");
      const tones = optStrings(t, "delta_tone");
      const sparkCol = t.columns.find((c) => c.name === "spark");
      const sparkLabels = optStrings(t, "spark_label");
      const values = t.columns.find((c) => c.name === "value")?.values ?? [];
      const tiles = o.tiles !== false && (deltas !== undefined || sparkCol !== undefined);
      root.classList.toggle("sq-out-kpi--tiles", tiles);
      root.replaceChildren();
      labels.forEach((lab, i) => {
        const v = values[i];
        const text = display?.[i] ?? (typeof v === "number" ? fmtNumber(v, { dp: 2 }) : "—");
        const delta = deltas?.[i] ?? "";
        const rawTone = tones?.[i] ?? "";
        const tone: Tone = TONES.has(rawTone) ? (rawTone as Tone) : toneOfDelta(delta);
        const fig = StatFigure({ label: lab, value: text, size, ...(delta !== "" ? { delta: { value: delta, tone } } : {}) });
        parts.push(fig);
        const cell = el("div", "sq-out-kpi__cell");
        const main = el("div", "sq-out-kpi__main");
        main.append(fig.el);
        const sub = subs?.[i];
        // The caption may truncate in a tile: its full text is its title.
        const caption = (): HTMLElement => {
          const n = el("div", "sq-out-kpi__sub", sub);
          n.title = sub ?? "";
          return n;
        };
        if (sub !== undefined && sub !== "") main.append(caption());
        cell.append(tiles ? main : fig.el);
        if (!tiles && sub !== undefined && sub !== "") cell.append(caption());
        const spark = sparkValues(sparkCol?.values[i]);
        if (tiles && spark.length >= 2) {
          const box = el("div", "sq-out-kpi__spark");
          const line = Sparkline({ values: spark, width: 76, height: 26, tone: tone === "neutral" ? "accent" : tone, area: true });
          parts.push(line);
          box.append(line.el);
          const cap = sparkLabels?.[i] ?? "";
          if (cap !== "") box.append(el("span", "sq-out-kpi__spark-cap", cap));
          box.setAttribute("aria-label", `${lab} history ${spark.map((x) => fmtNumber(x, { dp: 1 })).join(", ")}`);
          cell.append(box);
        }
        root.append(cell);
      });
    };
    paint(arrow);
    return {
      update: paint,
      setVisible(visible) {
        root.hidden = !visible;
      },
      dispose() {
        for (const f of parts) f.destroy();
        parts = [];
        root.remove();
      },
    };
  },
};
