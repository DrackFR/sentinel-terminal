// @vitest-environment jsdom
// Regression tests for the round-2 reviewer probes (autocomplete precedence, alias-preserving
// accept, scoped freshness callbacks, age thresholds, canonical subscription routing).
import { afterEach, describe, expect, it, vi } from "vitest";
import { suggest } from "../command-bar/search";
import { mockFigi } from "../command-bar/symbols";
import { buildRegistry } from "../registry/bootstrap";
import type { DataHubClient, WidgetMountContext, WidgetRegistration } from "../registry/contracts";
import type { FreshnessMeta } from "../shell/FreshnessBadge";
import { type Harness, makeShell } from "./ui-helpers";

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
  vi.useRealTimers();
});

const badge = (root: HTMLElement): HTMLElement | null => root.querySelector<HTMLElement>(".panel__header .freshness-badge");
const fresh = (code: FreshnessMeta["code"], ageMs = 1_000): FreshnessMeta => ({
  code,
  sourceProvider: "t",
  updatedAtUtc: new Date(Date.now() - ageMs).toISOString(),
});

interface Sub {
  topic: string;
  cb: (b: ArrayBuffer, m: FreshnessMeta) => void;
  unsubscribed: boolean;
}
function stubClient(): { client: DataHubClient; subs: Sub[] } {
  const subs: Sub[] = [];
  const client: DataHubClient = {
    subscribeTopic(topic, cb) {
      const sub: Sub = { topic, cb, unsubscribed: false };
      subs.push(sub);
      return Promise.resolve(() => {
        sub.unsubscribed = true;
        return Promise.resolve();
      });
    },
    queryArrowBatch: () => Promise.resolve(new ArrayBuffer(0)),
    executeControlCommand: <T>() => Promise.resolve(undefined as T),
  };
  return { client, subs };
}
const realRegistry = (client: DataHubClient, widgets: WidgetRegistration[] = []) =>
  buildRegistry({ "../ipc/index.ts": { createDataHubClient: () => client } }, { "../widgets/index.ts": { WIDGET_REGISTRATIONS: widgets } });

const tick = async (): Promise<void> => {
  await Promise.resolve();
  await Promise.resolve();
};

describe("item 1: Tab uses parser precedence for class/alias tokens", () => {
  it("`BTC PERP ` + Tab leaves the input unchanged (PERP is the HYPE alias)", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("BTC PERP ");
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value).toBe("BTC PERP ");
    h.key({ key: "Enter" });
    expect(h.shell.layout.panels[0]).toMatchObject({ commandCode: "HYPE", invokedCode: "PERP" });
  });

  it("committed-command and free-text cases stay unchanged; class context still completes", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    for (const text of ["AAPL EQ G ", "BTC PERP HYPE ", "?x ", ".VOL ", "MOST "]) {
      h.shell.commandBar.setValue(text);
      h.key({ key: "Tab" });
      expect(h.shell.commandBar.value, text).toBe(text);
    }
    h.shell.commandBar.setValue("AAPL EQ ");
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value).toMatch(/^AAPL EQ \S+$/);
    expect(suggest("AAPL EQ G ")).toEqual([]);
  });
});

describe("item 2: Tab keeps a typed alias so invokedCode survives", () => {
  function finish(text: string): void {
    h!.key({ key: "k", ctrlKey: true });
    h!.shell.commandBar.setValue(text);
    h!.key({ key: "Tab" });
    h!.key({ key: "Enter" });
  }

  it("symbol-qualified: `AAPL GIP5` Tab Enter -> invokedCode GIP5, commandCode GIP", () => {
    h = makeShell();
    finish("AAPL GIP5");
    expect(h.shell.layout.panels[0]).toMatchObject({ commandCode: "GIP", invokedCode: "GIP5", symbol: "AAPL" });
  });

  it("first-token: global alias `ECO` Tab Enter -> invokedCode ECO, commandCode MECO", () => {
    h = makeShell();
    finish("eco");
    expect(h.shell.layout.panels[0]).toMatchObject({ commandCode: "MECO", invokedCode: "ECO" });
  });

  it("first-token `GIP5` Tab keeps the alias text; Enter does not open (symbol required)", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("gip5");
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value).toBe("GIP5 ");
    h.key({ key: "Enter" });
    expect(h.shell.layout.panels).toHaveLength(0);
  });

  it("canonical and other aliases: `AAPL DIV` stays DIV; a partial prefix still completes to the canonical code", () => {
    h = makeShell();
    finish("AAPL DIV");
    expect(h.shell.layout.panels[0]).toMatchObject({ commandCode: "DVD", invokedCode: "DIV" });
    h.shell.commandBar.close();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("AAPL dv");
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value).toMatch(/^AAPL (DVD|DIV)$/);
  });
});

