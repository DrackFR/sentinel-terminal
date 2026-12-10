// @vitest-environment jsdom
// SPEC-0020 §4.6 / §4.7 panel chrome: header order, focus, security selector, link groups, Options,
// export, help, the Panel Host API, mount hardening and the A1 freshness popover.
// A1 source: PersonalBB P-27 (semantics)
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { COMMANDS } from "../command-bar/catalog";
import { buildRegistry } from "../registry/bootstrap";
import type { WidgetMountContext, WidgetRegistration } from "../registry/contracts";
import { FRESHNESS_COLOR_TOKEN } from "../shell/FreshnessBadge";
import { MOUNT_FAILED_LEAD, formatAge } from "../shell/PanelView";
import { clearLogs, recentLogs } from "../telemetry/logger";
import { type PanelHost, getPanelHost } from "../ui/panel-host";
import { type Harness, makeShell } from "./ui-helpers";

const DEMO_INSTANT = Date.parse("2026-12-07T15:45:01Z");

// Same pattern as static-invariants.test.ts: node:fs without Node typings (cwd = apps/desktop).
interface Fs {
  readFileSync(p: string, enc: string): string;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
  vi.restoreAllMocks();
  vi.useRealTimers();
  clearLogs();
});

interface Probe {
  hosts: (PanelHost | undefined)[];
  containers: HTMLElement[];
  ctx: WidgetMountContext[];
  unmounts: number;
}

function widget(codes: string[], probe: Probe, setup?: (host: PanelHost, c: HTMLElement) => void, opts: { throwOnUnmount?: boolean; throwOnMount?: boolean } = {}): WidgetRegistration {
  return {
    codes,
    title: "Probe",
    supportedAssetClasses: ["EQ", "CC"],
    mount(container, ctx) {
      if (opts.throwOnMount === true) throw new Error("mount boom AAPL");
      const host = getPanelHost(container);
      probe.hosts.push(host);
      probe.containers.push(container);
      probe.ctx.push(ctx);
      container.textContent = "probe body";
      if (host !== undefined) setup?.(host, container);
      return {
        unmount() {
          probe.unmounts += 1;
          if (opts.throwOnUnmount === true) throw new Error("unmount boom AAPL");
        },
        setVisible() {},
      };
    },
  };
}

function withWidgets(regs: WidgetRegistration[]): Harness {
  return makeShell("16:9", {
    registry: buildRegistry({}, { w: { WIDGET_REGISTRATIONS: regs } }),
    wallClock: () => DEMO_INSTANT,
    measureHost: () => ({ width: 1920, height: 1000 }),
  });
}

function retarget(x: Harness, symbol: string, i = 0): void {
  const sec = panelEl(x, i).querySelector<HTMLElement>(".panel__sec")!;
  sec.querySelector<HTMLButtonElement>(".panel__sec-btn")!.click();
  const input = sec.querySelector<HTMLInputElement>(".panel__sec-input")!;
  input.value = symbol;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
}

const newProbe = (): Probe => ({ hosts: [], containers: [], ctx: [], unmounts: 0 });
const panelEl = (x: Harness, i = 0): HTMLElement => x.shell.activeView.viewOf(x.shell.layout.panels[i]!.id)!.element;
const flush = async (): Promise<void> => {
  for (let i = 0; i < 4; i += 1) await Promise.resolve();
};

const EQ_CODE = COMMANDS.find((c) => c.scope === "security" && c.assetClasses.includes("EQ") && !["DES", "G"].includes(c.code))!.code;
const GLOBAL_CODE = COMMANDS.find((c) => c.scope === "global" && c.code !== "WS")!.code;

