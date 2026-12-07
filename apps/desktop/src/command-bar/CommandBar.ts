// Universal Command Bar overlay (DOM). Keyboard routing is owned by the shell:
// while open, Shell forwards keydown events to `handleKey`.
import { asciiUpper, resolveCommand } from "./catalog";
import { getLogger } from "../telemetry/logger";
import { type ParsedCommand, parseCommandInput } from "./parser";
import { analyzeInput, suggest, type Suggestion } from "./search";

const log = getLogger("command-bar");

export interface CommandBarOptions {
  /** Executes a command line. Returns an error string on failure, otherwise undefined. */
  execute(input: string): string | undefined;
}

export const GRAMMAR_HINT = "<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]  |  .CMD  |  ? / ask AI";

export class CommandBar {
  readonly element: HTMLElement;
  private readonly input: HTMLInputElement;
  private readonly list: HTMLUListElement;
  private readonly hint: HTMLElement;
  private opened = false;
  private suggestions: Suggestion[] = [];
  private selected = 0;

  constructor(host: HTMLElement, private readonly opts: CommandBarOptions) {
    this.element = document.createElement("div");
    this.element.className = "command-bar";
    this.element.hidden = true;
    this.element.setAttribute("role", "dialog");
    this.element.setAttribute("aria-label", "Command bar");

    this.input = document.createElement("input");
    this.input.className = "command-bar__input mono";
    this.input.type = "text";
    this.input.spellcheck = false;
    this.input.autocomplete = "off";
    this.input.setAttribute("aria-label", "Command");
    this.input.setAttribute("role", "combobox");
    this.input.setAttribute("aria-expanded", "true");
    this.input.placeholder = "Type a command or symbol";

    this.list = document.createElement("ul");
    this.list.className = "command-bar__list";
    this.list.setAttribute("role", "listbox");

    this.hint = document.createElement("div");
    this.hint.className = "command-bar__hint mono";

    this.element.append(this.input, this.list, this.hint);
    host.append(this.element);
    this.input.addEventListener("input", () => this.refresh());
    this.list.addEventListener("mousedown", (ev) => {
      const li = (ev.target as HTMLElement).closest("li");
      const idx = li === null ? -1 : Number(li.dataset["index"]);
      if (idx >= 0) {
        ev.preventDefault();
        this.selected = idx;
        this.autocomplete();
        this.input.focus();
      }
    });
  }

  get isOpen(): boolean {
    return this.opened;
  }

  get value(): string {
    return this.input.value;
  }

  get currentSuggestions(): readonly Suggestion[] {
    return this.suggestions;
  }

  get selectedIndex(): number {
    return this.selected;
  }

  open(): void {
    if (this.opened) {
      this.input.focus();
      return;
    }
    this.opened = true;
    this.element.hidden = false;
    this.input.value = "";
    this.refresh();
    this.input.focus();
  }

  close(): void {
    if (!this.opened) {
      return;
    }
    this.opened = false;
    this.element.hidden = true;
    this.input.value = "";
  }

  setValue(text: string): void {
    this.input.value = text;
    this.refresh();
  }

  refresh(): void {
    this.suggestions = suggest(this.input.value);
    this.selected = 0;
    this.renderList();
    this.renderHint();
  }

  /** Returns true when the key was consumed. */
  handleKey(ev: KeyboardEvent): boolean {
    switch (ev.key) {
      case "Escape":
        this.close();
        return true;
      case "ArrowDown":
        this.move(1);
        return true;
      case "ArrowUp":
        this.move(-1);
        return true;
      case "Tab":
        this.autocomplete();
        return true;
      case "Enter":
        this.submit();
        return true;
      default:
        return false;
    }
  }

  private move(delta: number): void {
    const n = this.suggestions.length;
    if (n === 0) {
      return;
    }
    this.selected = (this.selected + delta + n) % n;
    this.renderList();
  }

