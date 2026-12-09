// `Line` renderer (SPEC-0016 §4.5): Canvas 2D lines over a numeric or date x (≤ 8 series), e.g. a
// return distribution or a short score history. The chart model lives in `./line-model` (shared
// with the Table renderer's compact chart); options are read only through `sanitizeOptions`.
import { decodeArrow, renderOptions } from "../../shared/arrow";
import type { OutputRenderer } from "../contracts";
import { mountCanvasChart } from "./canvas";
import { type LineData, lineDataFrom, lineModel } from "./line-model";
import { mergedOptions } from "./options";
import { TABLE_RENDERER } from "./table";

export { type LineData, type LineSeries, lineDataFrom, lineModel } from "./line-model";

/** Line data from an Arrow buffer: the output's `squant.render` options over the host options. */
export function lineData(buf: ArrayBuffer, base: Readonly<Record<string, unknown>>): LineData & { readonly compact: boolean } {
  const t = decodeArrow(buf);
  const o = mergedOptions("Line", base, renderOptions(t.metadata));
  return { ...lineDataFrom(t, o), compact: o.compact === true };
}

export const LINE_RENDERER: OutputRenderer = {
  kind: "Line",
  render(container, arrow, options) {
    let buf = arrow;
    const data = lineData(arrow, options);
    const first = lineModel(data, { compact: data.compact });
    const chart = mountCanvasChart(container, { kind: "line", label: "Line chart", data: () => buf, table: TABLE_RENDERER }, first.model, first.legend);
    return {
      update(next) {
        buf = next;
        const d = lineData(next, options);
        const m = lineModel(d, { compact: d.compact });
        chart.setModel(m.model, m.legend);
      },
      setVisible: (v) => chart.setVisible(v),
      dispose: () => chart.dispose(),
    };
  },
};
