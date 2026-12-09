// @vitest-environment jsdom
// SPEC-0020 A8: detached Launchpad windows — drag-out detach, Options detach/re-dock/show-main, DetachedShell peer keyboard & link-group sync,
// and static S4 guard (zero BroadcastChannel).
// PersonalBB P-55 (semantics)
import { afterEach, describe, expect, it, vi } from "vitest";
import { buildRegistry } from "../registry/bootstrap";
import type { WidgetRegistration } from "../registry/contracts";
import { DetachedShell } from "../shell/DetachedShell";
import {
  type DetachedPanelData,
  type DetachedWindowRecord,
  type DetachedWindowsClient,
  type LinkGroupBroadcast,
  detachedDataToPanelSpec,
} from "../shell/detached-client";
import { DETACHED_MIN_H, DETACHED_MIN_W, dragOutRect, isDetachedId, shouldDetachOnDragOut } from "../shell/detached-geometry";
import { type Harness, makeShell } from "./ui-helpers";

interface Fs {
  readFileSync(p: string, enc: string): string;
  readdirSync(p: string, opts: { recursive: boolean }): string[];
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;

interface MockBridge {
  client: DetachedWindowsClient;
  detached: DetachedWindowRecord[];
  updated: { id: string; panel: DetachedPanelData }[];
  redocked: string[];
  showMainCalls: number;
  quitCalls: number;
  broadcasts: LinkGroupBroadcast[];
  pendingRedocks: DetachedPanelData[];
  emitRedock(panel: DetachedPanelData): void;
  emitLinkGroup(ev: LinkGroupBroadcast): void;
}

function makeMockBridge(initial: DetachedWindowRecord[] = []): MockBridge {
  let seq = initial.length;
  const redockListeners = new Set<(panel: DetachedPanelData) => void>();
  const linkListeners = new Set<(ev: LinkGroupBroadcast) => void>();
  const bridge: MockBridge = {
    detached: [...initial],
    updated: [],
    redocked: [],
    showMainCalls: 0,
    quitCalls: 0,
    broadcasts: [],
    pendingRedocks: [],
    emitRedock(panel) {
      for (const fn of redockListeners) fn(panel);
    },
    emitLinkGroup(ev) {
      for (const fn of linkListeners) fn(ev);
    },
    client: {
      supported: true,
      async detachPanel(panel, rect) {
        seq += 1;
        const rec: DetachedWindowRecord = {
          id: `lp-${seq}`,
          panel,
          rect: rect ?? { x: 48, y: 48, w: 820, h: 560 },
        };
        bridge.detached.push(rec);
        return rec;
      },
      async getDetachedWindow(id) {
        return bridge.detached.find((w) => w.id === id) ?? null;
      },
      async listDetachedWindows() {
        return [...bridge.detached];
      },
      async updateDetachedPanel(id, panel) {
        bridge.updated.push({ id, panel });
        const hit = bridge.detached.find((w) => w.id === id);
        if (hit !== undefined) hit.panel = panel;
      },
      async redockPanel(id) {
        bridge.redocked.push(id);
        const idx = bridge.detached.findIndex((w) => w.id === id);
        if (idx < 0) throw new Error("unknown");
        const [removed] = bridge.detached.splice(idx, 1);
        return removed!.panel;
      },
      async takePendingRedocks() {
        const out = [...bridge.pendingRedocks];
        bridge.pendingRedocks = [];
        return out;
      },
      async showMainWindow() {
        bridge.showMainCalls += 1;
      },
      async broadcastLinkGroup(ev) {
        bridge.broadcasts.push(ev);
      },
      async snapDetachedWindow() {
        return null;
      },
      async quitApp() {
        bridge.quitCalls += 1;
      },
      onRedock(fn) {
        redockListeners.add(fn);
        return () => redockListeners.delete(fn);
      },
      onLinkGroup(fn) {
        linkListeners.add(fn);
        return () => linkListeners.delete(fn);
      },
    },
  };
  return bridge;
}

const flush = async (): Promise<void> => {
  for (let i = 0; i < 6; i += 1) await Promise.resolve();
};

let h: Harness | undefined;
let ds: DetachedShell | undefined;

afterEach(() => {
  h?.destroy();
  h = undefined;
  ds?.destroy();
  ds = undefined;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe("detached-geometry drag-out rules", () => {
  it("validates detached window labels", () => {
    expect(isDetachedId("lp-1")).toBe(true);
    expect(isDetachedId("lp-abc-123")).toBe(true);
    for (const bad of ["main", "panel-1", "lp-", "lp-UPPER", "", null, undefined]) {
      expect(isDetachedId(bad)).toBe(false);
    }
  });

  it("shouldDetachOnDragOut requires crossing past the margin so top-edge dock fill still works", () => {
    const vp = { width: 1920, height: 1000 };
    expect(shouldDetachOnDragOut(960, -5, vp)).toBe(false);
    expect(shouldDetachOnDragOut(960, -24, vp)).toBe(false);
    expect(shouldDetachOnDragOut(960, -25, vp)).toBe(true);
    expect(shouldDetachOnDragOut(-30, 400, vp)).toBe(true);
    expect(shouldDetachOnDragOut(1950, 400, vp)).toBe(true);
    expect(shouldDetachOnDragOut(500, 1030, vp)).toBe(true);
    expect(dragOutRect({ w: 200, h: 120 }, 1000, 500)).toEqual({
      x: 1000 - DETACHED_MIN_W / 2,
      y: 484,
      w: DETACHED_MIN_W,
      h: DETACHED_MIN_H,
    });
  });

  it("detachedDataToPanelSpec enforces D5 pending freshness and S4/D2 mock FIGI stripping on live hub", () => {
    const raw: DetachedPanelData = {
      commandCode: "G",
      invokedCode: "G",
      title: "AAPL G",
      symbol: "AAPL",
      figi: "BBG000B9XRY4",
      figiOrigin: "mock",
      exchange: "US",
      assetClass: "EQ",
      group: "A",
    };
    const liveSpec = detachedDataToPanelSpec(raw, { live: true });
    expect(liveSpec.figi).toBeUndefined();
    expect(liveSpec.freshness.code).toBe("STALE");
    expect(liveSpec.freshness.sourceProvider).toBe("pending");
    const mockSpec = detachedDataToPanelSpec(raw, { live: false });
    expect(mockSpec.figi).toBe("BBG000B9XRY4");
  });
});

describe("main Shell detach, drag-out, redock and Ctrl+Q", () => {
  it("Options → Detach to new window is enabled when supported, detaches and closes panel from main", async () => {
    const bridge = makeMockBridge();
    h = makeShell("16:9", {
      detachedClient: bridge.client,
      measureHost: () => ({ width: 1920, height: 1000 }),
    });
    h.open("AAPL DES");
    expect(h.shell.layout.panels).toHaveLength(1);

    const optBtn = h.root.querySelector<HTMLButtonElement>(".panel__opt")!;
    optBtn.click();
    const detachItem = document.querySelector<HTMLElement>('.ui-menu__item[data-id="detach"]')!;
    expect(detachItem.getAttribute("aria-disabled")).toBeNull();
    detachItem.click();
    await flush();

    expect(bridge.detached).toHaveLength(1);
    expect(bridge.detached[0]!.panel.commandCode).toBe("DES");
    expect(bridge.detached[0]!.panel.symbol).toBe("AAPL");
    expect(h.shell.layout.panels).toHaveLength(0);
  });

  it("dragging a panel header outside the main window detaches it at the drop position", async () => {
    const bridge = makeMockBridge();
    const prevW = window.innerWidth;
    const prevH = window.innerHeight;
    Object.defineProperty(window, "innerWidth", { value: 1920, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 1000, configurable: true });
    try {
      h = makeShell("16:9", {
        detachedClient: bridge.client,
        measureHost: () => ({ width: 1920, height: 1000 }),
        raf: (cb) => {
          cb(0);
          return 0;
        },
      });
      h.open("AAPL G");
      const header = h.root.querySelector<HTMLElement>(".panel__header")!;
      header.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, clientX: 500, clientY: 200 }));
      document.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, cancelable: true, button: 0, clientX: -60, clientY: 200, screenX: -200, screenY: 300 }));
      expect(h.root.querySelector(".panel")?.classList.contains("panel--detaching")).toBe(true);
      document.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, cancelable: true, button: 0, clientX: -60, clientY: 200, screenX: -200, screenY: 300 }));
      await flush();

      expect(bridge.detached).toHaveLength(1);
      expect(bridge.detached[0]!.panel.commandCode).toBe("G");
      expect(h.shell.layout.panels).toHaveLength(0);
    } finally {
      Object.defineProperty(window, "innerWidth", { value: prevW, configurable: true });
      Object.defineProperty(window, "innerHeight", { value: prevH, configurable: true });
    }
  });

  it("accepts re-docked panels from live events and startup pending queue, and handles Ctrl+Q", async () => {
    const bridge = makeMockBridge();
    bridge.pendingRedocks.push({
      commandCode: "QM",
      invokedCode: "QM",
      title: "Quote Monitor",
      group: "None",
      functionTab: "watch",
    });
    h = makeShell("16:9", {
      detachedClient: bridge.client,
      measureHost: () => ({ width: 1920, height: 1000 }),
    });
    await flush();
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual(["QM"]);
    expect(h.shell.layout.panels[0]!.functionTab).toBe("watch");

    bridge.emitRedock({
      commandCode: "DES",
      invokedCode: "DES",
      title: "AAPL DES",
      symbol: "AAPL",
      exchange: "US",
      assetClass: "EQ",
      group: "A",
    });
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual(["QM", "DES"]);

    h.key({ key: "q", ctrlKey: true });
    await flush();
    expect(bridge.quitCalls).toBe(1);
  });
});

