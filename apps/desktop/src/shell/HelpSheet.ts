// F1 help sheet (SPEC-0020 §4.4, §4.8): the focused panel's catalog entry plus its widget's
// PanelHelp, then the keyboard map. `.help-modal__title` reads "HELP <CODE>".
import { type CommandSpec, resolveCommand } from "../command-bar/catalog";
import { icon } from "../ui/icons";
import type { PanelHelp } from "../ui/panel-host";
import { Statement } from "../ui/Statement";

export const KEY_MAP: readonly (readonly [string, string])[] = [
  ["Ctrl K  ·  `  ·  §", "Command palette"],
  ["Shift Enter", "Open into a new tab (palette)"],
  ["Ctrl T  ·  Ctrl W  ·  Ctrl Shift T", "New, close, reopen tab"],
  ["Ctrl Tab  ·  Ctrl 1..9", "Next tab, nth tab"],
  ["F2", "Rename tab"],
  ["Alt PageUp  ·  Alt PageDown", "Previous, next page"],
  ["Tab  ·  Shift Tab", "Cycle panel focus"],
  ["Esc  ·  Esc Esc", "Close overlay or restore; close focused panel"],
  ["Shift Arrows  ·  Ctrl Shift Arrows", "Move 8px, to the canvas edge"],
  ["Alt Arrows  ·  Alt Shift Arrows", "Resize 8px, expand to the edge"],
  ["Ctrl Z  ·  Ctrl Shift Z", "Undo, redo layout"],
  ["Ctrl Shift M  ·  Ctrl Shift L", "Maximize panel, lock layout"],
  ["Ctrl S  ·  Ctrl E", "Save screen, export CSV"],
  ["Ctrl Alt Up  ·  Ctrl Alt Down", "Zoom step"],
  ["F1", "This help"],
];

export class HelpSheet {
  readonly el: HTMLElement;
  private parts: { destroy(): void }[] = [];

  constructor(private readonly onClose: () => void) {
    this.el = document.createElement("div");
    this.el.className = "help-modal";
    this.el.hidden = true;
    this.el.setAttribute("role", "dialog");
    this.el.setAttribute("aria-label", "Help");
  }

  get isOpen(): boolean {
    return !this.el.hidden;
  }

  open(code: string | undefined, help: PanelHelp | undefined): void {
    this.clear();
    const cmd: CommandSpec | undefined = code === undefined ? undefined : resolveCommand(code);
    const head = document.createElement("div");
    head.className = "help-modal__head";
    const h = document.createElement("h2");
    h.className = "help-modal__title";
    h.textContent = cmd === undefined ? "HELP" : `HELP ${cmd.code}`;
    const close = document.createElement("button");
    close.type = "button";
    close.className = "help-modal__close";
    close.setAttribute("aria-label", "Close help");
    close.append(icon("close", 10));
    close.addEventListener("click", () => this.onClose());
    head.append(h, close);
    const kids: Node[] = [head];
    const lead = cmd === undefined ? "Sentinel." : `${cmd.title}.`;
    const rest =
      cmd === undefined
        ? "Open the command palette with Ctrl K, ` or §, type a function or a security, then Enter."
        : `${cmd.domain}. ${cmd.scope === "global" ? "Global function." : `Asset classes: ${cmd.assetClasses.length > 0 ? cmd.assetClasses.join(", ") : "any"}.`}${cmd.aliases.length > 0 ? ` Aliases: ${cmd.aliases.join(", ")}.` : ""}`;
    const st = Statement({ lead, rest, size: "md" });
    this.parts.push(st);
    kids.push(st.el);
    if (help !== undefined) {
      const sum = document.createElement("p");
      sum.className = "help-modal__summary";
      sum.textContent = help.summary;
      kids.push(sum);
      for (const s of help.sections ?? []) {
        const t = document.createElement("div");
        t.className = "help-modal__eyebrow";
        t.textContent = s.title;
        const b = document.createElement("p");
        b.className = "help-modal__body";
        b.textContent = s.body;
        kids.push(t, b);
      }
    }
    const kt = document.createElement("div");
    kt.className = "help-modal__eyebrow";
    kt.textContent = "Keyboard";
    const dl = document.createElement("dl");
    dl.className = "help-modal__keys";
    for (const [k, v] of KEY_MAP) {
      const dt = document.createElement("dt");
      dt.textContent = k;
      const dd = document.createElement("dd");
      dd.textContent = v;
      dl.append(dt, dd);
    }
    kids.push(kt, dl);
    this.el.replaceChildren(...kids);
    this.el.hidden = false;
    close.focus();
  }

  private clear(): void {
    for (const p of this.parts) p.destroy();
    this.parts = [];
  }

  close(): void {
    this.el.hidden = true;
    this.clear();
    this.el.replaceChildren();
  }

  destroy(): void {
    this.close();
    this.el.remove();
  }
}
