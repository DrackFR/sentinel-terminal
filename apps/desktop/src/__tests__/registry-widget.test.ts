// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { buildRegistry } from "../registry/bootstrap";
import type { WidgetMountContext, WidgetRegistration } from "../registry/contracts";
import { Shell } from "../shell/Shell";

let shell: Shell | undefined;
afterEach(() => shell?.destroy());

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
    document.body.replaceChildren();
    const root = document.createElement("div");
    document.body.append(root);
    shell = new Shell(root, { registry: buildRegistry({}, { w: { widgets: [widget] } }) });
    shell.executeInput("AAPL EQ DES 1Y");
    expect(root.querySelector(".panel__body")?.textContent).toBe("real widget");
    expect(root.querySelector(".placeholder")).toBeNull();
    expect(ctx).toMatchObject({ commandCode: "DES", symbolDisplay: "AAPL", modifier: "1Y", tickerGroup: "None" });
    expect(ctx?.canonicalFigi).toMatch(/^BBG/);
    ctx?.onFreshnessChange({ code: "STALE", sourceProvider: "p", updatedAtUtc: "t" });
    expect(root.querySelector(".freshness-badge")?.textContent).toBe("STALE");
    ctx?.onNavigateSymbol("BBGMSFT00001", "MSFT");
    expect(shell.layout.panels[0]?.symbol).toBe("MSFT");
    expect(calls).toEqual(["mount", "unmount", "mount"]); // remounted for the new symbol
    shell.layout.closeFocused();
    expect(calls[calls.length - 1]).toBe("unmount");
  });
});
