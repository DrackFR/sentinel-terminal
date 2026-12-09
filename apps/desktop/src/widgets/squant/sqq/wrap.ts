// Kit inputs inside a layout wrapper: the kit `TextInput` rewrites its own class list on `update`,
// so panel layout classes (grow, alias width, code font) live on this wrapper instead.
import type { TextInputProps } from "../../../ui";
import { el } from "../shared/dom";

export interface WrappedInput {
  readonly el: HTMLElement;
  readonly input: HTMLInputElement;
  update(p: Partial<TextInputProps>): void;
}

export function wrapInput(ti: { readonly el: HTMLElement; readonly input: HTMLInputElement; update(p: Partial<TextInputProps>): void }, code: boolean): WrappedInput {
  const w = el("span", `sqqb-in${code ? " sqqb-code" : ""}`);
  w.append(ti.el);
  return { el: w, input: ti.input, update: (p) => ti.update(p) };
}
