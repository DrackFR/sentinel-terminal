// Test helpers for the SQuant pack (not a test file).
import { registerPanelHost } from "../../../ui";
import type { FunctionTab, PanelHost } from "../../../ui";
import type { WidgetMountContext } from "../../../registry/contracts";
import { createMockDataHubClient } from "../../../registry/mock-datahub";
import { createDemoSquantClient } from "../demo/client";
import { type PickedClient, markDemo } from "../shared/client";
import type { FreshnessMeta } from "../shared/freshness";
import { type SquantShell, detachedShell } from "../shared/host";
import type { LoadAppServices } from "../shared/services";

/** Lets timers/microtasks of the demo client (stepMs 0) run. */
export async function flush(rounds = 30): Promise<void> {
  for (let i = 0; i < rounds; i += 1) await new Promise((r) => setTimeout(r, 0));
}

/** Waits until `pred` holds (or fails after `rounds`). */
export async function until(pred: () => boolean, rounds = 400): Promise<void> {
  for (let i = 0; i < rounds; i += 1) {
    if (pred()) return;
    await new Promise((r) => setTimeout(r, 0));
  }
  throw new Error("condition not met");
}

export function demoPicked(stepMs = 0): PickedClient & { client: ReturnType<typeof createDemoSquantClient> } {
  const client = createDemoSquantClient({ stepMs });
  markDemo(client);
  return { client, demo: true };
}

export interface FakeHost extends PanelHost {
  readonly calls: {
    tabs: { tabs: readonly FunctionTab[]; active: string }[];
    active: string[];
    demo: boolean[];
    busy: boolean[];
    help: number;
    suffix: (string | undefined)[];
  };
  select(id: string): void;
}

export function fakeHost(container: HTMLElement, initialFunctionTab?: string): FakeHost & { unregister(): void } {
  let onSelect: ((id: string) => void) | undefined;
  const calls: FakeHost["calls"] = { tabs: [], active: [], demo: [], busy: [], help: 0, suffix: [] };
  const host: FakeHost = {
    panelId: "p1",
    initialFunctionTab,
    calls,
    setFunctionTabs(tabs, activeId, cb) {
      calls.tabs.push({ tabs, active: activeId });
      onSelect = cb;
    },
    setActiveFunctionTab(id) {
      calls.active.push(id);
    },
    clearFunctionTabs() {},
    setExportHandler() {},
    setSettingsRenderer() {},
    setHelp() {
      calls.help += 1;
    },
    setTitleSuffix(t) {
      calls.suffix.push(t);
    },
    setDemoData(on) {
      calls.demo.push(on);
    },
    setBusy(b) {
      calls.busy.push(b);
    },
    setRefreshHandler() {},
    select(id) {
      onSelect?.(id);
    },
  };
  const unregister = registerPanelHost(container, host);
  return Object.assign(host, { unregister });
}

export function mountCtx(code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext & { fresh: FreshnessMeta[] } {
  const fresh: FreshnessMeta[] = [];
  return {
    panelId: "p1",
    commandCode: code,
    invokedCode: code,
    tickerGroup: "None",
    dataHub: createMockDataHubClient(),
    onFreshnessChange: (m) => fresh.push(m),
    onNavigateSymbol: () => undefined,
    fresh,
    ...extra,
  };
}

/** An unhosted shell for tab-level tests. */
export function testShell(code = "QNT"): SquantShell {
  return detachedShell({ panelId: "p1", invokedCode: code });
}

/** The `apps` chunk services, as the pack entry injects them. */
export const loadAppServices: LoadAppServices = () => import("../apps/services").then((m) => m.APP_SERVICES);
