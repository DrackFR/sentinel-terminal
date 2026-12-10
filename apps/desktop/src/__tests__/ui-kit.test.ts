// @vitest-environment jsdom
// SPEC-0020 §4.12 UI kit: exact exports, render/update/destroy without leaked listeners, keyboard
// operation, DataTable caps, formatting (A1 PersonalBB P-27 (semantics)) and market phase vectors.
import { afterEach, describe, expect, it } from "vitest";
import * as kit from "../ui";
import { TABLE_ROW_CAP, TABLE_ROW_PX_XS } from "../ui/DataTable";
import { MARKET_SESSIONS, formatMsToChange, marketPhase, sessionStateAt } from "../ui/market-phase";
import { clearLogs, recentLogs } from "../telemetry/logger";

const EXPORTS = [
  "Button",
  "TextInput",
  "Chip",
  "renderTags",
  "tag",
  "tagStrip",
  "Tabs",
  "Segmented",
  "Select",
  "Checkbox",
  "Radio",
  "Switch",
  "Slider",
  "TreeNav",
  "openMenu",
  "attachTooltip",
  "openPopover",
  "KeyValue",
  "StatFigure",
  "Statement",
  "EmptyState",
  "DataTable",
  "InlineBar",
  "Sparkline",
  "paintSparkline",
  "HeatCell",
  "heatStep",
  "PanelToolbar",
  "DemoBadge",
  "icon",
  "readToken",
  "clearTokenCache",
  "fmtNumber",
  "fmtPct",
  "fmtSigned",
  "fmtCompact",
  "fmtDate",
  "toneOf",
  "priceDigits",
  "changeOf",
  "formatChange",
  "marketPhase",
  "sessionStateAt",
  "MARKET_SESSIONS",
  "MARKET_PHASE_LABEL",
  "TWENTY_FOUR_SEVEN_CLASSES",
  "getPanelHost",
  "registerPanelHost",
];

/**
 * Records listeners added during `fn` and later removals. A listener still counts as live after
 * destroy() only when its target is the document, the window or a node still in the document
 * (listeners on detached, discarded nodes die with them).
 */
function trackListeners<T>(fn: () => T): { value: T; live: () => number } {
  const live = new Map<unknown, EventTarget>();
  const origAdd = EventTarget.prototype.addEventListener;
  const origRemove = EventTarget.prototype.removeEventListener;
  EventTarget.prototype.addEventListener = function (this: EventTarget, type: string, l: EventListenerOrEventListenerObject | null, o?: boolean | AddEventListenerOptions) {
    if (l !== null) live.set(l, this);
    origAdd.call(this, type, l, o);
  };
  EventTarget.prototype.removeEventListener = function (this: EventTarget, type: string, l: EventListenerOrEventListenerObject | null, o?: boolean | EventListenerOptions) {
    live.delete(l);
    origRemove.call(this, type, l, o);
  };
  try {
    return {
      value: fn(),
      live: () => [...live.values()].filter((t) => t === document || t === window || (t instanceof Node && t.isConnected)).length,
    };
  } finally {
    EventTarget.prototype.addEventListener = origAdd;
    afterRemove.push(() => {
      EventTarget.prototype.removeEventListener = origRemove;
    });
  }
}
const afterRemove: (() => void)[] = [];
afterEach(() => {
  for (const f of afterRemove.splice(0)) f();
  document.body.replaceChildren();
});

describe("ui/index.ts exports", () => {
  it("exports exactly the §4.12 names (runtime values)", () => {
    expect(Object.keys(kit).sort()).toEqual([...EXPORTS].sort());
  });
});

const noop = (): void => undefined;

