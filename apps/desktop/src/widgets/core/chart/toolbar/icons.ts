// Chart top-bar glyphs the shared kit does not carry (SPEC-0008 §4.4: fullscreen "⤢" and the
// camera hairline icon). Drawn like the kit icons: 1px strokes over `currentColor` on a 12x12 grid.

const SVG_NS = ["http", "www.w3.org/2000/svg"].join("://");

export type ChartGlyph = "camera" | "fullscreen";

const PATHS: Readonly<Record<ChartGlyph, readonly string[]>> = {
  camera: ["M1.5 4h2.2l1-1.5h2.6l1 1.5h2.2v5.5h-9z", "M6 5.1a1.75 1.75 0 1 0 0 3.5a1.75 1.75 0 1 0 0-3.5z"],
  fullscreen: ["M7 1.8h3.2V5", "M10.2 1.8L6.8 5.2", "M5 10.2H1.8V7", "M1.8 10.2l3.4-3.4"],
};

export function chartGlyph(name: ChartGlyph, size: 12 | 14 = 12): SVGElement {
  const svg = document.createElementNS(SVG_NS, "svg") as SVGElement;
  svg.setAttribute("viewBox", "0 0 12 12");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  svg.setAttribute("class", `ui-icon chart-glyph chart-glyph--${name}`);
  for (const d of PATHS[name]) {
    const p = document.createElementNS(SVG_NS, "path");
    p.setAttribute("d", d);
    p.setAttribute("fill", "none");
    p.setAttribute("stroke", "currentColor");
    p.setAttribute("stroke-width", "1");
    p.setAttribute("stroke-linecap", "round");
    p.setAttribute("stroke-linejoin", "round");
    svg.append(p);
  }
  return svg;
}