describe("DetachedShell peer window", () => {
  it("loads panel state from Rust, supports command palette, F1, Ctrl+E, Re-dock, Show Main, Ctrl+Q and link groups", async () => {
    const exportSpy = vi.fn(() => Promise.resolve({ filename: "x.csv", mime: "text/csv", data: "a\n1" }));
    const reg: WidgetRegistration = {
      codes: ["DES", "G", "QM"],
      title: "Probe",
      supportedAssetClasses: ["EQ"],
      mount(container) {
        container.textContent = "detached-widget";
        return { unmount() {}, setVisible() {} };
      },
    };
    const bridge = makeMockBridge([
      {
        id: "lp-1",
        rect: { x: 100, y: 100, w: 820, h: 560 },
        panel: {
          commandCode: "DES",
          invokedCode: "DES",
          title: "AAPL DES",
          symbol: "AAPL",
          exchange: "US",
          assetClass: "EQ",
          group: "A",
        },
      },
    ]);
    const root = document.createElement("div");
    document.body.append(root);
    ds = new DetachedShell(root, {
      windowId: "lp-1",
      registry: buildRegistry({}, { w: { WIDGET_REGISTRATIONS: [reg] } }),
      detachedClient: bridge.client,
      clock: false,
    });
    await flush();

    expect(ds.panelElement?.classList.contains("panel--detached")).toBe(true);
    expect(ds.panelElement?.querySelectorAll(".panel__rz")).toHaveLength(0);
    expect(ds.panelElement?.querySelector(".panel__body")?.textContent).toContain("detached-widget");

    // Keyboard: Ctrl+K opens palette, Enter navigates this detached window in place and updates Rust.
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true, cancelable: true }));
    expect(ds.commandBar.isOpen).toBe(true);
    expect(ds.executeInput("MSFT G")).toBeUndefined();
    await flush();
    expect(ds.layout.panels[0]!.commandCode).toBe("G");
    expect(ds.layout.panels[0]!.symbol).toBe("MSFT");
    expect(bridge.updated.some((u) => u.id === "lp-1" && u.panel.commandCode === "G" && u.panel.symbol === "MSFT")).toBe(true);

    // Shift+Enter opens a new peer detached window.
    expect(ds.executeInput("QM", { target: "new-tab" })).toBeUndefined();
    await flush();
    expect(bridge.detached.some((w) => w.panel.commandCode === "QM")).toBe(true);

    // F1 toggles Help sheet.
    ds.commandBar.close();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "F1", bubbles: true, cancelable: true }));
    expect(ds.isHelpOpen).toBe(true);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect(ds.isHelpOpen).toBe(false);

    // Remote link-group event updates this detached panel without rebroadcasting.
    const beforeBroadcasts = bridge.broadcasts.length;
    bridge.emitLinkGroup({ sourceWindow: "main", group: "A", symbol: "NVDA", exchange: "US", assetClass: "EQ" });
    await flush();
    expect(ds.layout.panels[0]!.symbol).toBe("NVDA");
    expect(bridge.broadcasts.length).toBe(beforeBroadcasts);

    // Titlebar Main and Re-dock buttons call Rust commands.
    root.querySelector<HTMLButtonElement>('[data-action="show-main"]')!.click();
    root.querySelector<HTMLButtonElement>('[data-action="redock"]')!.click();
    await flush();
    expect(bridge.showMainCalls).toBe(1);
    expect(bridge.redocked).toEqual(["lp-1"]);

    // Options menu lists Re-dock, Show main window, Quit Sentinel.
    ds.panelElement!.querySelector<HTMLButtonElement>(".panel__opt")!.click();
    const ids = [...document.querySelectorAll<HTMLElement>(".ui-menu__item")].map((m) => m.dataset["id"]);
    expect(ids).toContain("redock");
    expect(ids).toContain("show-main");
    expect(ids).toContain("quit");
    expect(exportSpy).not.toHaveBeenCalled();

    // Ctrl+Q calls quitApp.
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "q", ctrlKey: true, bubbles: true, cancelable: true }));
    await flush();
    expect(bridge.quitCalls).toBe(1);
  });
});

describe("Rule S4 multi-window static guard", () => {
  it("never uses BroadcastChannel anywhere in production desktop sources", () => {
    const files = fs
      .readdirSync("src", { recursive: true })
      .map((rel) => rel.split("\\").join("/"))
      .filter((rel) => !rel.startsWith("__tests__/") && !rel.endsWith(".test.ts") && /\.(ts|tsx)$/.test(rel));
    const offenders = files.filter((rel) => /\bBroadcastChannel\b/.test(fs.readFileSync(`src/${rel}`, "utf-8")));
    expect(offenders).toEqual([]);
  });
});
