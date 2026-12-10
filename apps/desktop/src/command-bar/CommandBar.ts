// Universal Command Bar overlay (DOM; SPEC-0020 §4.10 restyle). Keyboard routing is owned by the
// shell: while open, Shell forwards keydown events to `handleKey`. The logic (refresh, move,
// completionFor, autocomplete, submit) is unchanged except for the A1 recency input and the
// "Did you mean" offer; telemetry never carries raw command text (S5).
import { asciiUpper, resolveCommand } from "./catalog";
import { getLogger } from "../telemetry/logger";
import { Button } from "../ui/Button";
import { renderTags } from "../ui/Tag";
import { type ParsedCommand, parseCommandInput } from "./parser";
import { type MatchTier, analyzeInput, didYouMean, rankCommands, suggest, type Suggestion } from "./search";
import { commandTags } from "./tags";

const log = getLogger("command-bar");

export type ExecuteTarget = "current" | "new-tab";

export interface CommandBarOptions {
  /** Executes a command line. Returns an error string on failure, otherwise undefined. */
  execute(input: string, opts?: { target: ExecuteTarget }): string | undefined;
  /** A1: recency source (newest first). */
  recentLines?: () => readonly string[];
}

export const GRAMMAR_HINT = "<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]  |  .CMD  |  ? / ask AI";
export const KEYS_HINT = "Enter open · Shift+Enter new tab · Tab complete · Esc close";
export const PALETTE_WIDTH_PX = 640;
export const OFFER_TIMEOUT_MS = 8000;
export const OFFER_BLUR_GRACE_MS = 150;
/** A1 tiers that only guess at a misspelling; Enter leaves them to the "Did you mean" offer. */
const FUZZY_TIERS: ReadonlySet<MatchTier> = new Set<MatchTier>(["typo", "letters", "title-letters"]);

export class CommandBar {
  readonly element: HTMLElement;
  private readonly input: HTMLInputElement;
  private readonly count: HTMLElement;
  /** v2: the typed line as colour-coded tags (ticker, country, asset class, function). */
  private readonly tags: HTMLElement;
  private readonly list: HTMLUListElement;
  private readonly hint: HTMLElement;
  private readonly offerBox: HTMLElement;
  private opened = false;
  private suggestions: Suggestion[] = [];
  private selected = 0;
  /** The user moved the selection with the arrow keys since the last refresh (explicit choice). */
  private selectionMoved = false;
  private target: ExecuteTarget = "current";
  private anchor: HTMLElement | undefined;
  private offer: { line: string; button: ReturnType<typeof Button>; timer: ReturnType<typeof setTimeout> } | undefined;
  private pointerOverOffer = false;
  private blurTimer: ReturnType<typeof setTimeout> | undefined;
  private readonly onOutside = (ev: MouseEvent): void => {
    const t = ev.target;
    if (t instanceof Node && !this.element.contains(t) && (this.anchor === undefined || !this.anchor.contains(t))) this.close();
  };

