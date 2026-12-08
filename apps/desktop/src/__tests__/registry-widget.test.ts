// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { buildRegistry } from "../registry/bootstrap";
import type { WidgetMountContext, WidgetRegistration } from "../registry/contracts";
import { createMemoryPersistence } from "../shell/persistence";
import { Shell } from "../shell/Shell";

let shell: Shell | undefined;
afterEach(() => shell?.destroy());

function setup(registrations: WidgetRegistration[]): HTMLElement {
  document.body.replaceChildren();
  const root = document.createElement("div");
  document.body.append(root);
  // SPEC-0020: the workspace persists; tests start from an empty in-memory store.
  shell = new Shell(root, {
    registry: buildRegistry({}, { w: { WIDGET_REGISTRATIONS: registrations } }),
    persistence: createMemoryPersistence(),
    clock: false,
    autosave: false,
  });
  return root;
}

describe("registered widgets replace the placeholder renderer", () => {
  it("mounts a registered widget with the contract context and unmounts on close", () => {
    const calls: string[] = [];
    let ctx: WidgetMountContext | undefined;
    const widget: WidgetRegistration = {
      codes: ["DES"],
      title: "Description",
      supportedAssetClasses: ["EQ"],
      mount(container, c) {
        ctx = c;
        container.textContent = "real widget";
        calls.push("mount");
        return { unmount: () => calls.push("unmount"), setVisible: () => undefined };
      },
    };
    const root = setup([widget]);
    shell!.executeInput("AAPL EQ DES 1Y");
    expect(root.querySelector(".panel__body")?.textContent).toBe("real widget");
    expect(root.querySelector(".placeholder")).toBeNull();
    expect(ctx).toMatchObject({ commandCode: "DES", invokedCode: "DES", symbolDisplay: "AAPL", modifier: "1Y", tickerGroup: "None" });
    expect(ctx?.canonicalFigi).toMatch(/^BBG/);
    ctx?.onFreshnessChange({ code: "STALE", sourceProvider: "p", updatedAtUtc: new Date().toISOString() });
    expect(root.querySelector(".freshness-badge")?.textContent).toBe("STALE");
    ctx?.onNavigateSymbol("BBGMSFT00001", "MSFT");
    expect(shell!.layout.panels[0]?.symbol).toBe("MSFT");
    expect(calls).toEqual(["mount", "unmount", "mount"]); // remounted for the new symbol
    shell!.layout.closeFocused();
    expect(calls[calls.length - 1]).toBe("unmount");
  });

  it("passes the alias as typed in invokedCode while commandCode stays canonical", () => {
    const seen: [string, string][] = [];
    const widget: WidgetRegistration = {
      codes: ["G", "GIP", "GIP5"],
      title: "Chart",
      supportedAssetClasses: ["EQ"],
      mount(_c, ctx) {
        seen.push([ctx.invokedCode, ctx.commandCode]);
        return { unmount() {}, setVisible() {} };
      },
    };
    setup([widget]);
    shell!.executeInput("AAPL GIP5");
    shell!.executeInput("AAPL GIP");
    expect(seen).toEqual([["GIP5", "GIP"], ["GIP", "GIP"]]);
  });

  it("alias-only registrations resolve by invokedCode first", () => {
    const hits: string[] = [];
    const mk = (codes: string[], tag: string): WidgetRegistration => ({
      codes,
      title: tag,
      supportedAssetClasses: [],
      mount(c) {
        c.textContent = tag;
        hits.push(tag);
        return { unmount() {}, setVisible() {} };
      },
    });
    const root = setup([mk(["DVD"], "canonical"), mk(["DIV"], "alias")]);
    shell!.executeInput("AAPL DIV");
    shell!.executeInput("AAPL DVD");
    expect(hits).toEqual(["alias", "canonical"]);
    expect(root.querySelectorAll(".panel__body")[0]?.textContent).toBe("alias");
  });
});