describe("components render, update and destroy without leaking listeners", () => {
  const cases: [string, () => kit.UiComponent<never>, Record<string, unknown>][] = [
    ["Button", () => kit.Button({ label: "Run", variant: "primary", onClick: noop }) as never, { label: "Go" }],
    ["TextInput text", () => kit.TextInput({ value: "a" }) as never, { value: "b" }],
    ["TextInput number", () => kit.TextInput({ value: "1", kind: "number", step: 1, dp: 0 }) as never, { value: "2" }],
    ["TextInput date", () => kit.TextInput({ value: "2026-12-07", kind: "date" }) as never, { invalid: true }],
    ["Chip", () => kit.Chip({ text: "EQ", kind: "code", onRemove: noop }) as never, { text: "FX" }],
    ["Tabs", () => kit.Tabs({ items: [{ id: "a", label: "A" }, { id: "b", label: "B" }], activeId: "a", size: "function", onSelect: noop }) as never, { activeId: "b" }],
    ["Segmented", () => kit.Segmented({ items: [{ id: "a", label: "A" }, { id: "b", label: "B" }], activeId: "a", onSelect: noop }) as never, { activeId: "b" }],
    ["Select", () => kit.Select({ options: [{ value: "a", label: "A" }, { value: "b", label: "B" }], value: "a", onChange: noop }) as never, { value: "b" }],
    ["Checkbox", () => kit.Checkbox({ checked: false, label: "x", onChange: noop }) as never, { checked: true }],
    ["Radio", () => kit.Radio({ items: [{ value: "a", label: "A" }, { value: "b", label: "B" }], value: "a", onChange: noop }) as never, { value: "b" }],
    ["Switch", () => kit.Switch({ on: false, label: "Snap", onChange: noop }) as never, { on: true }],
    ["Slider", () => kit.Slider({ value: 5, min: 0, max: 10, step: 1, onChange: noop }) as never, { value: 6 }],
    ["TreeNav", () => kit.TreeNav({ sections: [{ id: "s", label: "S", items: [{ id: "i", label: "I" }] }], onSelect: noop }) as never, { activeId: "i" }],
    ["KeyValue", () => kit.KeyValue({ groups: [{ rows: [{ key: "k", value: "v" }] }] }) as never, { dense: true }],
    ["StatFigure", () => kit.StatFigure({ label: "L", value: "1", size: "h2" }) as never, { value: "2" }],
    ["Statement", () => kit.Statement({ lead: "A.", rest: "b" }) as never, { lead: "C." }],
    ["EmptyState", () => kit.EmptyState({ lead: "None.", actions: [{ label: "Retry", onClick: noop }] }) as never, { lead: "Still none." }],
    ["InlineBar", () => kit.InlineBar({ value: 1, min: -2, max: 2 }) as never, { value: -1 }],
    ["Sparkline", () => kit.Sparkline({ values: [1, 2, 3], width: 40, height: 10 }) as never, { values: [3, 2, 1] }],
    ["HeatCell", () => kit.HeatCell({ value: 1, scale: 3, text: "+1%" }) as never, { value: -2 }],
    ["PanelToolbar", () => kit.PanelToolbar({ left: [document.createElement("span")] }) as never, {}],
    ["DemoBadge", () => kit.DemoBadge() as never, {}],
  ];

  it.each(cases)("%s", (_name, make, next) => {
    const t = trackListeners(() => {
      const c = make();
      document.body.append(c.el);
      return c;
    });
    const c = t.value;
    expect(c.el).toBeInstanceOf(HTMLElement);
    (c.update as (n: Record<string, unknown>) => void)(next);
    c.destroy();
    expect(t.live()).toBe(0);
  });
});

describe("keyboard operation", () => {
  it("Segmented, Radio and Tabs move with arrow keys; Switch and Checkbox toggle with Space", () => {
    const picked: string[] = [];
    const seg = kit.Segmented({ items: [{ id: "a", label: "A" }, { id: "b", label: "B" }], activeId: "a", onSelect: (id) => picked.push(`seg:${id}`) });
    const radio = kit.Radio({ items: [{ value: "a", label: "A" }, { value: "b", label: "B" }], value: "a", onChange: (v) => picked.push(`radio:${v}`) });
    const sw = kit.Switch({ on: false, onChange: (on) => picked.push(`switch:${on}`) });
    const cb = kit.Checkbox({ checked: false, onChange: (on) => picked.push(`check:${on}`) });
    document.body.append(seg.el, radio.el, sw.el, cb.el);
    const key = (el: Element | null, k: string): void => {
      el?.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
    };
    key(seg.el.querySelector(".is-on") ?? seg.el.firstElementChild, "ArrowRight");
    key(radio.el.querySelector("[aria-checked='true']") ?? radio.el.firstElementChild, "ArrowDown");
    // Switch is a native button: Space/Enter activate it through click.
    expect(sw.el.tagName).toBe("BUTTON");
    sw.el.click();
    key(cb.el.querySelector("[role='checkbox']") ?? cb.el, " ");
    expect(picked).toEqual(["seg:b", "radio:b", "switch:true", "check:true"]);
  });
});

