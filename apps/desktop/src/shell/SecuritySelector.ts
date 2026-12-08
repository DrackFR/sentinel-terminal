// Header security selector (SPEC-0020 §4.6). At rest: a hairline box with SYMBOL, the asset class and
// a chevron; its accessible label adds the market phase (A1, P-27). Click or typing turns it into an
// input with symbol-only suggestions; Enter re-targets through the dispatcher grammar, Esc cancels.
import { suggest } from "../command-bar/search";
import { icon } from "../ui/icons";
import { openPopover, type PopoverHandle } from "../ui/popover";
import { attachTooltip } from "../ui/Tooltip";

export interface SecurityView {
  symbol: string | undefined;
  assetClass: string | undefined;
  /** Demo-only visible text override (symbol text, class text). */
  override?: { text: string; cls: string } | undefined;
  phaseLabel: string;
}

export interface SecuritySelectorOptions {
  /** Validates and applies the typed text; returns an error message or undefined. */
  commit(text: string): string | undefined;
  /** Called when editing starts or ends (the panel suspends its gestures meanwhile). */
  onEditing?(editing: boolean): void;
}

export class SecuritySelector {
  readonly el: HTMLElement;
  private readonly button: HTMLButtonElement;
  private readonly input: HTMLInputElement;
  private view: SecurityView = { symbol: undefined, assetClass: undefined, phaseLabel: "" };
  private key = "";
  private editing = false;
  private list: PopoverHandle | undefined;
  private listEl: HTMLElement | undefined;
  private selected = 0;
  private items: string[] = [];
  private readonly detachTip: () => void;

  constructor(private readonly opts: SecuritySelectorOptions) {
    this.el = document.createElement("span");
    this.el.className = "panel__sec";
    this.button = document.createElement("button");
    this.button.type = "button";
    this.button.className = "panel__sec-btn";
    this.input = document.createElement("input");
    this.input.className = "panel__sec-input";
    this.input.type = "text";
    this.input.spellcheck = false;
    this.input.autocomplete = "off";
    this.input.setAttribute("aria-label", "Security");
    this.input.hidden = true;
    this.el.append(this.button, this.input);
    this.button.addEventListener("click", (ev) => {
      ev.stopPropagation();
      this.startEdit("");
    });
    this.button.addEventListener("keydown", (ev) => {
      if (ev.key.length === 1 && !ev.ctrlKey && !ev.metaKey && !ev.altKey && /\S/.test(ev.key)) {
        ev.preventDefault();
        ev.stopPropagation();
        this.startEdit(ev.key);
      }
    });
    this.input.addEventListener("input", () => {
      this.el.classList.remove("is-invalid");
      this.refreshList();
    });
    this.input.addEventListener("keydown", (ev) => this.onKey(ev));
    this.input.addEventListener("blur", () => {
      if (this.editing) this.stopEdit();
    });
    this.input.addEventListener("mousedown", (ev) => ev.stopPropagation());
    this.detachTip = attachTooltip(this.button, () => this.label());
  }

  get isEditing(): boolean {
    return this.editing;
  }

  private label(): string {
    const v = this.view;
    if (v.symbol === undefined) return "Select a security";
    const head = v.assetClass !== undefined ? `${v.symbol} ${v.assetClass}` : v.symbol;
    return `${head} · ${v.phaseLabel}`;
  }

  update(view: SecurityView): void {
    this.view = view;
    const key = `${view.symbol ?? ""}|${view.assetClass ?? ""}|${view.override?.text ?? ""}|${view.override?.cls ?? ""}|${view.phaseLabel}`;
    if (key === this.key) return;
    this.key = key;
    const text = view.override?.text ?? view.symbol;
    const cls = view.override?.cls ?? view.assetClass;
    const kids: Node[] = [];
    if (text === undefined) {
      kids.push(document.createTextNode("Security"));
    } else {
      kids.push(document.createTextNode(text));
      if (cls !== undefined) {
        const em = document.createElement("em");
        em.textContent = cls;
        kids.push(em);
      }
    }
    kids.push(icon("chevron-down", 10));
    this.button.replaceChildren(...kids);
    this.el.classList.toggle("is-empty", text === undefined);
    this.button.setAttribute("aria-label", this.label());
  }

