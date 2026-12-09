// `Text` renderer (SPEC-0016 §4.5): one paragraph per row of the first Utf8 column, set with
// `textContent` only — user text is never parsed as HTML.
import { decodeArrow } from "../../shared/arrow";
import { el } from "../../shared/dom";
import type { OutputRenderer } from "../contracts";

export const TEXT_RENDERER: OutputRenderer = {
  kind: "Text",
  render(container, arrow) {
    const root = el("div", "sq-out-text");
    container.append(root);
    const paint = (buf: ArrayBuffer): void => {
      const t = decodeArrow(buf);
      const col = t.columns.find((c) => c.name === "text") ?? t.columns[0];
      root.replaceChildren(...(col?.values ?? []).map((v) => el("p", "sq-out-text__p", v === null ? "" : String(v))));
    };
    paint(arrow);
    return {
      update: paint,
      setVisible(visible) {
        root.hidden = !visible;
      },
      dispose() {
        root.remove();
      },
    };
  },
};
