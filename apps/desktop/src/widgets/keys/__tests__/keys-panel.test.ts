// @vitest-environment jsdom
// KEYS panel (SPEC-0006 A4): write-only secrets (Rule S5), metadata-only key state, host status.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { HostApi, HostStatusDto, SecretMetadataDto } from "../../../ipc/host";
import { clearLogs, recentLogs } from "../../../telemetry/logger";
import { KEY_PROVIDERS, mountKeysWith } from "../panel";
import { WIDGET_REGISTRATIONS } from "../index";

const PASS = "CANARY-VAULT-PASS-99";
const KEY = "CANARY-API-KEY-88";

class FakeApi implements HostApi {
  state: HostStatusDto = { state: "ready", reason: null, vaultUnlocked: false, providers: [], lastHeartbeatUtc: null };
  keys: SecretMetadataDto[] = [];
  received: string[] = [];
  failUnlock = false;
  async status() {
    return { ...this.state };
  }
  async restart() {
    this.state = { ...this.state, state: "starting", reason: null };
  }
  async unlockVault(passphrase: string) {
    this.received.push(passphrase);
    if (this.failUnlock) throw { kind: "vault_locked" };
    this.state = { ...this.state, vaultUnlocked: true };
  }
  async lockVault() {
    this.state = { ...this.state, vaultUnlocked: false };
  }
  async listKeys() {
    return [...this.keys];
  }
  async putKey(providerId: string, keyName: string, secret: string) {
    this.received.push(secret);
    this.keys = [...this.keys.filter((k) => k.providerId !== providerId), { providerId, keyName, updatedAtUtc: "2026-12-09T00:00:00Z" }];
  }
  async deleteKey(providerId: string) {
    this.keys = this.keys.filter((k) => k.providerId !== providerId);
  }
}

const flush = async (): Promise<void> => {
  for (let i = 0; i < 10; i++) await Promise.resolve();
  await new Promise((r) => setTimeout(r, 0));
};

function type(input: HTMLInputElement, value: string): void {
  input.value = value;
  input.dispatchEvent(new Event("input"));
}

function enter(input: HTMLInputElement): void {
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
}

