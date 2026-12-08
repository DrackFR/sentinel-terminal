// TextInput (SPEC-0020 §4.12): hairline box on --surface; number kind with steppers; ISO date kind.
import { icon } from "./icons";
import { Listeners, type UiComponent, h } from "./types";

export interface TextInputProps {
  value: string;
  placeholder?: string;
  size?: "sm" | "md" | "lg";
  kind?: "text" | "number" | "date";
  min?: number;
  max?: number;
  step?: number;
  dp?: number;
  unit?: string;
  invalid?: boolean;
  label?: string;
  onInput?: (value: string) => void;
  onCommit?: (value: string) => void;
  onCancel?: () => void;
}

const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;

/** Parses "." decimals only ("1,5" is rejected). */
export function parseDecimal(text: string): number | undefined {
  const t = text.trim();
  if (!/^[-+\u2212]?\d*(\.\d*)?$/.test(t) || t === "" || t === "." || t === "-") return undefined;
  const v = Number(t.replace("\u2212", "-"));
  return Number.isFinite(v) ? v : undefined;
}

export function isIsoDate(text: string): boolean {
  if (!ISO_DATE.test(text)) return false;
  const d = new Date(`${text}T00:00:00Z`);
  return Number.isFinite(d.getTime()) && d.toISOString().slice(0, 10) === text;
}

export function TextInput(props: TextInputProps): UiComponent<TextInputProps> & { readonly input: HTMLInputElement } {
  let p = { ...props };
  const el = h("span", "ui-input");
  const input = h("input", "ui-input__field");
  input.type = "text";
  input.spellcheck = false;
  input.autocomplete = "off";
  const unit = h("span", "ui-input__unit");
  const steppers = h("span", "ui-input__steppers");
  const up = h("button", "ui-input__step");
  const down = h("button", "ui-input__step");
  up.type = "button";
  down.type = "button";
  up.tabIndex = -1;
  down.tabIndex = -1;
  up.setAttribute("aria-label", "Increase");
  down.setAttribute("aria-label", "Decrease");
  up.append(icon("chevron-down", 10));
  up.classList.add("is-up");
  down.append(icon("chevron-down", 10));
  steppers.append(up, down);
  el.append(input, unit, steppers);
  const ls = new Listeners();
  const valid = (v: string): boolean => {
    if (p.kind === "number") {
      if (v.trim() === "") return true;
      const n = parseDecimal(v);
      return n !== undefined && (p.min === undefined || n >= p.min) && (p.max === undefined || n <= p.max);
    }
    if (p.kind === "date") return v === "" || isIsoDate(v);
    return true;
  };
  const stepBy = (dir: 1 | -1): void => {
    const cur = parseDecimal(input.value) ?? 0;
    let n = cur + dir * (p.step ?? 1);
    if (p.min !== undefined) n = Math.max(p.min, n);
    if (p.max !== undefined) n = Math.min(p.max, n);
    input.value = n.toFixed(p.dp ?? 0);
    p.value = input.value;
    renderState();
    p.onInput?.(p.value);
    p.onCommit?.(p.value);
  };
  ls.on(input, "input", () => {
    p.value = input.value;
    renderState();
    p.onInput?.(p.value);
  });
  ls.on<KeyboardEvent>(input, "keydown", (ev) => {
    if (ev.key === "Enter") {
      if (valid(input.value)) p.onCommit?.(input.value);
    } else if (ev.key === "Escape" && p.onCancel !== undefined) {
      ev.stopPropagation();
      p.onCancel();
    } else if (p.kind === "number" && (ev.key === "ArrowUp" || ev.key === "ArrowDown")) {
      ev.preventDefault();
      stepBy(ev.key === "ArrowUp" ? 1 : -1);
    } else return;
  });
  ls.on(up, "click", () => stepBy(1));
  ls.on(down, "click", () => stepBy(-1));
  const renderState = (): void => {
    const bad = p.invalid === true || !valid(input.value);
    el.classList.toggle("is-invalid", bad);
    input.setAttribute("aria-invalid", String(bad));
  };
  const render = (): void => {
    el.className = `ui-input ui-input--${p.size ?? "md"} ui-input--${p.kind ?? "text"}`;
    if (input.value !== p.value) input.value = p.value;
    input.placeholder = p.placeholder ?? (p.kind === "date" ? "YYYY-MM-DD" : "");
    input.inputMode = p.kind === "number" ? "decimal" : "text";
    if (p.label !== undefined) input.setAttribute("aria-label", p.label);
    unit.textContent = p.unit ?? "";
    unit.hidden = p.unit === undefined;
    steppers.hidden = p.kind !== "number";
    renderState();
  };
  render();
  return {
    el,
    input,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      ls.clear();
      el.remove();
    },
  };
}
