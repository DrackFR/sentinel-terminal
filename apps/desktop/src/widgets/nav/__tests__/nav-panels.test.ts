// @vitest-environment jsdom
// Core navigation pack (batch F): panels drive the host through NavApi only (Rule S4) and show
// "—" / an empty state when the host has nothing.
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HostStatusDto } from "../../../ipc/bindings";
import type { Alert, AlertSpec, AlertsAnswer, AppInfo, AppSettings, NavApi, SecurityHit, StateEntry } from "../api";
import { WIDGET_REGISTRATIONS } from "../index";
import {
  CALC_HISTORY_NS,
  CMD_HISTORY_NS,
  NOTES_NS,
  alertStatusText,
  catalogRows,
  filterCatalog,
  mountAlertsWith,
  mountCalcWith,
  mountCatalogWith,
  mountChangeWith,
  mountConnectWith,
  mountNotesWith,
  mountSecfWith,
  mountSettingsWith,
  noteKeyFor,
} from "../panels";
import { alertMessage, freshTriggers, startAlertNotifier, SEEN_KEY, SEEN_NS } from "../notifier";

const flush = async (): Promise<void> => {
  for (let i = 0; i < 6; i++) await Promise.resolve();
  await new Promise((r) => setTimeout(r, 0));
};

class FakeNav implements NavApi {
  state = new Map<string, Map<string, StateEntry>>();
  settingsValue: AppSettings = {
    personal_use_effective: false,
    personal_use_configured: false,
    personal_use_allowed: true,
    restart_required: false,
    data_root: "C:/tmp/sentinel-data",
    config_path: "C:/tmp/sentinel-data/host/host.toml",
    profile: "dev",
  };
  alertsList: Alert[] = [];
  personalUse = false;
  hits: SecurityHit[] = [];
  restarts = 0;
  calls: string[] = [];
  offline = false;
  async appInfo(includeChangelog = false): Promise<AppInfo> {
    this.calls.push("appInfo");
    if (this.offline) throw { kind: "not_ready" };
    return {
      version: "0.3.0",
      commands: [
        { code: "HELP", aliases: [], domain: "CoreNavigation", scope: "global", status: "Implemented" },
        { code: "ENT", aliases: [], domain: "CoreNavigation", scope: "global", status: "Planned" },
        { code: "DES", aliases: [], domain: "EquityAnalysis", scope: "security", status: "Implemented" },
      ],
      changelog: includeChangelog ? [{ date: "2026-12-01", reference: "#142", title: "derivatives pack", codes: ["OMON"] }] : [],
    };
  }
  async settings(set?: boolean): Promise<AppSettings> {
    if (set !== undefined) {
      this.settingsValue = { ...this.settingsValue, personal_use_configured: set, restart_required: set !== this.settingsValue.personal_use_effective };
    }
    return { ...this.settingsValue };
  }
  private ns(ns: string): Map<string, StateEntry> {
    let m = this.state.get(ns);
    if (m === undefined) {
      m = new Map();
      this.state.set(ns, m);
    }
    return m;
  }
  async stateGet(ns: string, key: string): Promise<StateEntry | undefined> {
    return this.ns(ns).get(key);
  }
  async statePut(ns: string, key: string, value: unknown): Promise<void> {
    this.ns(ns).set(key, { key, value_json: JSON.stringify(value), updated_at: "2026-12-09T10:00:00Z" });
  }
  async stateDelete(ns: string, key: string): Promise<void> {
    this.ns(ns).delete(key);
  }
  async stateList(ns: string): Promise<StateEntry[]> {
    return [...this.ns(ns).values()].sort((a, b) => a.key.localeCompare(b.key));
  }
  async alerts(req: { action: "list" } | { action: "put"; alert: AlertSpec } | { action: "delete" | "rearm"; id: string }): Promise<AlertsAnswer> {
    this.calls.push(`alerts:${req.action}`);
    let putId = "";
    if (req.action === "put") {
      putId = `al-${this.alertsList.length + 1}`;
      this.alertsList.push({
        spec: { ...req.alert, id: putId },
        state: "armed",
        created_at: "2026-12-09T10:00:00Z",
        triggered_at: null,
        trigger_price: null,
        trigger_seq: 0,
        last_price: null,
        last_change_pct: null,
        last_known_at: null,
        status_code: this.personalUse ? null : "NO_SOURCE",
      });
    } else if (req.action === "delete") {
      this.alertsList = this.alertsList.filter((a) => a.spec.id !== req.id);
    } else if (req.action === "rearm") {
      this.alertsList = this.alertsList.map((a) => (a.spec.id === req.id ? { ...a, state: "armed", triggered_at: null, trigger_price: null } : a));
    }
    return { alerts: this.alertsList.map((a) => ({ ...a })), evaluating: this.personalUse, source: this.personalUse ? "yahoo" : null, personal_use: this.personalUse, trigger_seq: 0, put_id: putId };
  }
  async search(query: string): Promise<{ hits: SecurityHit[]; personal_use: boolean }> {
    this.calls.push(`search:${query}`);
    return { hits: this.hits, personal_use: this.personalUse };
  }
  async providers() {
    return [
      { provider_id: "brapi", region: "BR", asset_classes: ["EQ"], byok_required: true, state: "healthy" },
      { provider_id: "yahoo", region: "GLOBAL", asset_classes: ["EQ", "CUR"], byok_required: false, state: "disabled" },
    ];
  }
  async hostStatus(): Promise<HostStatusDto> {
    return { state: "ready", reason: null, vaultUnlocked: true, providers: [], lastHeartbeatUtc: "2026-12-09T10:00:00Z" } as HostStatusDto;
  }
  async restartHost(): Promise<void> {
    this.restarts += 1;
    this.settingsValue = { ...this.settingsValue, personal_use_effective: this.settingsValue.personal_use_configured, restart_required: false };
  }
  async listKeys() {
    return [{ providerId: "brapi", keyName: "api_key", updatedAtUtc: "2026-12-01T00:00:00Z" }];
  }
}