describe("header", () => {
  it("DOM order is exactly §4.6", () => {
    h = withWidgets([]);
    h.open("AAPL DES");
    const kids = [...panelEl(h).querySelector(".panel__header")!.children].map((c) => c.classList[0]);
    expect(kids).toEqual(["panel__drag", "panel__chip", "panel__title", "panel__sp", "panel__sec", "panel__tags", "panel__group", "panel__gap", "freshness-badge", "panel__opt", "panel__btn", "panel__btn"]);
    const tail = [...panelEl(h).querySelector(".panel__header")!.children].slice(-2).map((c) => c.classList[1]);
    expect(tail).toEqual(["panel__max", "panel__close"]);
  });

  it("only the focused panel carries the accent top rule class", () => {
    h = withWidgets([]);
    h.open("AAPL DES");
    h.open("MSFT DES");
    expect(panelEl(h, 1).classList.contains("panel--focused")).toBe(true);
    expect(panelEl(h, 0).classList.contains("panel--focused")).toBe(false);
    h.shell.layout.focus(h.shell.layout.panels[0]!.id);
    expect(panelEl(h, 0).classList.contains("panel--focused")).toBe(true);
    expect(panelEl(h, 1).classList.contains("panel--focused")).toBe(false);
  });

  it("has no security selector for a global-scope command", () => {
    h = withWidgets([]);
    h.open(GLOBAL_CODE);
    expect(panelEl(h).querySelector(".panel__sec")).toBeNull();
  });

  it("selector Enter with MSFT re-targets with one undo entry and propagates to the same link group only", () => {
    h = withWidgets([]);
    h.open("AAPL DES");
    h.open("AAPL G");
    h.open(`AAPL ${EQ_CODE}`);
    const layout = h.shell.layout;
    const [a, b, c] = layout.panels.map((p) => p.id);
    layout.setGroup(a!, "A");
    layout.setGroup(b!, "A");
    layout.setGroup(c!, "B");
    const depth = layout.undoDepth;
    retarget(h, "MSFT");
    expect(layout.undoDepth).toBe(depth + 1);
    expect([a, b, c].map((id) => layout.getPanel(id!)!.symbol)).toEqual(["MSFT", "MSFT", "AAPL"]);
  });

  it("the link menu offers None/A/B/C/D and the square uses --link-a..d", () => {
    h = withWidgets([]);
    h.open("AAPL DES");
    const link = panelEl(h).querySelector<HTMLButtonElement>(".panel__link")!;
    link.click();
    const ids = [...document.querySelectorAll<HTMLElement>(".ui-menu__item")].map((m) => m.dataset["id"]);
    expect(ids).toEqual(["group-None", "group-A", "group-B", "group-C", "group-D"]);
    document.querySelector<HTMLElement>('.ui-menu__item[data-id="group-C"]')!.click();
    expect(h.shell.layout.panels[0]!.group).toBe("C");
    expect(link.classList.contains("is-c")).toBe(true);
    const css = fs.readFileSync("src/styles/shell.css", "utf8");
    for (const g of ["a", "b", "c", "d"]) expect(css).toMatch(new RegExp(`\\.panel__link\\.is-${g} \\{\\s*background: var\\(--link-${g}\\)`));
  });
});

