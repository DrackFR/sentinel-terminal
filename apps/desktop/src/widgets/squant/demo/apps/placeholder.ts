// Generic placeholder generator: one small, seeded output per OutputSpec. Used only until an app's
// dedicated generator exists (each sample app replaces it with its own module).
import type { DotWidgetSpec } from "../../apps/contracts";
import { buildArrow, date, f64, utf8, weekdays } from "../arrow";
import { mulberry32, normal, round } from "../prng";
import { type DemoAppDef, type DemoOutput, shortHash } from "./types";

export function placeholderApp(spec: DotWidgetSpec, appIndex: number, templateId: string): DemoAppDef {
  return {
    spec,
    version: "1.0.0",
    origin: "builtin",
    appIndex,
    templateId,
    generate(_params, ctx) {
      const rng = mulberry32(ctx.seed);
      const meta = { asOf: ctx.asOf, queryHash: shortHash(spec.name) };
      const outputs: DemoOutput[] = spec.outputs.map((o) => {
        const cats = ["Sector A", "Sector B", "Sector C", "Sector D"];
        switch (o.kind) {
          case "TimeSeries": {
            const days = weekdays("2026-09-01", "2026-12-07");
            let v = 100;
            const vals = days.map(() => round((v += normal(rng, 0, 1)), 3));
            return { id: o.id, kind: o.kind, rows: days.length, arrow: buildArrow({ time: date(days), value: f64(vals) }, meta) };
          }
          case "Kpi":
            return { id: o.id, kind: o.kind, rows: 1, arrow: buildArrow({ label: utf8(["Value"]), value: f64([round(rng(), 3)]), display: utf8([round(rng(), 3).toFixed(3)]) }, meta) };
          case "Text":
            return { id: o.id, kind: o.kind, rows: 1, arrow: buildArrow({ text: utf8([`${spec.title}: demo output.`]) }, meta) };
          case "Choropleth":
            return { id: o.id, kind: o.kind, rows: 3, arrow: buildArrow({ iso3: utf8(["BRA", "USA", "DEU"]), value: f64([1, 2, 3]) }, meta) };
          case "Radar":
          case "Line":
          case "Bar":
          case "Scatter":
          case "Table":
          default:
            return { id: o.id, kind: o.kind, rows: cats.length, arrow: buildArrow({ category: utf8(cats), value: f64(cats.map(() => round(normal(rng), 3))) }, { ...meta, key: "category" }) };
        }
      });
      return { outputs, progress: { total: 5, message: (done, total) => `${done}/${total} completed` } };
    },
  };
}