const host = (): HTMLElement => {
  const el = document.createElement("div");
  document.body.append(el);
  return el;
};

afterEach(() => {
  document.body.replaceChildren();
});

describe("nav registrations", () => {
  it("registers HELP CMD CHANGE SET CONNECT AL NOTE CALC SECF, and not WS or ENT", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes);
    expect(codes.sort()).toEqual(["AL", "CALC", "CHANGE", "CMD", "CONNECT", "HELP", "NOTE", "SECF", "SET"]);
    for (const r of WIDGET_REGISTRATIONS) {
      if (r.codes[0] === "AL") expect(r.dataFeed).toBeUndefined();
      else expect(r.dataFeed).toBe(false);
    }
  });
});

describe("HELP / CMD", () => {
  it("joins the TS catalog with the host status and filters by code, word and status", () => {
    const rows = catalogRows([{ code: "HELP", aliases: [], domain: "CoreNavigation", scope: "global", status: "Implemented" }]);
    expect(rows.length).toBe(216);
    expect(rows.find((r) => r.spec.code === "HELP")?.status).toBe("Implemented");
    expect(rows.find((r) => r.spec.code === "ENT")?.status).toBeUndefined();
    expect(filterCatalog(rows, "calculator").map((r) => r.spec.code)).toEqual(["CALC"]);
    expect(filterCatalog(rows, "implemented").map((r) => r.spec.code)).toEqual(["HELP"]);
  });

  it("HELP shows statuses from the host, a help page and the shortcuts", async () => {
    const api = new FakeNav();
    const opened: string[] = [];
    const el = host();
    const p = mountCatalogWith(el, { commandCode: "HELP", openFunction: (c) => opened.push(c) }, api, "help");
    await flush();
    expect(el.textContent).toContain("Sentinel 0.3.0");
    expect(el.textContent).toContain("Keyboard shortcuts");
    expect(el.textContent).toContain("Planned");
    p.unmount();
    expect(el.childElementCount).toBe(0);
  });

  it("HELP says status — when the host is offline", async () => {
    const api = new FakeNav();
    api.offline = true;
    const el = host();
    mountCatalogWith(el, { commandCode: "HELP" }, api, "help");
    await flush();
    expect(el.querySelector(".nav__status")?.textContent).toBe("Data host offline.");
    expect(el.textContent).toContain("status —");
  });
});

describe("CHANGE", () => {
  it("lists the host change log", async () => {
    const el = host();
    mountChangeWith(el, { commandCode: "CHANGE" }, new FakeNav());
    await flush();
    expect(el.textContent).toContain("derivatives pack");
    expect(el.textContent).toContain("1 entries");
  });
});

