// SPEC-0016 §4.5 (A1.1, P-1): every `squant.render` object the demo generators write uses only the
// §4.5 keys of its output kind, with values of the declared types (token-name colours and tones,
// closed formats): sanitizing it changes nothing. Kinds without an M1 renderer (Scatter) are
// SPEC-0017's and not checked here.
import { describe, expect, it } from "vitest";
import { RENDER_OPTION_KEYS, type RenderOptionsByKind } from "../apps/contracts";
import { sanitizeOptions } from "../apps/renderers/options";
import { DEMO_APPS, DEMO_BASE_SEED } from "../demo/apps/index";
import { DEMO_AS_OF } from "../demo/universe";
import { initialValues } from "../shared/params";
import { decodeArrow, renderOptions } from "../shared/arrow";

describe("generator render options are within the §4.5 contract", () => {
  it.each(DEMO_APPS.map((a) => [a.spec.name, a] as const))(".%s writes only declared keys and types", (_name, app) => {
    for (const asOf of [DEMO_AS_OF, "2024-06-28T21:00:00Z"]) {
      const run = app.generate(initialValues(app.spec), { seed: DEMO_BASE_SEED + app.appIndex, asOf });
      for (const o of run.outputs) {
        if (!(o.kind in RENDER_OPTION_KEYS)) continue;
        const raw = renderOptions(decodeArrow(o.arrow).metadata);
        expect(sanitizeOptions(o.kind as keyof RenderOptionsByKind, raw), `${app.spec.name}.${o.id}`).toEqual(raw);
      }
    }
  });
});