describe("item 3: freshness is scoped to the data identity and mount", () => {
  it("identity change resets the badge to pending; a late callback from the old identity is ignored", async () => {
    const { client, subs } = stubClient();
    h = makeShell("32:9", { registry: realRegistry(client) });
    h.open("AAPL DES");
    h.shell.layout.setSymbol(h.shell.layout.panels[0]!.id, mockFigi("AAPL"), "AAPL"); // round 3 (S4/D2): live FIGIs only from a supplied canonical identity
    await tick();
    const first = subs[0]!;
    expect(first.topic).toBe(`market:quote:${mockFigi("AAPL")}`);
    first.cb(new ArrayBuffer(0), fresh("A"));
    expect(badge(h.root)?.dataset["code"]).toBe("A");

    const id = h.shell.layout.panels[0]!.id;
    h.shell.layout.setSymbol(id, mockFigi("MSFT"), "MSFT");
    await tick();
    expect(badge(h.root)?.dataset["code"]).toBe("STALE"); // AAPL's A must not linger on MSFT
    expect(first.unsubscribed).toBe(true);
    first.cb(new ArrayBuffer(0), fresh("A")); // late AAPL batch
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
    const second = subs[1]!;
    expect(second.topic).toBe(`market:quote:${mockFigi("MSFT")}`);
    second.cb(new ArrayBuffer(0), fresh("A"));
    expect(badge(h.root)?.dataset["code"]).toBe("A");
  });

  it("group propagation (identity change on another panel) also resets the badge", async () => {
    h = makeShell();
    h.open("AAPL G");
    h.open("AAPL DES");
    await tick();
    const [a, b] = h.shell.layout.panels;
    h.shell.layout.setGroup(a!.id, "A");
    h.shell.layout.setGroup(b!.id, "A");
    h.shell.layout.setFreshness(b!.id, fresh("A"));
    h.shell.layout.setSymbol(a!.id, mockFigi("MSFT"), "MSFT");
    expect(h.shell.layout.getPanel(b!.id)?.freshness.code).toBe("STALE");
  });

  it("widget callbacks from a previous mount or after dispose do nothing", () => {
    const ctxs: WidgetMountContext[] = [];
    const widget: WidgetRegistration = {
      codes: ["DES"],
      title: "d",
      supportedAssetClasses: [],
      mount(_c, ctx) {
        ctxs.push(ctx);
        return { unmount() {}, setVisible() {} };
      },
    };
    h = makeShell("32:9", { registry: realRegistry(stubClient().client, [widget]) });
    h.open("AAPL DES");
    const spy = vi.spyOn(h.shell.layout, "setFreshness");
    const id = h.shell.layout.panels[0]!.id;
    h.shell.layout.setSymbol(id, mockFigi("MSFT"), "MSFT"); // remount
    expect(ctxs).toHaveLength(2);
    ctxs[0]!.onFreshnessChange(fresh("A"));
    ctxs[0]!.onNavigateSymbol(mockFigi("AAPL"), "AAPL");
    expect(spy).not.toHaveBeenCalled();
    expect(h.shell.layout.panels[0]?.symbol).toBe("MSFT");
    ctxs[1]!.onFreshnessChange(fresh("A"));
    expect(spy).toHaveBeenCalledTimes(1);
    h.shell.layout.closePanel(id); // dispose
    spy.mockClear();
    ctxs[1]!.onFreshnessChange(fresh("A"));
    ctxs[1]!.onNavigateSymbol(mockFigi("AAPL"), "AAPL");
    expect(spy).not.toHaveBeenCalled();
  });

  it("a placeholder subscription callback after dispose does nothing", async () => {
    const { client, subs } = stubClient();
    h = makeShell("32:9", { registry: realRegistry(client) });
    h.open("AAPL DES");
    h.shell.layout.setSymbol(h.shell.layout.panels[0]!.id, mockFigi("AAPL"), "AAPL"); // round 3 (S4/D2): live FIGIs only from a supplied canonical identity
    await tick();
    const spy = vi.spyOn(h.shell.layout, "setFreshness");
    h.shell.layout.closeFocused();
    subs[0]!.cb(new ArrayBuffer(0), fresh("A"));
    expect(spy).not.toHaveBeenCalled();
    expect(subs[0]!.unsubscribed).toBe(true);
  });
});