  startEdit(initial: string): void {
    if (this.editing) return;
    this.editing = true;
    this.opts.onEditing?.(true);
    this.button.hidden = true;
    this.input.hidden = false;
    this.el.classList.add("is-editing");
    this.input.value = initial;
    this.input.focus();
    this.refreshList();
  }

  stopEdit(): void {
    if (!this.editing) return;
    this.editing = false;
    this.list?.close();
    this.list = undefined;
    this.input.hidden = true;
    this.button.hidden = false;
    this.el.classList.remove("is-editing", "is-invalid");
    this.opts.onEditing?.(false);
  }

  private refreshList(): void {
    const text = this.input.value.trim();
    this.items =
      text === ""
        ? []
        : suggest(text, 8)
            .filter((s) => s.kind === "symbol")
            .map((s) => (s.kind === "symbol" ? s.symbol.symbol : ""))
            .slice(0, 8);
    this.selected = 0;
    if (this.items.length === 0) {
      this.list?.close();
      this.list = undefined;
      return;
    }
    if (this.listEl === undefined) {
      this.listEl = document.createElement("div");
      this.listEl.className = "panel__sec-list";
      this.listEl.setAttribute("role", "listbox");
      this.listEl.addEventListener("mousedown", (ev) => {
        const row = (ev.target as HTMLElement).closest<HTMLElement>("[data-symbol]");
        if (row !== null) {
          ev.preventDefault();
          this.input.value = row.dataset["symbol"] ?? "";
          this.submit();
        }
      });
    }
    this.renderList();
    if (this.list === undefined) {
      this.list = openPopover(this.el, this.listEl, { width: 200, autoFocus: false, onClose: () => (this.list = undefined) });
    }
  }

  private renderList(): void {
    if (this.listEl === undefined) return;
    const matches = suggest(this.input.value.trim(), 8);
    this.listEl.replaceChildren(
      ...this.items.map((sym, i) => {
        const row = document.createElement("div");
        row.className = `panel__sec-row${i === this.selected ? " is-selected" : ""}`;
        row.setAttribute("role", "option");
        row.setAttribute("aria-selected", String(i === this.selected));
        row.dataset["symbol"] = sym;
        const s = document.createElement("b");
        s.textContent = sym;
        const m = matches.find((x) => x.kind === "symbol" && x.symbol.symbol === sym);
        const meta = document.createElement("span");
        meta.textContent = m?.kind === "symbol" ? `${m.symbol.name} · ${m.symbol.assetClass} ${m.symbol.exchange}` : "";
        row.append(s, meta);
        return row;
      }),
    );
  }

  private submit(): void {
    const sel = this.items[this.selected];
    const typed = this.input.value.trim();
    const text = this.list !== undefined && sel !== undefined && !typed.includes(" ") && typed.toUpperCase() !== sel ? sel : typed;
    if (text === "") {
      this.stopEdit();
      return;
    }
    const error = this.opts.commit(text);
    if (error === undefined) {
      this.stopEdit();
    } else {
      this.el.classList.add("is-invalid");
      this.input.setAttribute("aria-invalid", "true");
    }
  }

  private onKey(ev: KeyboardEvent): void {
    if (ev.key === "Enter") {
      ev.preventDefault();
      ev.stopPropagation();
      this.submit();
    } else if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      this.stopEdit();
      this.button.focus();
    } else if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      ev.preventDefault();
      ev.stopPropagation();
      const n = this.items.length;
      if (n > 0) {
        this.selected = (this.selected + (ev.key === "ArrowDown" ? 1 : -1) + n) % n;
        this.renderList();
      }
    } else {
      // Typing stays inside the selector: global shortcuts never fire in an editable target.
      ev.stopPropagation();
    }
  }

  destroy(): void {
    this.stopEdit();
    this.detachTip();
    this.el.remove();
  }
}