describe("DataTable", () => {
  interface R {
    readonly id: string;
    readonly g: string;
    readonly v: number;
  }
  const rows = (n: number): R[] => Array.from({ length: n }, (_, i) => ({ id: `r${i}`, g: i % 2 === 0 ? "even" : "odd", v: n - i }));
  const columns = [
    { id: "id", header: "Id", value: (r: R) => r.id },
    { id: "v", header: "V", align: "right" as const, value: (r: R) => r.v },
  ];

  it("caps at 1,000 rows with a footer and a telemetry record; no table element", () => {
    clearLogs();
    const t = kit.DataTable<R>({ columns, rows: rows(1500), rowKey: (r) => r.id });
    document.body.append(t.el);
    expect(t.el.querySelector("table")).toBeNull();
    expect(t.el.getAttribute("role")).toBe("table");
    expect(t.el.textContent).toContain(TABLE_ROW_CAP.toLocaleString("en-US"));
    expect(recentLogs().some((r) => r.scope === "ui" || /cap|rows/i.test(r.message))).toBe(true);
    t.destroy();
  });

  it("windows above 100 rows, sorts and collapses groups", () => {
    const sorted: string[] = [];
    const t = kit.DataTable<R>({ columns, rows: rows(300), rowKey: (r) => r.id, onSort: (s) => sorted.push(`${s.columnId}:${s.dir}`) });
    document.body.append(t.el);
    expect(t.el.classList.contains("is-windowed") || t.el.querySelector(".is-windowed") !== null).toBe(true);
    expect(t.el.querySelectorAll("[role='row']").length).toBeLessThan(300);
    t.el.querySelector<HTMLElement>("[data-column='v'], [role='columnheader']:nth-child(2)")?.click();
    expect(sorted.length).toBe(1);
    t.destroy();
    const g = kit.DataTable<R>({ columns, rows: rows(6), rowKey: (r) => r.id, groupBy: (r) => r.g, collapsedGroups: ["odd"] });
    document.body.append(g.el);
    const visible = [...g.el.querySelectorAll("[role='row']")].map((r) => r.textContent ?? "");
    expect(visible.some((t2) => t2.startsWith("r1"))).toBe(false);
    expect(visible.some((t2) => t2.startsWith("r0"))).toBe(true);
    g.destroy();
  });

  it("size xs adds the compact class and windows on 18px rows", () => {
    const md = kit.DataTable<R>({ columns, rows: rows(3), rowKey: (r) => r.id });
    expect(md.el.classList.contains("ui-table--xs")).toBe(false);
    md.destroy();
    const t = kit.DataTable<R>({ columns, rows: rows(300), rowKey: (r) => r.id, size: "xs" });
    document.body.append(t.el);
    expect(t.el.classList.contains("ui-table--xs")).toBe(true);
    expect(TABLE_ROW_PX_XS).toBe(18);
    const spacer = t.el.querySelector<HTMLElement>(".ui-table__spacer")!;
    const rowsHost = t.el.querySelector<HTMLElement>(".ui-table__rows")!;
    const body = t.el.querySelector<HTMLElement>(".ui-table__body")!;
    expect(spacer.style.getPropertyValue("height")).toBe(`${300 * 18}px`);
    // Scroll to row 50: the window starts 10 rows of overscan earlier, at 40 * 18px.
    Object.defineProperty(body, "scrollTop", { configurable: true, get: () => 50 * 18 });
    body.dispatchEvent(new Event("scroll"));
    expect(rowsHost.style.getPropertyValue("transform")).toBe(`translateY(${40 * 18}px)`);
    expect(rowsHost.querySelector<HTMLElement>("[role='row']")?.dataset["key"]).toBe("r40");
    t.update({ size: "md" });
    expect(t.el.classList.contains("ui-table--xs")).toBe(false);
    expect(spacer.style.getPropertyValue("height")).toBe(`${300 * 20}px`);
    t.destroy();
  });
});

