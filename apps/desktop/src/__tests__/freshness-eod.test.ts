// @vitest-environment jsdom
// Owner polish (vertical slice 3): a panel fed by end-of-day bars or filings (DES, FA, MECO, ECAL;
// `freshnessMode: "eod"`) never shows the amber pending STALE badge. The badge stays hidden until
// the widget reports, then shows `*`. Live-quote panels keep the pending STALE placeholder.
import { afterEach, describe, expect, it } from "vitest";
import { buildRegistry } from "../registry/bootstrap";
import type { DataHubClient, WidgetMountContext, WidgetRegistration } from "../registry/contracts";
import { WIDGET_REGISTRATIONS as CORE } from "../widgets/core/index";
import { WIDGET_REGISTRATIONS as MACRO } from "../widgets/macro/index";
import { type Harness, makeShell } from "./ui-helpers";

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
});

const badge = (root: HTMLElement): HTMLElement | null => root.querySelector<HTMLElement>(".panel__header .freshness-badge");

const client: DataHubClient = {
  subscribeTopic: () => Promise.resolve(() => Promise.resolve()),
  queryArrowBatch: () => Promise.resolve(new ArrayBuffer(0)),
  executeControlCommand: <T>() => Promise.resolve(undefined as T),
};

function widget(code: string, freshnessMode: "eod" | undefined, ctxs: WidgetMountContext[]): WidgetRegistration {
  return {
    codes: [code],
    title: code,
    supportedAssetClasses: [],
    ...(freshnessMode !== undefined ? { freshnessMode } : {}),
    mount(_c, ctx) {
      ctxs.push(ctx);
      return { unmount() {}, setVisible() {} };
    },
  };
}

const registry = (widgets: WidgetRegistration[]) =>
  buildRegistry({ "../ipc/index.ts": { createDataHubClient: () => client } }, { "../widgets/index.ts": { WIDGET_REGISTRATIONS: widgets } });

describe("EOD freshness mode (DES, FA, MECO, ECAL)", () => {
  it("DES, FA, MECO and ECAL are registered end-of-day; G and QM stay live", () => {
    const mode = (code: string) => [...CORE, ...MACRO].find((w) => w.codes.includes(code))?.freshnessMode;
    expect(["DES", "FA", "MECO", "ECAL"].map(mode)).toEqual(["eod", "eod", "eod", "eod"]);
    expect(mode("G")).toBeUndefined();
    expect(mode("QM")).toBeUndefined();
  });

  it("an end-of-day panel hides the pending STALE badge, then shows * once the widget reports", () => {
    const ctxs: WidgetMountContext[] = [];
    h = makeShell("32:9", { registry: registry([widget("DES", "eod", ctxs)]) });
    h.open("AAPL DES");
    const b = badge(h.root);
    expect(h.shell.layout.panels[0]!.freshness).toMatchObject({ code: "STALE", sourceProvider: "pending" });
    expect(b?.hidden).toBe(true);
    ctxs.at(-1)!.onFreshnessChange({ code: "*", sourceProvider: "OHLCV history", updatedAtUtc: new Date(Date.now() - 86_400_000).toISOString() });
    expect(badge(h.root)?.hidden).toBe(false);
    expect(badge(h.root)?.dataset["code"]).toBe("*");
    expect(badge(h.root)?.textContent).toBe("*");
  });

  it("a live panel keeps the pending STALE placeholder", () => {
    const ctxs: WidgetMountContext[] = [];
    h = makeShell("32:9", { registry: registry([widget("QM", undefined, ctxs)]) });
    h.open("QM");
    expect(badge(h.root)?.hidden).toBe(false);
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
  });

  it("the global ECO and ECAL panels start with no badge (MECO/ECAL registrations, real shell)", () => {
    h = makeShell("32:9", { registry: registry([...MACRO]) });
    h.open("ECO BR");
    h.open("ECAL BR");
    const badges = [...h.root.querySelectorAll<HTMLElement>(".panel__header .freshness-badge")];
    expect(badges.length).toBe(2);
    for (const el of badges) expect(el.hidden).toBe(true);
  });
});
