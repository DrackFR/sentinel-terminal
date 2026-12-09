// KEYS panel (SPEC-0006 A4, minimal v0.1 surface; cross-spec need X-06-A4-1). Host status and vault
// state, a passphrase field that unlocks (or creates) the vault, and one row per v0.1 provider with
// "key set / not set" from metadata only, a write-only key field and a delete action. Vertical
// slice 2 adds the SEC contact row (`sec_edgar` / `user_agent`): the "<app name> <email>" User-Agent
// SEC requires, stored and handled exactly like an API key (Rule S5). Vertical slice 3 adds the US
// macro row (`fred_alfred` / `api_key`).
//
// Rule S5: a passphrase or key is read from its input only at submit, passed straight to the host
// bridge, and the input is cleared right after (success or failure). It is never stored in panel
// state, never logged, never sent to telemetry and never rendered back. Errors show a stable code
// mapping, never the value.
import { Button, Checkbox, Chip, Statement, TextInput } from "../../ui";
import { h } from "../../ui/types";
import { getLogger } from "../../telemetry/logger";
import type { HostApi, HostStatusDto, PersonalBbEntryDto, SecretMetadataDto } from "../../ipc/host";
import { ipcErrorCode } from "../../ipc/host";
import "./keys.css";

const log = getLogger("widgets.keys");

export const KEY_NAME = "api_key";

/** One vault entry row: wire id (host vault namespace), key name and labels. A label names the
 *  market and the vendor whose key goes there; BYOK key settings are exempt from the no-brand-name
 *  rule, which is about third-party terminal trade dress (owner ruling, SPEC-0006 A4-Q1). */
export interface KeyProvider {
  readonly id: string;
  readonly label: string;
  readonly keyName: string;
  /** Field label (also its accessible name) and placeholder. */
  readonly fieldLabel: string;
  readonly placeholder: string;
  /** State text when stored. */
  readonly setText: string;
}

/** v0.1 rows. The SEC contact has no default: without it, US filings answer MISSING_CREDENTIAL. */
export const KEY_PROVIDERS: readonly KeyProvider[] = [
  { id: "brapi", label: "Brazil equities (brapi)", keyName: KEY_NAME, fieldLabel: "Brazil equities (brapi) API key", placeholder: "Enter key", setText: "Key set" },
  { id: "tiingo", label: "US equities (Tiingo)", keyName: KEY_NAME, fieldLabel: "US equities (Tiingo) API key", placeholder: "Enter key", setText: "Key set" },
  // Vertical slice 3: US macro series and release dates (FRED / ALFRED), the owner's own key.
  { id: "fred_alfred", label: "US macro (FRED)", keyName: KEY_NAME, fieldLabel: "US macro (FRED) API key", placeholder: "Enter key", setText: "Key set" },
  {
    id: "sec_edgar",
    label: "US filings (SEC) · contact",
    keyName: "user_agent",
    fieldLabel: "US filings (SEC) contact",
    placeholder: "App name and email",
    setText: "Contact set",
  },
];
const POLL_MS = 2_000;

export function errorText(code: string): string {
  switch (code) {
    case "vault_locked":
      return "Vault locked or wrong passphrase.";
    case "invalid_argument":
      return "The value was refused.";
    case "HOST_UNAVAILABLE":
    case "HOST_RESTARTED":
      return "Data host offline.";
    case "TIMEOUT":
      return "The data host did not answer in time.";
    default:
      return `Request failed (${code}).`;
  }
}

/** The host's reason when it refused a credential (`credential_rejected`), else null. */
export function rejectedReason(err: unknown): string | null {
  if (typeof err !== "object" || err === null) return null;
  const e = err as { kind?: unknown; detail?: { reason?: unknown } };
  if (e.kind !== "credential_rejected") return null;
  return typeof e.detail?.reason === "string" && e.detail.reason !== "" ? e.detail.reason : "it is not valid";
}

