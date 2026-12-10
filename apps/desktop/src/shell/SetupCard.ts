// First-run setup (live QA pass A, owner report "nothing loads"): on the start page, while the vault
// is locked or holds no key, one card gathers what a new user needs: unlock (or create) the vault,
// import the keys PersonalBB already saved, open KEYS, and open a starter screen. Personal-use
// sources are on by default (owner decision 2026-12-10), so prices load without any key.
// No secret is logged or kept: the passphrase input is cleared right after the call (S5).
import type { HostApi } from "../ipc/host";
import { ipcErrorCode } from "../ipc/host";
import { Button, Statement, TextInput } from "../ui";

export const SETUP_DISMISS_KEY = "sentinel.setup.dismissed";
/** The starter screen opened by "Open starter screen". */
export const STARTER_LINES: readonly string[] = ["WEI", "TOP", "PETR4 B3 G", "QM"];

export interface SetupCardEnv {
  readonly host: HostApi;
  execute(line: string): string | undefined;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

function dismissed(): boolean {
  try {
    return localStorage.getItem(SETUP_DISMISS_KEY) === "1";
  } catch {
    return false;
  }
}

export class SetupCard {
  readonly el: HTMLElement;
  private readonly parts: { destroy(): void }[] = [];
  private readonly vaultRow: HTMLElement;
  private readonly importRow: HTMLElement;
  private readonly msg: HTMLElement;
  private unlocked = false;
  private keys = 0;
  private gone = false;

  constructor(private readonly env: SetupCardEnv) {
    this.el = el("section", "nt-setup");
    this.el.hidden = true;
    this.el.setAttribute("aria-label", "Set up your data");
    const head = el("div", "nt-setup__head");
    const st = Statement({
      lead: "Set up your data.",
      rest: "Prices, indices and news load now from personal-use sources. Unlock your vault to add API keys for more markets, filings and macro data.",
      size: "sm",
    });
    this.parts.push(st);
    const close = Button({ label: "Not now", variant: "ghost", size: "sm", onClick: () => this.dismiss() });
    this.parts.push(close);
    head.append(st.el, close.el);
    this.vaultRow = el("div", "nt-setup__row");
    this.importRow = el("div", "nt-setup__row");
    const keysRow = el("div", "nt-setup__row");
    const keysBtn = Button({ label: "Open KEYS", icon: "lock", variant: "ghost", size: "sm", onClick: () => void this.env.execute("KEYS") });
    const starter = Button({ label: "Open starter screen", icon: "layout", variant: "glass", size: "sm", onClick: () => this.openStarter() });
    this.parts.push(keysBtn, starter);
    keysRow.append(el("span", "nt-setup__step", "3"), el("span", "nt-setup__text", "Review every provider key, or start with WEI, TOP, PETR4 G and QM."), keysBtn.el, starter.el);
    this.msg = el("div", "nt-setup__msg");
    this.msg.setAttribute("role", "status");
    this.el.append(head, this.vaultRow, this.importRow, keysRow, this.msg);
    void this.refresh();
  }

  private say(text: string, tone?: "warn" | "ok"): void {
    this.msg.textContent = text;
    if (tone !== undefined) this.msg.dataset["tone"] = tone;
    else delete this.msg.dataset["tone"];
  }

  private dismiss(): void {
    try {
      localStorage.setItem(SETUP_DISMISS_KEY, "1");
    } catch {
      /* private mode: hidden for this session only */
    }
    this.el.hidden = true;
  }

  private openStarter(): void {
    for (const line of STARTER_LINES) this.env.execute(line);
  }

  async refresh(): Promise<void> {
    if (dismissed()) {
      this.el.hidden = true;
      return;
    }
    try {
      const s = await this.env.host.status();
      this.unlocked = s.vaultUnlocked;
      this.keys = this.unlocked ? (await this.env.host.listKeys()).length : 0;
    } catch {
      this.unlocked = false;
      this.keys = 0;
    }
    if (this.gone) return;
    this.el.hidden = this.unlocked && this.keys > 0;
    this.renderVault();
    this.renderImport();
  }

  private renderVault(): void {
    const step = el("span", "nt-setup__step", "1");
    if (this.unlocked) {
      this.vaultRow.replaceChildren(step, el("span", "nt-setup__text is-done", "Vault unlocked."));
      return;
    }
    const pass = TextInput({ value: "", placeholder: "Vault passphrase", size: "sm", onCommit: () => void go() });
    pass.input.type = "password";
    pass.input.addEventListener("keydown", (ev) => ev.stopPropagation());
    const btn = Button({ label: "Unlock or create vault", variant: "accent", size: "sm", onClick: () => void go() });
    this.parts.push(pass, btn);
    const go = async (): Promise<void> => {
      const p = pass.input.value;
      if (p === "") return this.say("Type a passphrase first. A new vault is created with it.", "warn");
      btn.update({ disabled: true });
      try {
        await this.env.host.unlockVault(p);
        this.say("Vault unlocked.", "ok");
      } catch (e) {
        this.say(ipcErrorCode(e) === "vault_locked" || ipcErrorCode(e) === "VAULT_LOCKED" ? "Wrong passphrase." : `Could not unlock the vault (${ipcErrorCode(e)}).`, "warn");
      } finally {
        pass.input.value = "";
        btn.update({ disabled: false });
      }
      await this.refresh();
    };
    this.vaultRow.replaceChildren(step, el("span", "nt-setup__text", "Unlock your vault (a new one is created on first use)."), pass.el, btn.el);
  }

  private renderImport(): void {
    const step = el("span", "nt-setup__step", "2");
    const btn = Button({
      label: "Import from PersonalBB",
      icon: "folder",
      variant: "ghost",
      size: "sm",
      disabled: !this.unlocked,
      ...(this.unlocked ? {} : { title: "Unlock the vault first" }),
      onClick: () => void this.importKeys(),
    });
    this.parts.push(btn);
    const text = this.keys > 0 ? `${this.keys} ${this.keys === 1 ? "key" : "keys"} saved.` : "Copy the API keys PersonalBB saved on this computer.";
    this.importRow.replaceChildren(step, el("span", "nt-setup__text", text), btn.el);
  }

  private async importKeys(): Promise<void> {
    try {
      const scan = await this.env.host.personalbbScan();
      if (!scan.supported) return this.say("PersonalBB import works on Windows only.", "warn");
      if (scan.entries.length === 0) return this.say("No PersonalBB keys found on this computer.", "warn");
      const r = await this.env.host.personalbbImport(
        scan.entries.map((e) => e.name),
        [],
      );
      this.say(r.failed.length === 0 ? `Imported ${r.imported} ${r.imported === 1 ? "key" : "keys"}.` : `Imported ${r.imported}; ${r.failed.length} failed (${r.failed.map((f) => f.name).join(", ")}).`, r.failed.length === 0 ? "ok" : "warn");
    } catch (e) {
      this.say(`Import failed (${ipcErrorCode(e)}).`, "warn");
    }
    await this.refresh();
  }

  destroy(): void {
    this.gone = true;
    for (const p of this.parts) p.destroy();
    this.el.remove();
  }
}
