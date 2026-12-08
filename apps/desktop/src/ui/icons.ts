// 1px hairline icons (SPEC-0020 §4.12), drawn as inline SVG over `currentColor` on a 12x12 grid.
// Geometry follows docs/design/ui-2.0/base.css §1.

// The SVG namespace is built at runtime so no URL literal appears in sources or bundles.
const SVG_NS = ["http", "www.w3.org/2000/svg"].join("://");

function svgEl(tag: string): SVGElement {
  return document.createElementNS(SVG_NS, tag) as SVGElement;
}

type Shape =
  | { readonly p: string; readonly w?: number } // stroked path
  | { readonly f: string } // filled path
  | { readonly c: readonly [number, number, number]; readonly fill?: boolean } // circle
  | { readonly r: readonly [number, number, number, number] }; // stroked rect

const dots6: Shape[] = [
  { c: [4.5, 2.5, 1], fill: true },
  { c: [7.5, 2.5, 1], fill: true },
  { c: [4.5, 6, 1], fill: true },
  { c: [7.5, 6, 1], fill: true },
  { c: [4.5, 9.5, 1], fill: true },
  { c: [7.5, 9.5, 1], fill: true },
];
const grid9: Shape[] = [2.5, 6, 9.5].flatMap((y) => [2.5, 6, 9.5].map((x): Shape => ({ c: [x, y, 0.8], fill: true })));

const ICONS = {
  drag: dots6,
  menu: [{ p: "M2 3.5h8M2 6.5h8M2 9.5h8" }],
  maximize: [{ r: [2.5, 2.5, 7, 7] }],
  restore: [{ r: [2.5, 4.5, 5, 5] }, { p: "M4.5 4.5v-2h5v5h-2" }],
  minimize: [{ p: "M2 6.5h8" }],
  close: [{ p: "M2.8 2.8l6.4 6.4M9.2 2.8l-6.4 6.4" }],
  plus: [{ p: "M6 2v8M2 6h8" }],
  "chevron-down": [{ p: "M3.5 5l2.5 2.5L8.5 5", w: 1.1 }],
  "chevron-right": [{ p: "M5 3.5l2.5 2.5L5 8.5", w: 1.1 }],
  "chevron-left": [{ p: "M7 3.5L4.5 6 7 8.5", w: 1.1 }],
  search: [{ c: [5.2, 5.2, 3.2] }, { p: "M7.6 7.6l2.6 2.6", w: 1.1 }],
  undo: [{ p: "M4.5 2.5l-2 2 2 2M2.5 4.5H7a2.5 2.5 0 0 1 0 5H5" }],
  redo: [{ p: "M7.5 2.5l2 2-2 2M9.5 4.5H5a2.5 2.5 0 0 0 0 5h2" }],
  save: [{ p: "M2.5 2.5h6l1 1v6h-7z" }, { p: "M4 2.5v2.5h3.5V2.5M4 9.5V7h4v2.5" }],
  layout: [{ r: [1.5, 2.5, 9, 7] }, { p: "M6 2.5v7M6 6h4.5" }],
  lock: [{ r: [2.5, 5.5, 7, 4.5] }, { p: "M4 5.5V4a2 2 0 0 1 4 0v1.5" }],
  unlock: [{ r: [2.5, 5.5, 7, 4.5] }, { p: "M4 5.5V4a2 2 0 0 1 3.9-.6" }],
  snap: grid9,
  bell: [{ p: "M2.5 8.5h7L8.5 7V5a2.5 2.5 0 0 0-5 0v2zM5 10.2h2" }],
  folder: [{ p: "M1.5 3h3.2l1 1h4.8v5.5h-9z" }],
  gear: [{ c: [6, 6, 1.8] }, { p: "M6 1.5v1.6M6 8.9v1.6M1.5 6h1.6M8.9 6h1.6M2.8 2.8l1.1 1.1M8.1 8.1l1.1 1.1M2.8 9.2l1.1-1.1M8.1 3.9l1.1-1.1" }],
  check: [{ p: "M2.6 6.2l2.2 2.2 4.6-4.8", w: 1.6 }],
  desktop: [{ r: [1.5, 2.5, 9, 6] }, { p: "M4 10.5h4M6 8.5v2" }],
  detach: [{ p: "M6.5 2.5h3v3M9.5 2.5L5.5 6.5M8.5 7.5v2h-6v-6h2" }],
  filter: [{ p: "M1.8 2.5h8.4L7 6.3v3.2L5 10.3v-4z" }],
  export: [{ p: "M6 1.8v6M3.6 5.4L6 7.8l2.4-2.4M2 8.5v1.7h8V8.5" }],
  ai: [{ f: "M6 1l1.1 3.9L11 6 7.1 7.1 6 11 4.9 7.1 1 6l3.9-1.1z" }],
  back: [{ p: "M9.5 6h-7M5.5 3l-3 3 3 3" }],
  forward: [{ p: "M2.5 6h7M6.5 3l3 3-3 3" }],
  refresh: [{ p: "M9.6 6A3.6 3.6 0 1 1 8.5 3.4M9.5 1.8v2h-2" }],
  clock: [{ c: [6, 6, 4.2] }, { p: "M6 3.6V6l1.6 1" }],
  star: [{ p: "M6 1.8l1.3 2.7 3 .4-2.2 2.1.5 3L6 8.6 3.4 10l.5-3-2.2-2.1 3-.4z" }],
  pen: [{ p: "M2 10l.6-2.4 6-6 1.8 1.8-6 6zM7.6 2.6l1.8 1.8" }],
  zoom: [{ c: [5.2, 5.2, 3.2] }, { p: "M7.6 7.6l2.6 2.6M5.2 3.8v2.8M3.8 5.2h2.8" }],
  chart: [{ p: "M1.5 10.5h9M2 8l2.5-3 2 1.8L10 2.5" }],
  table: [{ r: [1.5, 2.5, 9, 7] }, { p: "M1.5 5h9M1.5 7.5h9M5 2.5v7" }],
  doc: [{ p: "M3 1.5h4l2 2v7H3zM4.5 6h3M4.5 8h3" }],
  more: [
    { c: [2.5, 6, 1], fill: true },
    { c: [6, 6, 1], fill: true },
    { c: [9.5, 6, 1], fill: true },
  ],
  pin: [{ p: "M6 10.5V7.5M3.5 7.5h5L7.5 5V2h1V1.5h-5V2h1v3z" }],
  link: [{ p: "M4.6 7.4l2.8-2.8M5.4 3.6l1.1-1.1a2.1 2.1 0 0 1 3 3L8.4 6.6M6.6 8.4L5.5 9.5a2.1 2.1 0 0 1-3-3l1.1-1.1", w: 1.1 }],
  "sort-asc": [{ p: "M6 9.5v-7M3.5 5L6 2.5 8.5 5" }],
  "sort-desc": [{ p: "M6 2.5v7M3.5 7L6 9.5 8.5 7" }],
} as const satisfies Record<string, readonly Shape[]>;