describe("Options, export and help", () => {
  it("Options shows the 6 items in prototype order; Detach disabled; Export/Settings disabled until registered", () => {
    h = withWidgets([]);
    h.open("AAPL DES");
    panelEl(h).querySelector<HTMLButtonElement>(".panel__opt")!.click();
    const menu = document.querySelector(".ui-menu")!;
    expect(menu.querySelector(".ui-menu__section, .ui-menu__label")?.textContent).toBe("Export");
    const items = [...menu.querySelectorAll<HTMLElement>(".ui-menu__item")];
    expect(items.map((m) => m.dataset["id"])).toEqual(["export-csv", "export-png", "settings", "link-group", "detach", "help"]);
    const disabled = items.filter((m) => m.getAttribute("aria-disabled") === "true").map((m) => m.dataset["id"]);
    expect(disabled).toEqual(["export-csv", "export-png", "settings", "detach"]);
  });

  it("Ctrl+E exports CSV for the focused panel as one Blob download", async () => {
    const probe = newProbe();
    const handler = vi.fn((format: string) => Promise.resolve({ filename: "probe.csv", mime: "text/csv", data: `a,b\n1,${format}` }));
    h = withWidgets([widget(["DES"], probe, (host) => host.setExportHandler(handler, ["csv"]))]);
    h.open("AAPL DES");
    const create = vi.fn((_b: Blob) => "blob:probe");
    const revoke = vi.fn();
    Object.assign(URL, { createObjectURL: create, revokeObjectURL: revoke });
    const clicks = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
    panelEl(h).querySelector<HTMLButtonElement>(".panel__opt")!.click();
    expect(document.querySelector('.ui-menu__item[data-id="export-csv"]')?.getAttribute("aria-disabled")).toBeNull();
    h.key({ key: "Escape" });
    h.key({ key: "e", ctrlKey: true });
    await flush();
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith("csv");
    expect(create).toHaveBeenCalledTimes(1);
    expect(create.mock.calls[0]![0]).toBeInstanceOf(Blob);
    expect(clicks).toHaveBeenCalledTimes(1);
  });

  it("a synchronously throwing export handler is logged, never thrown", async () => {
    const probe = newProbe();
    const handler = vi.fn((_format: string): Promise<{ filename: string; mime: string; data: string }> => {
      throw new Error("boom AAPL");
    });
    h = withWidgets([widget(["DES"], probe, (host) => host.setExportHandler(handler, ["csv"]))]);
    h.open("AAPL DES");
    const code = h.shell.layout.panels[0]!.invokedCode;
    clearLogs();
    // jsdom reports listener exceptions as window 'error' events rather than rethrowing them.
    const reported: unknown[] = [];
    const onError = (e: ErrorEvent): void => {
      reported.push(e.error);
      e.preventDefault();
    };
    window.addEventListener("error", onError);
    onTestFinished(() => window.removeEventListener("error", onError));
    expect(() => h!.key({ key: "e", ctrlKey: true })).not.toThrow();
    await flush();
    const failures = () => recentLogs().filter((r) => r.message === "panel export failed");
    expect(failures().map((r) => r.fields)).toEqual([{ code }]);
    // The same handler through the Options menu item.
    panelEl(h).querySelector<HTMLButtonElement>(".panel__opt")!.click();
    const item = document.querySelector<HTMLElement>('.ui-menu__item[data-id="export-csv"]')!;
    expect(() => item.click()).not.toThrow();
    await flush();
    expect(handler).toHaveBeenCalledTimes(2);
    expect(failures().map((r) => r.fields)).toEqual([{ code }, { code }]);
    expect(reported).toEqual([]);
  });

  it("F1 opens the help sheet with the PanelHelp text", () => {
    const probe = newProbe();
    h = withWidgets([widget(["DES"], probe, (host) => host.setHelp({ summary: "Synthetic probe summary", sections: [{ title: "Rows", body: "Synthetic rows body" }] }))]);
    h.open("AAPL DES");
    h.key({ key: "F1" });
    const help = document.querySelector(".help-modal")?.textContent ?? "";
    expect(help).toContain("Synthetic probe summary");
    expect(help).toContain("Synthetic rows body");
  });
});