describe("paintSparkline is pure", () => {
  it("identical inputs give an identical canvas call log", () => {
    const log = (): string[] => {
      const calls: string[] = [];
      const recorder = (prefix: string): object =>
        new Proxy(
          {},
          {
            get: (_t, p) =>
              typeof p === "string"
                ? (...a: unknown[]) => {
                    calls.push(`${prefix}${p}(${a.join(",")})`);
                    return recorder(`${prefix}${p}.`);
                  }
                : undefined,
            set: (_t, p, v) => {
              calls.push(`${prefix}${String(p)}=${typeof v === "object" ? "[obj]" : String(v)}`);
              return true;
            },
          },
        );
      const ctx = recorder("") as unknown as CanvasRenderingContext2D;
      kit.paintSparkline(ctx, [1, 3, 2, 5, 4], { x: 0, y: 0, width: 50, height: 10, tone: "up", area: true });
      return calls;
    };
    const a = log();
    expect(a.length).toBeGreaterThan(0);
    expect(log()).toEqual(a);
  });
});

describe("format.ts (A1 P-27)", () => {
  const fc = kit.formatChange;
  it("formatChange vectors", () => {
    expect(fc(0.31, 0.82)).toMatchObject({ abs: "+0.31", pct: "+0.82%", dir: "up" });
    expect(fc(-1.2, -1.05)).toMatchObject({ abs: "−1.20", pct: "−1.05%", dir: "down" });
    for (const [a, b] of [
      [0, 0],
      [-0.001, -0.004],
    ] as const) {
      expect(fc(a, b)).toMatchObject({ abs: "0.00", pct: "0.00%", dir: "flat", tone: "neutral" });
    }
    expect(fc(0.00004, 0.5, { digits: 4 })).toMatchObject({ abs: "0.0000", pct: "+0.50%", dir: "up" });
    expect(fc(null, null)).toMatchObject({ abs: "—", pct: "—", dir: null });
    expect(fc(Number.NaN, Number.NaN)).toMatchObject({ abs: "—", pct: "—", dir: null });
    expect(fc(undefined, 1.5)).toMatchObject({ abs: "—", pct: "+1.50%", dir: "up" });
    expect(fc(2, null)).toMatchObject({ abs: "+2.00", pct: "—", dir: "up" });
    expect(fc(1234.5, 3.2).abs).toBe("+1,234.50");
    expect(fc(-0.00123, -1.2, { digits: 4 })).toMatchObject({ abs: "−0.0012", pct: "−1.20%", dir: "down" });
  });

  it("changeOf and priceDigits", () => {
    expect(kit.changeOf(110, 100)).toEqual({ chg: 10, pct: 10 });
    expect(kit.changeOf(90, 100)).toEqual({ chg: -10, pct: -10 });
    expect(kit.changeOf(5, 0)).toEqual({ chg: 5, pct: null });
    for (const [a, b] of [
      [5, null],
      [null, 5],
      [5, undefined],
    ] as const) {
      expect(kit.changeOf(a, b)).toEqual({ chg: null, pct: null });
    }
    expect([38.52, 0.1234, -0.5, 1, null].map((v) => kit.priceDigits(v))).toEqual([2, 4, 4, 2, 2]);
  });

  it("uses U+2212 and returns an em dash for NaN", () => {
    expect(kit.fmtSigned(-1.5)).toContain("−");
    expect(kit.fmtNumber(Number.NaN)).toBe("—");
  });

  it("format helpers clamp out-of-range digits instead of throwing", () => {
    expect(kit.fmtNumber(1.5, { dp: 101 })).toBe(kit.fmtNumber(1.5, { dp: 100 }));
    expect(kit.fmtNumber(1.5, { dp: -1 })).toBe("2");
    expect(kit.fmtNumber(1.25, { dp: 2.7 })).toBe("1.25");
    expect(kit.fmtSigned(1, Number.NaN)).toBe("+1.00");
    expect(kit.fmtSigned(-1, -3)).toBe("−1");
    expect(kit.fmtPct(1.5, 500)).toBe(`${kit.fmtNumber(1.5, { dp: 100 })}%`);
    expect(() => kit.formatChange(1, 1, { digits: 101, pctDigits: 500 })).not.toThrow();
    expect(kit.formatChange(1, 1, { digits: 101, pctDigits: 500 }).dir).toBe("up");
    expect(kit.formatChange(1, 1, { digits: Number.NaN, pctDigits: -4 })).toMatchObject({ abs: "+1.00", pct: "+1%", dir: "up" });
  });
});

