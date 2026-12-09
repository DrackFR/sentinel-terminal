// @vitest-environment jsdom
// KEYS panel (SPEC-0006 A4): write-only secrets (Rule S5), metadata-only key state, host status.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { HostApi, HostStatusDto, PersonalBbImportDto, PersonalBbScanDto, SecretMetadataDto } from "../../../ipc/host";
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
  scan: PersonalBbScanDto = { supported: false, entries: [] };
  imported: string[][] = [];
  overwrites: string[][] = [];
  importResult: PersonalBbImportDto = { imported: 0, failed: [] };
  rejectPut: string | null = null;
  async personalbbScan() {
    return { ...this.scan };
  }
  async personalbbImport(names: string[], overwrite: string[]) {
    this.imported.push(names);
    this.overwrites.push(overwrite);
    return this.importResult;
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

  it("refuses an invalid SEC contact inline with the host's exact reason and never says saved", async () => {
    const BAD = "CanaryApp canary-owner@example.com";
    const api = new FakeApi();
    api.putKey = async (_p: string, _k: string, secret: string) => {
      api.received.push(secret);
      throw { kind: "credential_rejected", detail: { reason: "contact email is a placeholder" } };
    };
    api.state = { ...api.state, vaultUnlocked: true };
    const panel = mountKeysWith(container, api, { pollMs: 60_000 });
    await panel.refresh();
    const row = container.querySelector<HTMLElement>('[data-provider="sec_edgar"]')!;
    const field = row.querySelector<HTMLInputElement>('input[aria-label="US filings (SEC) contact"]')!;
    type(field, BAD);
    enter(field);
    await flush();
    const note = container.querySelector(".keys__note")!;
    expect(note.textContent).toBe("Contact not saved: contact email is a placeholder.");
    expect(note.classList.contains("is-error")).toBe(true);
    expect(note.textContent).not.toContain("saved.");
    expect(row.textContent).toContain("Not set");
    expect(field.value).toBe("");
    expect(container.innerHTML).not.toContain("canary");
    expect(JSON.stringify(recentLogs())).not.toContain("canary");
    panel.unmount();
  });

  describe("Import from PersonalBB", () => {
    const entries = [
      { name: "BRAPI_TOKEN", label: "Brazil equities (brapi)", providerId: "brapi", keyName: "api_key" },
      { name: "FRED_API_KEY", label: "US macro (FRED)", providerId: "fred_alfred", keyName: "api_key" },
    ];
    const importButton = (): HTMLButtonElement | undefined =>
      [...container.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Import from PersonalBB");
    const button = (label: string): HTMLButtonElement =>
      [...container.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label)!;

    it("is hidden while the vault is locked and on a platform that cannot read the store", async () => {
      const api = new FakeApi();
      api.scan = { supported: true, entries };
      const locked = mountKeysWith(container, api, { pollMs: 60_000 });
      await locked.refresh();
      expect(importButton()?.closest("section")?.hidden ?? true).toBe(true);
      locked.unmount();

      const other = new FakeApi();
      other.state = { ...other.state, vaultUnlocked: true };
      other.scan = { supported: false, entries: [] };
      const panel = mountKeysWith(container, other, { pollMs: 60_000 });
      await panel.refresh();
      expect(importButton()?.closest("section")?.hidden ?? true).toBe(true);
      panel.unmount();
    });

    it("lists names only, imports just the ticked ones and reports the count", async () => {
      const api = new FakeApi();
      api.state = { ...api.state, vaultUnlocked: true };
      api.scan = { supported: true, entries };
      api.importResult = { imported: 1, failed: [] };
      const panel = mountKeysWith(container, api, { pollMs: 60_000 });
      await panel.refresh();
      expect(importButton()!.closest("section")!.hidden).toBe(false);
      importButton()!.click();
      await flush();
      const lines = [...container.querySelectorAll<HTMLElement>("[data-import]")];
      expect(lines.map((l) => l.textContent)).toEqual(["BRAPI_TOKEN → Brazil equities (brapi)", "FRED_API_KEY → US macro (FRED)"]);
      // Untick the FRED row (everything starts ticked).
      lines[1]!.querySelector<HTMLElement>('[role="checkbox"]')!.click();
      button("Import selected").click();
      await flush();
      expect(api.imported).toEqual([["BRAPI_TOKEN"]]);
      expect(container.querySelector(".keys__note")!.textContent).toBe("Imported 1 key.");
      expect(container.querySelector("[data-import]")).toBeNull();
      panel.unmount();
    });

    it("names what was refused and why, and counts the rest", async () => {
      const api = new FakeApi();
      api.state = { ...api.state, vaultUnlocked: true };
      api.scan = { supported: true, entries: [...entries, { name: "SEC_USER_AGENT", label: "US filings (SEC) · contact", providerId: "sec_edgar", keyName: "user_agent" }] };
      api.importResult = { imported: 2, failed: [{ name: "SEC_USER_AGENT", reason: "contact email is a placeholder" }] };
      const panel = mountKeysWith(container, api, { pollMs: 60_000 });
      await panel.refresh();
      importButton()!.click();
      await flush();
      button("Import selected").click();
      await flush();
      expect(api.imported[0]).toEqual(["BRAPI_TOKEN", "FRED_API_KEY", "SEC_USER_AGENT"]);
      const note = container.querySelector(".keys__note")!;
      expect(note.textContent).toBe("Imported 2 keys. Not imported: US filings (SEC) · contact (contact email is a placeholder).");
      expect(note.classList.contains("is-error")).toBe(true);
      panel.unmount();
    });

    it("leaves an already-set row unticked, labels it, and only overwrites when the owner ticks it", async () => {
      const api = new FakeApi();
      api.state = { ...api.state, vaultUnlocked: true };
      api.keys = [{ providerId: "brapi", keyName: "api_key", updatedAtUtc: "2026-12-09T00:00:00Z" }];
      api.scan = { supported: true, entries };
      api.importResult = { imported: 1, failed: [] };
      const panel = mountKeysWith(container, api, { pollMs: 60_000 });
      await panel.refresh();
      importButton()!.click();
      await flush();
      const lines = [...container.querySelectorAll<HTMLElement>("[data-import]")];
      expect(lines[0]!.textContent).toBe("BRAPI_TOKEN → Brazil equities (brapi) (replaces saved key)");
      expect(lines[0]!.querySelector('[role="checkbox"]')!.getAttribute("aria-checked")).toBe("false");
      expect(lines[1]!.querySelector('[role="checkbox"]')!.getAttribute("aria-checked")).toBe("true");
      button("Import selected").click();
      await flush();
      expect(api.imported[0]).toEqual(["FRED_API_KEY"]);
      expect(api.overwrites[0]).toEqual([]);

      // Explicitly ticking the saved row sends it in the overwrite list too.
      importButton()!.click();
      await flush();
      container.querySelectorAll<HTMLElement>("[data-import]")[0]!.querySelector<HTMLElement>('[role="checkbox"]')!.click();
      button("Import selected").click();
      await flush();
      expect(api.imported[1]).toEqual(["BRAPI_TOKEN", "FRED_API_KEY"]);
      expect(api.overwrites[1]).toEqual(["BRAPI_TOKEN"]);
      panel.unmount();
    });

    it("says so when PersonalBB holds nothing to import", async () => {
      const api = new FakeApi();
      api.state = { ...api.state, vaultUnlocked: true };
      api.scan = { supported: true, entries: [] };
      const panel = mountKeysWith(container, api, { pollMs: 60_000 });
      await panel.refresh();
      importButton()!.click();
      await flush();
      expect(container.textContent).toContain("No PersonalBB keys found.");
      expect(container.textContent).not.toContain("Import selected");
      panel.unmount();
    });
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