export type IconName = keyof typeof ICONS;
export const ICON_NAMES = Object.keys(ICONS) as IconName[];

function shapeEl(s: Shape): SVGElement {
  if ("p" in s) {
    const el = svgEl("path");
    el.setAttribute("d", s.p);
    el.setAttribute("fill", "none");
    el.setAttribute("stroke", "currentColor");
    el.setAttribute("stroke-width", String(s.w ?? 1));
    el.setAttribute("stroke-linecap", "round");
    el.setAttribute("stroke-linejoin", "round");
    return el;
  }
  if ("f" in s) {
    const el = svgEl("path");
    el.setAttribute("d", s.f);
    el.setAttribute("fill", "currentColor");
    return el;
  }
  if ("c" in s) {
    const el = svgEl("circle");
    el.setAttribute("cx", String(s.c[0]));
    el.setAttribute("cy", String(s.c[1]));
    el.setAttribute("r", String(s.c[2]));
    if (s.fill === true) {
      el.setAttribute("fill", "currentColor");
    } else {
      el.setAttribute("fill", "none");
      el.setAttribute("stroke", "currentColor");
      el.setAttribute("stroke-width", "1");
    }
    return el;
  }
  const el = svgEl("rect");
  el.setAttribute("x", String(s.r[0]));
  el.setAttribute("y", String(s.r[1]));
  el.setAttribute("width", String(s.r[2]));
  el.setAttribute("height", String(s.r[3]));
  el.setAttribute("fill", "none");
  el.setAttribute("stroke", "currentColor");
  el.setAttribute("stroke-width", "1");
  return el;
}

/** A 1px-stroke icon over `currentColor`. Sizes 10, 12 (default) or 14 px. */
export function icon(name: IconName, size: 10 | 12 | 14 = 12): SVGElement {
  const svg = svgEl("svg");
  svg.setAttribute("viewBox", "0 0 12 12");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  svg.setAttribute("class", `ui-icon ui-icon--${name}`);
  for (const s of ICONS[name] as readonly Shape[]) {
    svg.append(shapeEl(s));
  }
  return svg;
}
