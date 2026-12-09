// `Kpi` renderer (SPEC-0016 §4.5): a row of kit StatFigures. Arrow shape: `label` (Utf8), `value`
// (F64), optional `display` (Utf8, preformatted) and `sub` (Utf8, small caption under the figure).
import { StatFigure, fmtNumber } from "../../../../ui";
import { decodeArrow, strings } from "../../shared/arrow";
import { el } from "../../shared/dom";
import type { OutputRenderer } from "../contracts";

export const KPI_RENDERER: OutputRenderer = {
  kind: "Kpi",
  render(container, arrow, options) {
    const root = el("div", "sq-out-kpi");
    container.append(root);
    let figures: { destroy(): void }[] = [];
    const size = options["size"] === "h3" ? "h3" : "h2";
    const paint = (buf: ArrayBuffer): void => {
      for (const f of figures) f.destroy();
      figures = [];
      const t = decodeArrow(buf);
      const labels = strings(t, "label");
      const display = t.columns.some((c) => c.name === "display") ? strings(t, "display") : undefined;
      const subs = t.columns.some((c) => c.name === "sub") ? strings(t, "sub") : undefined;
      const values = t.columns.find((c) => c.name === "value")?.values ?? [];
      root.replaceChildren();
      labels.forEach((lab, i) => {
        const v = values[i];
        const text = display?.[i] ?? (typeof v === "number" ? fmtNumber(v, { dp: 2 }) : "—");
        const fig = StatFigure({ label: lab, value: text, size });
        figures.push(fig);
        const cell = el("div", "sq-out-kpi__cell");
        cell.append(fig.el);
        const sub = subs?.[i];
        if (sub !== undefined && sub !== "") cell.append(el("div", "sq-out-kpi__sub", sub));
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
        for (const f of figures) f.destroy();
        figures = [];
        root.remove();
      },
    };
  },
};