  constructor(host: HTMLElement, private readonly opts: CommandBarOptions) {
    this.element = document.createElement("div");
    this.element.className = "command-bar";
    this.element.hidden = true;
    this.element.setAttribute("role", "dialog");
    this.element.setAttribute("aria-label", "Command bar");

    const head = document.createElement("div");
    head.className = "command-bar__head";
    this.input = document.createElement("input");
    this.input.className = "command-bar__input";
    this.input.type = "text";
    this.input.spellcheck = false;
    this.input.autocomplete = "off";
    this.input.setAttribute("aria-label", "Command");
    this.input.setAttribute("role", "combobox");
    this.input.setAttribute("aria-expanded", "true");
    this.input.placeholder = "Type a command or symbol";
    this.count = document.createElement("span");
    this.count.className = "command-bar__count";
    this.tags = document.createElement("div");
    this.tags.className = "command-bar__tags ui-tags";
    this.tags.setAttribute("aria-hidden", "true");
    this.tags.hidden = true;
    head.append(this.input, this.count);

    this.list = document.createElement("ul");
    this.list.className = "command-bar__list";
    this.list.setAttribute("role", "listbox");

    const foot = document.createElement("div");
    foot.className = "command-bar__foot";
    this.hint = document.createElement("div");
    this.hint.className = "command-bar__hint";
    this.offerBox = document.createElement("div");
    this.offerBox.className = "command-bar__offer";
    this.offerBox.hidden = true;
    this.offerBox.addEventListener("pointerenter", () => (this.pointerOverOffer = true));
    this.offerBox.addEventListener("pointerleave", () => (this.pointerOverOffer = false));
    const keys = document.createElement("div");
    keys.className = "command-bar__keys";
    keys.textContent = KEYS_HINT;
    foot.append(this.hint, this.offerBox, keys);

    this.element.append(head, this.tags, this.list, foot);
    host.append(this.element);
    this.input.addEventListener("input", () => {
      this.clearOffer(false);
      this.refresh();
    });
    this.input.addEventListener("blur", () => {
      if (this.offer === undefined) return;
      if (this.blurTimer !== undefined) clearTimeout(this.blurTimer);
      this.blurTimer = setTimeout(() => {
        this.blurTimer = undefined;
        if (!this.pointerOverOffer) this.clearOffer(false);
      }, OFFER_BLUR_GRACE_MS);
    });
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

  /** The corrected line currently offered ("Did you mean"), if any. */
  get offeredLine(): string | undefined {
    return this.offer?.line;
  }

  open(opts: { anchor?: HTMLElement; initial?: string; target?: ExecuteTarget } = {}): void {
    this.target = opts.target ?? "current";
    if (opts.anchor !== undefined) this.anchor = opts.anchor;
    if (this.opened) {
      if (opts.initial !== undefined) this.setValue(opts.initial);
      this.place();
      this.input.focus();
      return;
    }
    this.opened = true;
    this.element.hidden = false;
    this.input.value = opts.initial ?? "";
    this.refresh();
    this.place();
    this.input.focus();
    document.addEventListener("mousedown", this.onOutside, true);
  }

  close(): void {
    if (!this.opened) {
      return;
    }
    this.opened = false;
    this.element.hidden = true;
    this.input.value = "";
    this.clearOffer(false);
    this.anchor = undefined;
    document.removeEventListener("mousedown", this.onOutside, true);
  }

  /** Anchors the palette under its anchor (titlebar command line or New-tab launcher). */
  private place(): void {
    const a = this.anchor;
    const s = this.element.style;
    const vw = globalThis.innerWidth || PALETTE_WIDTH_PX;
    if (a === undefined) {
      s.setProperty("left", `${Math.max(4, Math.round((vw - PALETTE_WIDTH_PX) / 2))}px`);
      s.setProperty("top", "30px");
      return;
    }
    const r = a.getBoundingClientRect();
    const wide = r.width >= PALETTE_WIDTH_PX;
    const left = wide ? r.left : r.left + r.width / 2 - PALETTE_WIDTH_PX / 2;
    s.setProperty("left", `${Math.round(Math.min(Math.max(4, left), Math.max(4, vw - PALETTE_WIDTH_PX - 4)))}px`);
    s.setProperty("top", `${Math.round(r.bottom + 2)}px`);
  }

  setValue(text: string): void {
    this.input.value = text;
    this.refresh();
  }

  refresh(): void {
    const recent = this.opts.recentLines?.();
    this.suggestions = recent === undefined ? suggest(this.input.value) : suggest(this.input.value, 12, { recentLines: recent });
    this.selected = 0;
    this.selectionMoved = false;
    renderTags(this.tags, commandTags(this.input.value), "lg");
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
        if (ev.altKey) {
          if (this.offer === undefined) return false;
          this.acceptOffer();
          return true;
        }
        this.submit(ev.shiftKey ? "new-tab" : this.target);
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
    this.selectionMoved = true;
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

  /**
   * Enter applies the selected suggestion (SPEC-0005 behavior) for the exact, prefix, alias,
   * keyword, word and title tiers (`fomc` opens MECO). A fuzzy-tier match (A1 `typo`, `letters`,
   * `title-letters`) is never applied silently: the line fails and "Did you mean" proposes the fix.
   * A suggestion the user explicitly selected with the arrow keys is not silent, so it applies.
   */
  private completesOnEnter(): boolean {
    const s = this.suggestions[this.selected];
    if (s === undefined || s.kind !== "command" || this.selectionMoved) return true;
    const q = analyzeInput(this.input.value).commandQuery;
    if (q.trim() === "") return true;
    const tier = rankCommands(q, [s.command])[0]?.tier;
    return tier === undefined || !FUZZY_TIERS.has(tier);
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

  private submit(target: ExecuteTarget): void {
    let text = this.input.value;
    if (!parseCommandInput(text).ok && this.completesOnEnter()) {
      this.autocomplete();
      text = this.input.value;
    }
    const error = this.opts.execute(text, { target });
    if (error === undefined) {
      this.close();
    } else {
      // Never log raw command text or parser messages (they may echo user input); log a kind only.
      const parsed = parseCommandInput(text);
      log.debug("command rejected", { code: parsed.ok ? "rejected_by_shell" : parsed.code });
      this.hint.textContent = error;
      this.hint.dataset["state"] = "error";
      this.showOffer(text);
    }
  }

  // --- "Did you mean" (A1, P-23) ---------------------------------------------
  private showOffer(line: string): void {
    this.clearOffer(false);
    const fix = didYouMean(line);
    if (fix === undefined) return;
    const button = Button({ label: `Did you mean ${fix.line}?`, variant: "ghost", size: "sm", onClick: () => this.acceptOffer() });
    button.el.classList.add("command-bar__dym");
    button.el.addEventListener("mousedown", (ev) => ev.preventDefault());
    const timer = setTimeout(() => this.clearOffer(false), OFFER_TIMEOUT_MS);
    this.offer = { line: fix.line, button, timer };
    this.offerBox.replaceChildren(button.el);
    this.offerBox.hidden = false;
  }

  private clearOffer(accepted: boolean): void {
    if (this.blurTimer !== undefined) {
      clearTimeout(this.blurTimer);
      this.blurTimer = undefined;
    }
    const o = this.offer;
    if (o === undefined) return;
    this.offer = undefined;
    clearTimeout(o.timer);
    o.button.destroy();
    this.offerBox.replaceChildren();
    this.offerBox.hidden = true;
    this.pointerOverOffer = false;
    // S5: the kind and the outcome only; never the line or the code.
    log.info("did you mean", { kind: "did_you_mean", accepted });
  }

  private acceptOffer(): void {
    const line = this.offer?.line;
    if (line === undefined) return;
    this.clearOffer(true);
    this.input.value = line;
    this.refresh();
    this.submit(this.target);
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
      code.className = "command-bar__code";
      const label = document.createElement("span");
      label.className = "command-bar__label";
      const meta = document.createElement("span");
      meta.className = "command-bar__meta";
      li.append(code, label, meta);
      if (s.kind === "command") {
        li.dataset["kind"] = "command";
        li.dataset["code"] = s.command.code;
        code.textContent = s.command.code;
        label.textContent = s.command.title;
        const alias = s.command.aliases.length > 0 ? `${s.command.aliases.join(", ")} \u00b7 ` : "";
        meta.textContent = `${alias}${s.command.domain}`;
        if (s.command.scope === "security") {
          const classes = document.createElement("span");
          classes.className = "command-bar__classes";
          for (const c of s.command.assetClasses.slice(0, 6)) {
            const chip = document.createElement("span");
            chip.className = "command-bar__class";
            chip.textContent = c;
            classes.append(chip);
          }
          li.append(classes);
        }
      } else {
        li.dataset["kind"] = "symbol";
        li.dataset["code"] = s.symbol.symbol;
        code.textContent = s.symbol.symbol;
        label.textContent = s.symbol.name;
        meta.textContent = `${s.symbol.assetClass} ${s.symbol.exchange}`;
      }
      frag.append(li);
    });
    this.list.replaceChildren(frag);
    const n = this.suggestions.length;
    this.count.textContent = this.input.value.trim() === "" ? "" : `${n} ${n === 1 ? "result" : "results"}`;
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

  destroy(): void {
    this.close();
    this.element.remove();
  }

  get pendingTimerCount(): number {
    return (this.offer !== undefined ? 1 : 0) + (this.blurTimer !== undefined ? 1 : 0);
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