describe("Panel Host", () => {
  it("is registered during mount, undefined after dispose, and a stale host changes nothing", () => {
    const probe = newProbe();
    h = withWidgets([widget(["DES"], probe, (host) => host.setTitleSuffix("First"))]);
    h.open("AAPL DES");
    const first = probe.hosts[0]!;
    expect(first).toBeDefined();
    expect(panelEl(h).querySelector(".panel__suffix")?.textContent).toContain("First");
    // Re-target remounts: the old host is now stale.
    retarget(h, "MSFT");
    expect(probe.hosts).toHaveLength(2);
    expect(probe.hosts[1]).not.toBe(first);
    const stale = probe.containers[0]!;
    first.setTitleSuffix("Stale write");
    first.setBusy(true);
    expect(document.body.textContent).not.toContain("Stale write");
    expect(panelEl(h).querySelector(".panel__body")?.hasAttribute("data-busy")).toBe(false);
    // The mount container now answers with the new generation's host only.
    expect(getPanelHost(probe.containers[1]!)).toBe(probe.hosts[1]);
    if (stale !== probe.containers[1]) expect(getPanelHost(stale)).toBeUndefined();
    h.shell.layout.closePanel(h.shell.layout.panels[0]!.id);
    expect(getPanelHost(stale)).toBeUndefined();
    expect(getPanelHost(probe.containers[probe.containers.length - 1]!)).toBeUndefined();
  });

  it("function tabs render a row, fire onSelect and persist the active tab", () => {
    const probe = newProbe();
    const selected: string[] = [];
    h = withWidgets([
      widget(["DES"], probe, (host) =>
        host.setFunctionTabs(
          [
            { id: "one", label: "One" },
            { id: "two", label: "Two" },
          ],
          host.initialFunctionTab ?? "one",
          (id) => {
            selected.push(id);
            host.setActiveFunctionTab(id);
          },
        ),
      ),
    ]);
    h.open("AAPL DES");
    const row = panelEl(h).querySelector<HTMLElement>(".panel__ftabs")!;
    expect(row.hidden).toBe(false);
    expect([...row.querySelectorAll(".panel__ftab")].map((b) => b.textContent)).toEqual(["One", "Two"]);
    row.querySelector<HTMLElement>('.panel__ftab[data-id="two"]')!.click();
    expect(selected).toEqual(["two"]);
    const saved = h.shell.tabs.toPersisted();
    expect(JSON.stringify(saved)).toContain('"functionTab":"two"');
    h.destroy();
    const probe2 = newProbe();
    h = makeShell("16:9", {
      registry: buildRegistry({}, { w: { WIDGET_REGISTRATIONS: [widget(["DES"], probe2)] } }),
      persistence: { load: () => JSON.parse(JSON.stringify(saved)), save: () => true },
    });
    expect(probe2.hosts[0]?.initialFunctionTab).toBe("two");
  });
});

describe("mount hardening", () => {
  it("an unmount that throws does not abort the remount and logs one error without user text", () => {
    const probe = newProbe();
    h = withWidgets([widget(["DES"], probe, undefined, { throwOnUnmount: true })]);
    h.open("AAPL DES");
    clearLogs();
    retarget(h, "MSFT");
    expect(probe.ctx.length).toBe(2);
    expect(probe.ctx[1]!.symbolDisplay).toBe("MSFT");
    const errs = recentLogs().filter((r) => r.level === "error");
    expect(errs.map((r) => [r.message, Object.keys(r.fields ?? {}).sort()])).toEqual([["widget unmount threw", ["code", "panel"]]]);
    expect(JSON.stringify(recentLogs())).not.toMatch(/AAPL|MSFT|boom/);
  });

  it("a mount that throws shows the failure EmptyState with Retry, keeps STALE and logs once", () => {
    const probe = newProbe();
    h = withWidgets([widget(["DES"], probe, undefined, { throwOnMount: true })]);
    clearLogs();
    h.open("AAPL DES");
    const el = panelEl(h);
    expect(el.querySelector(".panel__body")?.textContent).toContain(MOUNT_FAILED_LEAD);
    expect([...el.querySelectorAll(".panel__body button")].some((b) => b.textContent === "Retry")).toBe(true);
    expect(el.querySelector<HTMLElement>(".freshness-badge")?.dataset["code"]).toBe("STALE");
    expect(recentLogs().filter((r) => r.level === "error").map((r) => r.message)).toEqual(["widget mount threw"]);
  });
});

