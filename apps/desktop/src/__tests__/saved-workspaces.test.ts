// @vitest-environment jsdom
// WS saved workspaces (batch F): snapshots go to the host's user.state (ns ws.layouts), load back
// through validateWorkspace and replace the open tabs; openFunction builds the command line.
import { describe, expect, it } from "vitest";
import { createMemoryPersistence } from "../shell/persistence";
import { openFunctionLine } from "../shell/PanelView";
import { WorkspaceModel } from "../shell/workspace";
import { WS_LAYOUTS_NS, cleanName, listSaved, renameSaved, saveCurrent, type LayoutStore } from "../shell/WorkspacesMenu";

class MemStore implements LayoutStore {
  rows = new Map<string, string>();
  async stateList(ns: string) {
    expect(ns).toBe(WS_LAYOUTS_NS);
    return [...this.rows.entries()].map(([key, value_json]) => ({ key, value_json, updated_at: "2026-12-09T10:00:00Z" }));
  }
  async statePut(_ns: string, key: string, value: unknown) {
    this.rows.set(key, JSON.stringify(value));
  }
  async stateDelete(_ns: string, key: string) {
    this.rows.delete(key);
  }
}

function model(): WorkspaceModel {
  return new WorkspaceModel({ persistence: createMemoryPersistence(), autosave: false });
}

describe("saved workspaces", () => {
  it("saves, lists, renames, loads and survives a corrupt entry", async () => {
    const ws = model();
    ws.renameTab(ws.activeTab.id, "Brazil");
    ws.newTab();
    const bridge = { snapshot: () => ws.toPersisted(), apply: (p: Parameters<WorkspaceModel["replaceAll"]>[0]) => ws.replaceAll(p) };
    const store = new MemStore();
    await saveCurrent(store, bridge, "  Morning\u0007 ", () => new Date("2026-12-09T09:00:00Z"));
    store.rows.set("broken", "{not json");
    let list = await listSaved(store);
    const morning = list.find((s) => s.name === "Morning");
    expect(morning?.tabs).toBe(2);
    expect(morning?.savedAtUtc).toBe("2026-12-09T09:00:00.000Z");
    expect(list.find((s) => s.name === "broken")?.workspace).toBeUndefined();

    await renameSaved(store, morning!, "Open");
    list = await listSaved(store);
    expect(list.map((s) => s.name).sort()).toEqual(["Open", "broken"]);

    const fresh = model();
    expect(fresh.tabs).toHaveLength(1);
    const saved = list.find((s) => s.name === "Open")!.workspace!;
    expect(fresh.replaceAll(saved)).toBe(true);
    expect(fresh.tabs.map((t) => t.title)).toEqual(["Brazil", "New tab"]);
    expect(new Set(fresh.tabs.map((t) => t.id)).size).toBe(2);
  });

  it("cleans names", () => {
    expect(cleanName("  a\u0000b  ")).toBe("ab");
    expect(cleanName("x".repeat(100))).toHaveLength(64);
  });
});

describe("openFunction line (C3)", () => {
  it("prefixes the security and appends a modifier", () => {
    expect(openFunctionLine("HELP")).toBe("HELP");
    expect(openFunctionLine("DES", { symbolDisplay: "PETR4 B3" })).toBe("PETR4 B3 DES");
    expect(openFunctionLine("G", { symbolDisplay: "AAPL US", modifier: "5D" })).toBe("AAPL US G 5D");
  });
});