function stateTone(s: HostStatusDto["state"]): "accent" | "warn" | "neutral" {
  return s === "ready" ? "accent" : s === "faulted" || s === "disabled" ? "warn" : "neutral";
}

export interface KeysPanel {
  refresh(): Promise<void>;
  unmount(): void;
  setVisible(visible: boolean): void;
}

export function mountKeysWith(container: HTMLElement, api: HostApi, opts: { pollMs?: number } = {}): KeysPanel {
  const root = h("div", "keys");
  container.append(root);
  let disposed = false;
  let visible = true;
  let status: HostStatusDto | null = null;
  let keys: readonly SecretMetadataDto[] = [];
  let busy = false;
  // "Import from PersonalBB": null until the first scan; false hides the whole section (not Windows).
  let importSupported: boolean | null = null;
  let importEntries: readonly PersonalBbEntryDto[] = [];
  let importOpen = false;
  const importTicked = new Set<string>();

  /** Whether KEYS already holds a key for the Sentinel row this PersonalBB entry would fill. */
  const isSetKey = (e: PersonalBbEntryDto): boolean => keys.some((k) => k.providerId === e.providerId && k.keyName === e.keyName);

  // ---- host + vault ----
  const hostSec = h("section", "keys__section");
  const hostRow = h("div", "keys__row");
  const hostChip = Chip({ text: "Host", kind: "status", tone: "neutral" });
  const hostReason = h("span", "keys__meta");
  const retry = Button({ label: "Retry", variant: "outline", size: "sm", onClick: () => void run(() => api.restart()) });
  hostRow.append(h("span", "keys__name", "Data host"), hostChip.el, hostReason, retry.el);
  const vaultRow = h("div", "keys__row");
  const vaultChip = Chip({ text: "Locked", kind: "status", tone: "warn" });
  const pass = TextInput({ value: "", size: "sm", label: "Vault passphrase", placeholder: "Passphrase" });
  pass.input.type = "password";
  pass.el.classList.add("keys__field");
  const unlock = Button({ label: "Unlock", variant: "accent", size: "sm", onClick: () => void submitPassphrase() });
  const lock = Button({ label: "Lock", variant: "outline", size: "sm", onClick: () => void run(() => api.lockVault()) });
  pass.update({ onCommit: () => void submitPassphrase() });
  vaultRow.append(h("span", "keys__name", "Vault"), vaultChip.el, pass.el, unlock.el, lock.el);
  const vaultHint = Statement({ lead: "Vault locked.", rest: "Enter the passphrase to unlock it; the first one creates it.", size: "sm" });
  hostSec.append(h("div", "keys__label", "Host and vault"), hostRow, vaultRow, vaultHint.el);

  // ---- providers ----
  const provSec = h("section", "keys__section");
  provSec.append(h("div", "keys__label", "API keys"));
  const rows = KEY_PROVIDERS.map((p) => {
    const row = h("div", "keys__row");
    row.dataset["provider"] = p.id;
    const state = h("span", "keys__meta", "Not set");
    const field = TextInput({ value: "", size: "sm", label: p.fieldLabel, placeholder: p.placeholder });
    field.input.type = "password";
    field.input.autocomplete = "off";
    field.el.classList.add("keys__field");
    const save = Button({ label: "Save", variant: "accent", size: "sm", onClick: () => void submitKey(p, field) });
    field.update({ onCommit: () => void submitKey(p, field) });
    const del = Button({ label: "Delete", variant: "ghost", size: "sm", onClick: () => void run(() => api.deleteKey(p.id, p.keyName)) });
    row.append(h("span", "keys__name", p.label), state, field.el, save.el, del.el);
    provSec.append(row);
    return { provider: p, state, field, save, del };
  });

  // ---- import from PersonalBB (names only; values go Credential Manager -> Rust -> vault) ----
  const impSec = h("section", "keys__section");
  impSec.hidden = true;
  const impRow = h("div", "keys__row");
  const impOpen = Button({ label: "Import from PersonalBB", variant: "outline", size: "sm", onClick: () => void openImport() });
  impRow.append(h("span", "keys__name", "PersonalBB"), impOpen.el);
  const impList = h("div", "keys__import");
  impList.hidden = true;
  impSec.append(h("div", "keys__label", "Import"), impRow, impList);

  const note = h("div", "keys__note");
  root.append(hostSec, provSec, impSec, note);

  const setNote = (text: string, error: boolean): void => {
    note.textContent = text;
    note.classList.toggle("is-error", error);
  };

  const renderImport = (unlocked: boolean): void => {
    impSec.hidden = !(unlocked && importSupported === true);
    impOpen.update({ disabled: busy });
    impList.hidden = !importOpen;
    if (!importOpen) {
      impList.replaceChildren();
      return;
    }
    const rowsEl: HTMLElement[] = [];
    if (importEntries.length === 0) {
      rowsEl.push(h("div", "keys__meta", "No PersonalBB keys found."));
    }
    for (const e of importEntries) {
      const line = h("div", "keys__row");
      line.dataset["import"] = e.name;
      const cb = Checkbox({
        checked: importTicked.has(e.name),
        label: isSetKey(e) ? `${e.name} → ${e.label} (replaces saved key)` : `${e.name} → ${e.label}`,
        onChange: (on) => {
          if (on) importTicked.add(e.name);
          else importTicked.delete(e.name);
          renderImport(unlocked);
        },
      });
      line.append(cb.el);
      rowsEl.push(line);
    }
    const actions = h("div", "keys__row");
    if (importEntries.length > 0) {
      actions.append(
        Button({ label: "Import selected", variant: "accent", size: "sm", disabled: busy || importTicked.size === 0, onClick: () => void runImport() }).el,
      );
    }
    actions.append(Button({ label: "Close", variant: "ghost", size: "sm", onClick: () => { importOpen = false; render(); } }).el);
    impList.replaceChildren(...rowsEl, actions);
  };

  const render = (): void => {
    const s = status;
    const ready = s?.state === "ready";
    const unlocked = ready && s.vaultUnlocked;
    hostChip.update({ text: s === null ? "Unknown" : s.state, tone: s === null ? "neutral" : stateTone(s.state) });
    hostReason.textContent = s?.reason ?? "";
    retry.el.hidden = s?.state !== "faulted";
    vaultChip.update({ text: unlocked ? "Unlocked" : "Locked", tone: unlocked ? "accent" : "warn" });
    pass.el.hidden = unlocked;
    unlock.el.hidden = unlocked;
    lock.el.hidden = !unlocked;
    unlock.update({ disabled: busy || !ready });
    lock.update({ disabled: busy });
    vaultHint.el.hidden = unlocked || !ready;
    for (const r of rows) {
      const set = keys.some((k) => k.providerId === r.provider.id && k.keyName === r.provider.keyName);
      r.state.textContent = !unlocked ? "Vault locked" : set ? r.provider.setText : "Not set";
      r.save.update({ label: set ? "Replace" : "Save", disabled: busy || !unlocked });
      r.del.update({ disabled: busy || !unlocked });
      r.del.el.hidden = !set;
      r.field.input.disabled = !unlocked;
    }
    renderImport(unlocked);
  };

  const refresh = async (): Promise<void> => {
    try {
      status = await api.status();
    } catch (err) {
      status = null;
      log.warn("keys host status unavailable", { code: ipcErrorCode(err) });
    }
    if (status?.state === "ready" && status.vaultUnlocked) {
      try {
        keys = await api.listKeys();
      } catch (err) {
        keys = [];
        log.warn("keys metadata unavailable", { code: ipcErrorCode(err) });
      }
    } else keys = [];
    if (status?.state === "ready" && status.vaultUnlocked && importSupported === null) {
      try {
        const scan = await api.personalbbScan();
        importSupported = scan.supported;
        importEntries = scan.entries;
      } catch (err) {
        log.warn("personalbb scan unavailable", { code: ipcErrorCode(err) });
      }
    }
    if (!disposed) render();
  };

  /** Runs one host action; the note shows a stable message, never an argument. */
  async function run(action: () => Promise<void>, ok?: string): Promise<boolean> {
    if (busy || disposed) return false;
    busy = true;
    render();
    let success = false;
    try {
      await action();
      success = true;
      setNote(ok ?? "", false);
    } catch (err) {
      const code = ipcErrorCode(err);
      log.warn("keys action failed", { code });
      const reason = rejectedReason(err);
      setNote(reason === null ? errorText(code) : `Contact not saved: ${reason}.`, true);
    } finally {
      busy = false;
    }
    await refresh();
    return success;
  }

  /** Reads the field once, clears it before the call resolves, and passes the value straight on. */
  const takeValue = (field: { input: HTMLInputElement; update(p: { value: string }): void }): string => {
    const value = field.input.value;
    field.input.value = "";
    field.update({ value: "" });
    return value;
  };

  async function submitPassphrase(): Promise<void> {
    if (busy) return;
    const value = takeValue(pass);
    if (value === "") return;
    await run(() => api.unlockVault(value), "Vault unlocked.");
  }

  async function submitKey(provider: KeyProvider, field: { input: HTMLInputElement; update(p: { value: string }): void }): Promise<void> {
    if (busy) return;
    const value = takeValue(field);
    if (value.trim() === "") return;
    await run(() => api.putKey(provider.id, provider.keyName, value), provider.keyName === KEY_NAME ? "Key saved." : "Contact saved.");
  }

  /** Rescans PersonalBB (names only) and opens the tick list, everything ticked. */
  async function openImport(): Promise<void> {
    if (busy) return;
    const ok = await run(async () => {
      const scan = await api.personalbbScan();
      importSupported = scan.supported;
      importEntries = scan.entries;
      importTicked.clear();
      // A row whose Sentinel key is already set starts unticked: ticking it is an explicit
      // replacement, never a silent one.
      for (const e of scan.entries) if (!isSetKey(e)) importTicked.add(e.name);
      importOpen = scan.supported;
    });
    if (ok && !disposed) setNote("", false);
  }

  /** Imports the ticked names inside Rust; the note reports the count and any refusals. */
  async function runImport(): Promise<void> {
    if (busy || importTicked.size === 0) return;
    const names = importEntries.filter((e) => importTicked.has(e.name)).map((e) => e.name);
    const overwrite = importEntries.filter((e) => importTicked.has(e.name) && isSetKey(e)).map((e) => e.name);
    let imported = 0;
    let failed: { name: string; reason: string }[] = [];
    const ok = await run(async () => {
      const res = await api.personalbbImport(names, overwrite);
      imported = res.imported;
      failed = res.failed;
    });
    if (!ok || disposed) return;
    importOpen = false;
    const label = (name: string): string => importEntries.find((e) => e.name === name)?.label ?? name;
    const skipped = failed.length === 0 ? "" : ` Not imported: ${failed.map((f) => `${label(f.name)} (${f.reason})`).join(", ")}.`;
    setNote(`Imported ${imported} ${imported === 1 ? "key" : "keys"}.${skipped}`, failed.length > 0);
    render();
  }

  render();
  const ready = refresh();
  const timer = setInterval(() => {
    if (visible && !busy && !disposed) void refresh();
  }, opts.pollMs ?? POLL_MS);

  return {
    refresh: async () => {
      await ready;
      await refresh();
    },
    unmount() {
      disposed = true;
      clearInterval(timer);
      takeValue(pass);
      for (const r of rows) takeValue(r.field);
      root.remove();
    },
    setVisible(next) {
      visible = next;
      if (next) void refresh();
    },
  };
}