describe("freshness badge and popover (A1, P-27)", () => {
  it("a widget without a data feed shows no badge and never turns STALE; a feed widget keeps it", () => {
    vi.useFakeTimers();
    vi.setSystemTime(DEMO_INSTANT);
    const probe = newProbe();
    const feedless: WidgetRegistration = { ...widget([GLOBAL_CODE], probe), dataFeed: false };
    h = withWidgets([feedless, widget(["DES"], probe)]);
    h.open(GLOBAL_CODE);
    const badge = panelEl(h).querySelector<HTMLElement>(".freshness-badge")!;
    expect(badge.hidden).toBe(true);
    vi.advanceTimersByTime(10 * 60_000);
    expect(badge.hidden).toBe(true);
    h.open("AAPL DES");
    const desBadge = panelEl(h, 1).querySelector<HTMLElement>(".freshness-badge")!;
    expect(desBadge.hidden).toBe(false);
    expect(desBadge.dataset["code"]).toBeDefined();
  });

  it("FRESHNESS_COLOR_TOKEN equals §4.7", () => {
    expect(FRESHNESS_COLOR_TOKEN).toEqual({ A: "--accent", L: "--text-muted", S: "--warn", STALE: "--warn", "*": "--warn" });
  });

  it("formatAge vectors", () => {
    const now = DEMO_INSTANT;
    const ago = (ms: number): string => new Date(now - ms).toISOString();
    expect(formatAge(ago(45_000), now)).toBe("45 s");
    expect(formatAge(ago(4.5 * 60_000), now)).toBe("4 min");
    expect(formatAge(ago(3.2 * 3_600_000), now)).toBe("3 h");
    expect(formatAge(ago(50 * 3_600_000), now)).toBe("2 d");
    expect(formatAge("1970-01-01T00:00:00.000Z", now)).toBe("—");
  });

  const rows = (): Record<string, string> => {
    const out: Record<string, string> = {};
    const pop = document.querySelector(".fresh-pop")!;
    const dts = [...pop.querySelectorAll("dt")];
    const dds = [...pop.querySelectorAll("dd")];
    dts.forEach((dt, i) => {
      out[dt.textContent ?? ""] = dds[i]?.textContent ?? "";
    });
    return out;
  };

  it("is a dialog button; click opens, Esc closes and refocuses; pending rows; Market rows", () => {
    h = withWidgets([]);
    h.open("AAPL DES");
    const badge = panelEl(h).querySelector<HTMLButtonElement>(".freshness-badge")!;
    expect(badge.tagName).toBe("BUTTON");
    expect(badge.getAttribute("aria-haspopup")).toBe("dialog");
    h.shell.layout.setFreshness(h.shell.layout.panels[0]!.id, { code: "STALE", sourceProvider: "pending", updatedAtUtc: "1970-01-01T00:00:00.000Z" });
    badge.click();
    expect(badge.getAttribute("aria-expanded")).toBe("true");
    expect(document.querySelector(".fresh-pop__head")?.textContent).toBe("Waiting for data");
    const r = rows();
    expect(Object.keys(r)).toEqual(["Source", "Updated", "Age", "Market"]);
    expect([r["Source"], r["Updated"], r["Age"]]).toEqual(["—", "—", "—"]);
    expect(r["Market"]).toBe("Open · regular hours, holidays not checked");
    h.key({ key: "Escape" });
    expect(document.querySelector(".fresh-pop")).toBeNull();
    expect(document.activeElement).toBe(badge);
  });

  it("Market reads Trades 24/7 for BTC and is absent for a global panel", () => {
    const cc = COMMANDS.find((c) => c.scope === "security" && c.assetClasses.includes("CC"))!;
    h = withWidgets([]);
    h.open(`BTC ${cc.code}`);
    panelEl(h).querySelector<HTMLButtonElement>(".freshness-badge")!.click();
    expect(rows()["Market"]).toBe("Trades 24/7");
    h.key({ key: "Escape" });
    h.open(GLOBAL_CODE);
    panelEl(h, 1).querySelector<HTMLButtonElement>(".freshness-badge")!.click();
    expect(rows()["Market"]).toBeUndefined();
  });

  it("Refresh now: absent until registered; one call while busy; a rejection logs {code} only", async () => {
    let release: (() => void) | undefined;
    let mode: "pending" | "reject" = "pending";
    const refresh = vi.fn(() =>
      mode === "pending"
        ? new Promise<void>((res) => {
            release = res;
          })
        : Promise.reject(new Error("refresh boom AAPL")),
    );
    const probe = newProbe();
    let host: PanelHost | undefined;
    h = withWidgets([
      widget(["DES"], probe, (x) => {
        host = x;
      }),
    ]);
    h.open("AAPL DES");
    const badge = panelEl(h).querySelector<HTMLButtonElement>(".freshness-badge")!;
    badge.click();
    expect([...document.querySelectorAll(".fresh-pop button")].some((b) => b.textContent === "Refresh now")).toBe(false);
    h.key({ key: "Escape" });
    host!.setRefreshHandler(refresh);
    const press = (): void => {
      badge.click();
      const b = [...document.querySelectorAll<HTMLButtonElement>(".fresh-pop button")].find((x) => x.textContent === "Refresh now")!;
      b.click();
      if (document.querySelector(".fresh-pop") !== null) h!.key({ key: "Escape" });
    };
    press();
    press();
    expect(refresh).toHaveBeenCalledTimes(1);
    release!();
    await flush();
    mode = "reject";
    clearLogs();
    press();
    await flush();
    expect(refresh).toHaveBeenCalledTimes(2);
    const rec = recentLogs().filter((r) => r.message === "panel refresh failed");
    expect(rec.map((r) => r.fields)).toEqual([{ code: "DES" }]);
  });

  it("the selector aria-label is 'AAPL EQ · Open' and its visible text is unchanged", () => {
    h = withWidgets([]);
    h.open("AAPL DES");
    const btn = panelEl(h).querySelector<HTMLElement>(".panel__sec-btn")!;
    expect(btn.getAttribute("aria-label")).toBe("AAPL EQ · Open");
    expect(btn.textContent).toBe("AAPLEQ");
  });

  it("a panel with a visible selector shows the function title, not '<SYMBOL> <CODE>'", () => {
    const titleOf = (i = 0): string => panelEl(h!, i).querySelector(".panel__title-text")?.textContent ?? "";
    // Catalog title when no widget is registered.
    h = withWidgets([]);
    h.open("AAPL DES");
    const des = COMMANDS.find((c) => c.code === "DES")!;
    expect(titleOf()).toBe(des.title);
    expect(titleOf()).not.toContain("AAPL");
    expect(panelEl(h).querySelector(".panel__sec-btn")?.textContent).toContain("AAPL");
    // The accessible name keeps the symbol, so same-function panels stay distinguishable.
    expect(panelEl(h).getAttribute("aria-label")).toBe(`DES AAPL ${des.title}`);
    h.open("MSFT DES");
    expect(panelEl(h, 1).getAttribute("aria-label")).toBe(`DES MSFT ${des.title}`);
    h.shell.layout.closePanel(h.shell.layout.panels[1]!.id);
    // The persisted / tab-facing PanelSpec title is unchanged.
    expect(h.shell.layout.panels[0]!.title).toBe("AAPL DES");
    // displayOverride.title still wins.
    h.shell.layout.setDisplayOverride(h.shell.layout.panels[0]!.id, { title: "Override title" });
    expect(titleOf()).toBe("Override title");
    // A global panel keeps its own title.
    h.open("WEI");
    const wei = h.shell.layout.panels[1]!;
    expect(titleOf(1)).toBe(wei.title);
    h.destroy();
    // The widget registration title wins over the catalog title.
    h = withWidgets([widget(["DES"], newProbe())]);
    h.open("AAPL DES");
    expect(titleOf()).toBe("Probe");
  });

  it("the WS system panel has no badge and no popover", () => {
    h = withWidgets([]);
    h.open("WS");
    const el = panelEl(h);
    expect(el.classList.contains("panel--system")).toBe(true);
    expect(el.querySelector(".freshness-badge")).toBeNull();
    expect(document.querySelector(".fresh-pop")).toBeNull();
  });
});