  /** Text produced by applying `s` to the current input (Tab completion). */
  completionFor(s: Suggestion): string {
    const text = this.input.value;
    if (s.kind === "symbol") {
      return `${s.symbol.symbol} `;
    }
    const ctx = analyzeInput(text);
    if (ctx.segment !== "command") {
      // The parser already committed a command (or the text is free-form): accepting must
      // never change the parse, so there is nothing to complete.
      return text;
    }
    // A2: when the user typed exactly an alias of the accepted command, keep that alias
    // (GIP5 stays GIP5) so `invokedCode` survives completion.
    const typed = ctx.commandQuery;
    const word = typed !== "" && resolveCommand(typed) === s.command ? asciiUpper(typed) : s.command.code;
    if (ctx.firstToken) {
      return `${word} `;
    }
    if (ctx.commandQuery === "") {
      const base = text.trimEnd();
      return `${base} ${word}`;
    }
    const last = /\S+$/.exec(text)?.[0] ?? "";
    return `${text.slice(0, text.length - last.length)}${word}`;
  }

  private autocomplete(): void {
    // Same precedence as the parser: once the parser already resolves a command and the
    // user moved on (trailing space), the command is committed; never append another.
    // (`BTC PERP ` is the PERP alias of HYPE, not class PERP awaiting a command.) The
    // suggestion list is empty in that state too, since search.ts derives the segment from
    // the parser's command position.
    if (/[ \t\n\f\r]$/.test(this.input.value) && parseCommandInput(this.input.value).ok) {
      return;
    }
    const s = this.suggestions[this.selected];
    if (s === undefined) {
      return;
    }
    this.input.value = this.completionFor(s);
    this.refresh();
  }

  private submit(): void {
    let text = this.input.value;
    if (!parseCommandInput(text).ok) {
      this.autocomplete();
      text = this.input.value;
    }
    const error = this.opts.execute(text);
    if (error === undefined) {
      this.close();
    } else {
      // Never log raw command text or parser messages (they may echo user input); log a kind only.
      const parsed = parseCommandInput(text);
      log.debug("command rejected", { code: parsed.ok ? "rejected_by_shell" : parsed.code });
      this.hint.textContent = error;
      this.hint.dataset["state"] = "error";
    }
  }

  private renderList(): void {
    const frag = document.createDocumentFragment();
    this.suggestions.forEach((s, i) => {
      const li = document.createElement("li");
      li.className = "command-bar__item";
      li.setAttribute("role", "option");
      li.dataset["index"] = String(i);
      li.setAttribute("aria-selected", i === this.selected ? "true" : "false");
      const code = document.createElement("span");
      code.className = "command-bar__code mono";
      const label = document.createElement("span");
      label.className = "command-bar__label";
      const meta = document.createElement("span");
      meta.className = "command-bar__meta mono";
      if (s.kind === "command") {
        li.dataset["kind"] = "command";
        li.dataset["code"] = s.command.code;
        code.textContent = s.command.code;
        label.textContent = s.command.title;
        const alias = s.command.aliases.length > 0 ? `${s.command.aliases.join(",")} | ` : "";
        meta.textContent = `${alias}${s.command.domain}`;
      } else {
        li.dataset["kind"] = "symbol";
        li.dataset["code"] = s.symbol.symbol;
        code.textContent = s.symbol.symbol;
        label.textContent = s.symbol.name;
        meta.textContent = `${s.symbol.assetClass} ${s.symbol.exchange}`;
      }
      li.append(code, label, meta);
      frag.append(li);
    });
    this.list.replaceChildren(frag);
  }

  private renderHint(): void {
    const text = this.input.value.trim();
    if (text === "") {
      this.hint.textContent = GRAMMAR_HINT;
      this.hint.dataset["state"] = "idle";
      return;
    }
    const parsed = parseCommandInput(text);
    if (parsed.ok) {
      this.hint.textContent = `Enter: open ${describe(parsed.value)}`;
      this.hint.dataset["state"] = "ok";
    } else {
      this.hint.textContent = `${parsed.error}   (Tab: complete)`;
      this.hint.dataset["state"] = "pending";
    }
  }
}

function describe(p: ParsedCommand): string {
  switch (p.kind) {
    case "security":
      return `${p.command.code} for ${p.symbol}${p.assetClass !== undefined ? ` (${p.assetClass})` : ""}`;
    case "global":
      return p.command.code;
    case "dot":
      return `.${p.name}`;
    case "copilot":
      return `AI copilot (${p.prefix})`;
  }
}