describe("KEYS panel", () => {
  let container: HTMLElement;
  beforeEach(() => {
    container = document.createElement("div");
    document.body.append(container);
    clearLogs();
  });
  afterEach(() => container.remove());

  it("is registered under the KEYS command", () => {
    expect(WIDGET_REGISTRATIONS.map((r) => [...r.codes])).toEqual([["KEYS"]]);
  });

  it("unlocks with the passphrase, clears the field and never echoes it", async () => {
    const api = new FakeApi();
    const panel = mountKeysWith(container, api, { pollMs: 60_000 });
    await panel.refresh();
    const pass = container.querySelector<HTMLInputElement>('input[aria-label="Vault passphrase"]')!;
    expect(pass.type).toBe("password");
    type(pass, PASS);
    enter(pass);
    await flush();
    expect(api.received).toEqual([PASS]);
    expect(pass.value).toBe("");
    expect(container.textContent).toContain("Unlocked");
    expect(container.innerHTML).not.toContain(PASS);
    expect(JSON.stringify(recentLogs())).not.toContain(PASS);
    panel.unmount();
  });

  it("a refused passphrase shows a stable message and clears the field", async () => {
    const api = new FakeApi();
    api.failUnlock = true;
    const panel = mountKeysWith(container, api, { pollMs: 60_000 });
    await panel.refresh();
    const pass = container.querySelector<HTMLInputElement>('input[aria-label="Vault passphrase"]')!;
    type(pass, PASS);
    enter(pass);
    await flush();
    expect(pass.value).toBe("");
    expect(container.querySelector(".keys__note")!.textContent).toBe("Vault locked or wrong passphrase.");
    expect(container.innerHTML).not.toContain(PASS);
    expect(JSON.stringify(recentLogs())).not.toContain(PASS);
    panel.unmount();
  });

  it("keys are write-only: set/not set from metadata, field cleared, delete offered", async () => {
    const api = new FakeApi();
    api.state = { ...api.state, vaultUnlocked: true };
    const panel = mountKeysWith(container, api, { pollMs: 60_000 });
    await panel.refresh();
    expect(KEY_PROVIDERS.map((p) => p.id)).toEqual(["brapi", "tiingo", "fred_alfred", "sec_edgar"]);
    // The label names the vendor, so the user knows which key to paste.
    expect(KEY_PROVIDERS.map((p) => p.label)).toEqual(["Brazil equities (brapi)", "US equities (Tiingo)", "US macro (FRED)", "US filings (SEC) · contact"]);
    expect(KEY_PROVIDERS.find((p) => p.id === "fred_alfred")?.keyName).toBe("api_key");
    const row = container.querySelector<HTMLElement>('[data-provider="brapi"]')!;
    expect(row.textContent).toContain("Not set");
    const field = row.querySelector<HTMLInputElement>("input")!;
    expect(field.type).toBe("password");
    type(field, KEY);
    enter(field);
    await flush();
    expect(api.received).toEqual([KEY]);
    expect(field.value).toBe("");
    expect(row.textContent).toContain("Key set");
    expect(row.textContent).toContain("Replace");
    expect(container.innerHTML).not.toContain(KEY);
    expect(JSON.stringify(recentLogs())).not.toContain(KEY);
    const del = [...row.querySelectorAll("button")].find((b) => b.textContent === "Delete")!;
    expect(del.hidden).toBe(false);
    del.click();
    await flush();
    expect(row.textContent).toContain("Not set");
    panel.unmount();
  });

  it("the SEC contact row stores sec_edgar / user_agent write-only, like a key (Rule S5)", async () => {
    const CONTACT = "CanaryApp canary-contact-77@sentinel-terminal.dev";
    const api = new FakeApi();
    const seen: [string, string][] = [];
    const put = api.putKey.bind(api);
    api.putKey = async (providerId: string, keyName: string, secret: string) => {
      seen.push([providerId, keyName]);
      await put(providerId, keyName, secret);
    };
    api.state = { ...api.state, vaultUnlocked: true };
    const panel = mountKeysWith(container, api, { pollMs: 60_000 });
    await panel.refresh();
    const row = container.querySelector<HTMLElement>('[data-provider="sec_edgar"]')!;
    expect(row.textContent).toContain("US filings (SEC) · contact");
    expect(row.textContent).toContain("Not set");
    const field = row.querySelector<HTMLInputElement>('input[aria-label="US filings (SEC) contact"]')!;
    expect(field.type).toBe("password");
    expect(field.placeholder).toBe("App name and email");
    type(field, CONTACT);
    enter(field);
    await flush();
    expect(seen).toEqual([["sec_edgar", "user_agent"]]);
    expect(api.received).toEqual([CONTACT]);
    expect(field.value).toBe("");
    expect(row.textContent).toContain("Contact set");
    expect(container.querySelector(".keys__note")!.textContent).toBe("Contact saved.");
    expect(container.innerHTML).not.toContain("canary");
    expect(JSON.stringify(recentLogs())).not.toContain("canary");
    // An API key stored for the same provider does not count as the contact.
    api.keys = [{ providerId: "sec_edgar", keyName: "api_key", updatedAtUtc: "2026-12-09T00:00:00Z" }];
    await panel.refresh();
    expect(row.textContent).toContain("Not set");
    panel.unmount();
  });

  it("shows a faulted host with a Retry action, and key fields stay disabled while locked", async () => {
    const api = new FakeApi();
    api.state = { state: "faulted", reason: "host_crash_loop", vaultUnlocked: false, providers: [], lastHeartbeatUtc: null };
    const panel = mountKeysWith(container, api, { pollMs: 60_000 });
    await panel.refresh();
    expect(container.textContent).toContain("faulted");
    expect(container.textContent).toContain("host_crash_loop");
    const retry = [...container.querySelectorAll("button")].find((b) => b.textContent === "Retry")!;
    expect(retry.hidden).toBe(false);
    const field = container.querySelector<HTMLInputElement>('[data-provider="tiingo"] input')!;
    expect(field.disabled).toBe(true);
    retry.click();
    await flush();
    expect(container.textContent).toContain("starting");
    panel.unmount();
  });

  it("a missing host never throws and the panel stays usable", async () => {
    const api = new FakeApi();
    api.status = () => Promise.reject({ kind: "host", detail: { code: "HOST_UNAVAILABLE" } });
    const panel = mountKeysWith(container, api, { pollMs: 60_000 });
    await panel.refresh();
    expect(container.textContent).toContain("Unknown");
    panel.unmount();
    expect(container.children.length).toBe(0);
  });
});