describe("SET", () => {
  it("writes the personal-use switch through the host and offers a restart", async () => {
    const api = new FakeNav();
    const el = host();
    mountSettingsWith(el, { commandCode: "SET" }, api, { retryMs: 1 });
    await flush();
    expect(el.textContent).toContain("C:/tmp/sentinel-data");
    expect(el.textContent).toContain("Colour theme");
    expect(el.textContent).toContain("Dark (v2)");
    const sw = el.querySelector<HTMLElement>("[role='switch'], input[type='checkbox'], button[aria-checked]");
    expect(sw).not.toBeNull();
    sw?.click();
    await flush();
    expect(api.settingsValue.personal_use_configured).toBe(true);
    expect(el.textContent).toContain("Applies after a data host restart");
    const restart = [...el.querySelectorAll("button")].find((b) => b.textContent === "Restart data host");
    expect(restart?.closest("[hidden]")).toBeNull();
    restart?.click();
    await flush();
    expect(api.restarts).toBe(1);
  });
});

describe("CONNECT", () => {
  it("lists providers with key state and labels personal-use sources", async () => {
    const el = host();
    mountConnectWith(el, { commandCode: "CONNECT" }, new FakeNav());
    await flush();
    expect(el.textContent).toContain("brapi");
    expect(el.textContent).toContain("Key set");
    expect(el.textContent).toContain("Personal use");
    expect(el.textContent).toContain("Unlocked");
  });
});

describe("AL", () => {
  it("adds, lists and deletes alerts through the host and says when there is no source", async () => {
    const api = new FakeNav();
    const el = host();
    let tick: (() => void) | undefined;
    const p = mountAlertsWith(el, { commandCode: "AL", symbolDisplay: "AAPL US" }, api, { setInterval: (fn) => ((tick = fn), 1), clearInterval: () => undefined });
    await flush();
    expect(el.textContent).toContain("No alerts yet");
    expect(el.textContent).toContain("No quote source");
    const inputs = el.querySelectorAll<HTMLInputElement>("input");
    expect(inputs[0]?.value).toBe("AAPL");
    expect(inputs[1]?.value).toBe("US");
    inputs[2]!.value = "250";
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Add alert")?.click();
    await flush();
    expect(api.alertsList).toHaveLength(1);
    expect(api.alertsList[0]?.spec.threshold).toBe(250);
    expect(el.textContent).toContain("AAPL US");
    tick?.();
    await flush();
    expect(api.calls.filter((c) => c === "alerts:list").length).toBe(2);
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Delete")?.click();
    await flush();
    expect(api.alertsList).toHaveLength(0);
    p.unmount();
  });

  it("refuses an alert without a numeric level", async () => {
    const api = new FakeNav();
    const el = host();
    mountAlertsWith(el, { commandCode: "AL" }, api, { setInterval: () => 1, clearInterval: () => undefined });
    await flush();
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Add alert")?.click();
    await flush();
    expect(api.alertsList).toHaveLength(0);
    expect(el.querySelector(".nav__status")?.textContent).toContain("numeric level");
  });

  it("maps status codes to text", () => {
    const a = { status_code: "BAD_SYMBOL", last_known_at: null } as Alert;
    expect(alertStatusText(a)).toBe("Unknown symbol");
  });
});

describe("AL notifier", () => {
  const trig = (id: string, at: string): Alert => ({
    spec: { id, ticker: "PETR4", exchange: "B3", figi: null, condition: "price_above", threshold: 40, note: "" },
    state: "triggered",
    created_at: "2026-12-09T09:00:00Z",
    triggered_at: at,
    trigger_price: 40.5,
    trigger_seq: 1,
    last_price: 40.5,
    last_change_pct: 1,
    last_known_at: at,
    status_code: null,
  });

  it("announces each new trigger once and keeps the mark in the host", async () => {
    const api = new FakeNav();
    api.alertsList = [trig("old", "2026-12-09T09:30:00Z")];
    const toasts: string[] = [];
    const os: string[] = [];
    const n = startAlertNotifier(api, { toast: (t) => toasts.push(t), osNotify: (_t, b) => os.push(b), setInterval: () => 1, clearInterval: () => undefined });
    await flush();
    expect(toasts).toEqual([]); // first run: baseline, no burst of old news
    expect(JSON.parse(api.state.get(SEEN_NS)?.get(SEEN_KEY)?.value_json ?? "{}").at).toBe("2026-12-09T09:30:00Z");
    api.alertsList.push(trig("new", "2026-12-09T10:05:00Z"));
    await n.tick();
    await n.tick();
    expect(toasts).toHaveLength(1);
    expect(toasts[0]).toContain("PETR4 B3");
    expect(os).toHaveLength(1);
    n.stop();
  });

  it("formats and filters triggers", () => {
    expect(alertMessage(trig("x", "2026-12-09T10:00:00Z"))).toBe("PETR4 B3: Price ≥ 40 hit at 40.5");
    expect(freshTriggers([trig("a", "2026-12-09T10:00:00Z")], "2026-12-09T10:00:00Z")).toHaveLength(0);
  });
});