describe("item 4: future timestamps and age-threshold downgrades", () => {
  it("a timestamp one minute in the future is never A", () => {
    h = makeShell();
    h.open("AAPL DES");
    const id = h.shell.layout.panels[0]!.id;
    h.shell.layout.setFreshness(id, fresh("A", -60_000));
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
    h.shell.layout.setFreshness(id, fresh("L", -60_000));
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
    h.shell.layout.setFreshness(id, fresh("A", -1_000)); // within clock-skew tolerance
    expect(badge(h.root)?.dataset["code"]).toBe("A");
  });

  it("a mounted A badge downgrades A -> L at 1 min and L -> S after 20 min without new batches", () => {
    vi.useFakeTimers({ now: new Date("2026-06-01T12:00:00Z") });
    h = makeShell();
    h.open("AAPL DES");
    const id = h.shell.layout.panels[0]!.id;
    h.shell.layout.setFreshness(id, fresh("A", 0));
    expect(badge(h.root)?.dataset["code"]).toBe("A");
    expect(vi.getTimerCount()).toBe(1); // a single timer for the next threshold
    vi.advanceTimersByTime(59_000);
    expect(badge(h.root)?.dataset["code"]).toBe("A");
    vi.advanceTimersByTime(2_000);
    expect(badge(h.root)?.dataset["code"]).toBe("L");
    expect(vi.getTimerCount()).toBe(1); // re-armed after the transition
    vi.advanceTimersByTime(18 * 60_000); // 19 min 1 s since the batch
    expect(badge(h.root)?.dataset["code"]).toBe("L");
    vi.advanceTimersByTime(2 * 60_000); // 21 min 1 s after the last batch
    expect(badge(h.root)?.dataset["code"]).toBe("S");
    expect(vi.getTimerCount()).toBe(0);
  });

  it("timers are cleared on identity change and on dispose", () => {
    vi.useFakeTimers({ now: new Date("2026-06-01T12:00:00Z") });
    h = makeShell();
    h.open("AAPL DES");
    const id = h.shell.layout.panels[0]!.id;
    h.shell.layout.setFreshness(id, fresh("A", 0));
    expect(vi.getTimerCount()).toBe(1);
    h.shell.layout.setSymbol(id, mockFigi("MSFT"), "MSFT"); // pending: no time-based transition
    expect(vi.getTimerCount()).toBe(0);
    h.shell.layout.setFreshness(id, fresh("A", 0));
    expect(vi.getTimerCount()).toBe(1);
    h.shell.layout.closePanel(id);
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("item 5: only canonical identities subscribe through a live DataHub", () => {
  it("MOST and `?what is this` produce zero subscriptions; badges stay STALE", async () => {
    const { client, subs } = stubClient();
    h = makeShell("32:9", { registry: realRegistry(client) });
    h.open("MOST");
    h.open("?what is this");
    h.open(".VOLARB");
    await tick();
    expect(subs).toHaveLength(0);
    for (const p of h.shell.layout.panels) expect(p.freshness.code, p.commandCode).toBe("STALE");
  });

  it("`AAPL DES` with a resolved FIGI still subscribes to its canonical topic", async () => {
    const { client, subs } = stubClient();
    h = makeShell("32:9", { registry: realRegistry(client) });
    h.open("AAPL DES");
    h.shell.layout.setSymbol(h.shell.layout.panels[0]!.id, mockFigi("AAPL"), "AAPL"); // round 3 (S4/D2): live FIGIs only from a supplied canonical identity
    await tick();
    expect(subs.map((s) => s.topic)).toEqual([`market:quote:${mockFigi("AAPL")}`]);
    expect(subs[0]!.topic).not.toMatch(/^macro:pit:/);
  });

  it("the mock path keeps simulated freshness for identity-less panels", async () => {
    h = makeShell();
    h.open("MOST");
    await tick();
    expect(h.shell.layout.panels[0]?.freshness.code).toBe("A");
  });
});