describe("market phase (A1 P-27)", () => {
  const S = { symbol: "X", assetClass: "EQ", exchange: "US" };
  it("marketPhase", () => {
    expect(marketPhase(S, { open: true, basis: "schedule" })).toBe("open");
    expect(marketPhase(S, { open: true, reason: "before", basis: "schedule" })).toBe("open");
    expect(marketPhase(S, { open: false, reason: "before", basis: "schedule" })).toBe("pre");
    expect(marketPhase(S, { open: false, reason: "after", basis: "schedule" })).toBe("after");
    for (const reason of ["holiday", "weekend", "break", null, undefined] as const) {
      expect(marketPhase(S, { open: false, ...(reason !== undefined ? { reason } : {}) } as never)).toBe("closed");
    }
    expect(marketPhase(S, undefined)).toBe("unknown");
    expect(marketPhase(S, null)).toBe("unknown");
    expect(marketPhase({ assetClass: "EQ" }, { open: true, basis: "schedule" })).toBe("unknown");
    expect(marketPhase({ symbol: "BTC", assetClass: "CC" }, undefined)).toBe("live");
    expect(marketPhase({ symbol: "BTC", assetClass: "PERP" }, undefined)).toBe("live");
  });

  const at = (ex: string, iso: string) => sessionStateAt(ex, Date.parse(iso));
  it("sessionStateAt US", () => {
    expect(at("US", "2026-12-07T15:45:01Z")).toMatchObject({ open: true, msToChange: 18_899_000 });
    expect(at("US", "2026-12-07T08:59:59Z")).toMatchObject({ open: false, reason: null });
    expect(at("US", "2026-12-07T09:00:00Z")).toMatchObject({ open: false, reason: "before" });
    expect(at("US", "2026-12-07T14:29:59Z")).toMatchObject({ open: false, reason: "before" });
    expect(at("US", "2026-12-07T14:30:00Z")).toMatchObject({ open: true });
    expect(at("US", "2026-12-07T20:59:59Z")).toMatchObject({ open: true });
    expect(at("US", "2026-12-07T21:00:00Z")).toMatchObject({ open: false, reason: "after" });
    expect(at("US", "2026-12-08T00:59:59Z")).toMatchObject({ open: false, reason: "after" });
    expect(at("US", "2026-12-08T01:00:00Z")).toMatchObject({ open: false, reason: null });
    expect(at("US", "2026-12-12T15:45:00Z")).toMatchObject({ open: false, reason: "weekend" });
    expect(at("US", "2026-07-06T13:30:00Z")).toMatchObject({ open: true });
    expect(at("US", "2026-07-06T13:29:59Z")).toMatchObject({ open: false, reason: "before" });
  });

  it("sessionStateAt elsewhere", () => {
    expect(at("TY", "2026-12-07T15:45:01Z")).toMatchObject({ open: false });
    expect(at("TY", "2026-12-08T01:00:00Z")).toMatchObject({ open: true });
    expect(at("TY", "2026-12-08T02:45:00Z")).toMatchObject({ open: false, reason: "break" });
    expect(at("LN", "2026-12-07T15:45:01Z")).toMatchObject({ open: true });
    expect(at("LN", "2026-12-07T16:30:00Z")).toMatchObject({ open: false });
    expect(at("HK", "2026-12-07T15:45:01Z")).toMatchObject({ open: false });
    expect(at("B3", "2026-12-07T15:45:01Z")).toMatchObject({ open: true });
    expect(at("B3", "2026-12-12T15:45:00Z")).toMatchObject({ open: false, reason: "weekend" });
    expect(at("FX", "2026-12-07T15:45:01Z")).toBeUndefined();
  });

  it("sessionStateAt ignores prototype keys (constructor, __proto__, toString)", () => {
    for (const ex of ["constructor", "__proto__", "toString", "hasOwnProperty", "valueOf"]) {
      expect(() => at(ex, "2026-12-07T15:45:01Z")).not.toThrow();
      expect(at(ex, "2026-12-07T15:45:01Z")).toBeUndefined();
      expect(marketPhase({ symbol: "AAPL", exchange: ex }, at(ex, "2026-12-07T15:45:01Z"))).toBe("unknown");
    }
  });

  it("every session row cites a source without a URL; time-to-change text", () => {
    for (const s of Object.values(MARKET_SESSIONS)) {
      expect(s.source.trim()).not.toBe("");
      expect(s.source).not.toContain("://");
    }
    expect(formatMsToChange(18_899_000)).toBe("5h 15m");
  });
});