describe("NOTE", () => {
  it("saves a security note in the host and lists it", async () => {
    vi.useFakeTimers();
    try {
      const api = new FakeNav();
      const el = host();
      const p = mountNotesWith(el, { commandCode: "NOTE", symbolDisplay: "PETR4 B3" }, api, { saveDelayMs: 10 });
      await vi.runAllTimersAsync();
      [...el.querySelectorAll("button")].find((b) => b.textContent === "Security note")?.click();
      await vi.runAllTimersAsync();
      const area = el.querySelector("textarea")!;
      area.value = "Watch the dividend date.";
      area.dispatchEvent(new Event("input"));
      await vi.advanceTimersByTimeAsync(20);
      await vi.runAllTimersAsync();
      const saved = api.state.get(NOTES_NS)?.get(noteKeyFor("security", "PETR4 B3"));
      expect(JSON.parse(saved?.value_json ?? "{}").text).toBe("Watch the dividend date.");
      expect(el.querySelector(".nav__side")?.textContent).toContain("PETR4 B3");
      p.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("builds stable keys", () => {
    expect(noteKeyFor("security", " petr4 b3 ")).toBe("sec:PETR4 B3");
    expect(noteKeyFor("workspace", "Brazil")).toBe("ws:Brazil");
  });
});

describe("CALC", () => {
  it("evaluates, keeps history in the host and supports ans", async () => {
    const api = new FakeNav();
    const el = host();
    mountCalcWith(el, { commandCode: "CALC" }, api);
    await flush();
    const input = el.querySelector("input")!;
    input.value = "chg(50, 55)";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await flush();
    expect(el.querySelector(".nav__result")?.textContent).toBe("10");
    input.value = "ans * 2";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await flush();
    expect(el.querySelector(".nav__result")?.textContent).toBe("20");
    const hist = JSON.parse(api.state.get(CALC_HISTORY_NS)?.get("recent")?.value_json ?? "{}");
    expect(hist.items.map((i: { expr: string }) => i.expr)).toEqual(["ans * 2", "chg(50, 55)"]);
    input.value = "1 +";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await flush();
    expect(el.querySelector(".nav__result")?.getAttribute("data-tone")).toBe("warn");
  });
});

describe("SECF", () => {
  it("searches through the host and opens DES for a hit", async () => {
    const api = new FakeNav();
    api.hits = [{ ticker: "PETR4", exchange: "B3", name: "Petrobras PN", asset_class: "EQ", figi: "BBG000B9XRY4", source: "identity" }];
    const opened: string[] = [];
    const el = host();
    mountSecfWith(el, { commandCode: "SECF", openFunction: (c, t) => opened.push(`${t?.symbolDisplay ?? ""} ${c}`) }, api);
    const input = el.querySelector("input")!;
    input.value = "PETR4";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await flush();
    expect(el.textContent).toContain("Petrobras PN");
    expect(el.textContent).toContain("Name search needs personal-use sources");
    [...el.querySelectorAll("button")].find((b) => b.textContent === "DES")?.click();
    expect(opened).toEqual(["PETR4 B3 DES"]);
  });
});

describe("CMD", () => {
  it("records opened functions in the host history", async () => {
    const api = new FakeNav();
    const opened: string[] = [];
    const el = host();
    mountCatalogWith(el, { commandCode: "CMD", openFunction: (c) => opened.push(c) }, api, "cmd");
    await flush();
    expect(el.textContent).toContain("No recent functions.");
    await api.statePut(CMD_HISTORY_NS, "recent", { v: 1, items: ["CALC"] });
    const el2 = host();
    mountCatalogWith(el2, { commandCode: "CMD", openFunction: (c) => opened.push(c) }, api, "cmd");
    await flush();
    const chip = [...el2.querySelectorAll(".nav__chip")].find((b) => b.textContent === "CALC") as HTMLElement | undefined;
    chip?.click();
    await flush();
    expect(opened).toEqual(["CALC"]);
    expect(JSON.parse(api.state.get(CMD_HISTORY_NS)?.get("recent")?.value_json ?? "{}").items[0]).toBe("CALC");
  });
});
