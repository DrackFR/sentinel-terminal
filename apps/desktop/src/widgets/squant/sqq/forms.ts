// Signature-driven argument forms: one row per parameter of a registry function (`FnParam`) or a
// catalog field (`FieldParam`), generated from the response — never from a hard-coded list.
// Enumerations become kit Selects; everything else is a code-font input with suggestions.
import { Select, TextInput, attachTooltip } from "../../../ui";
import type { FieldEntry, FunctionEntry } from "../shared/dto";
import { type Disposer, el } from "../shared/dom";
import { enumChoices, type SqqCatalog } from "./catalog";
import { quote, squash, unquote } from "./model";
import { wrapInput } from "./wrap";
import { attachSuggest, expressionSource } from "./suggest";

export interface FormParam {
  readonly name: string;
  readonly type: string;
  readonly required: boolean;
  readonly def: string | null;
  readonly choices: readonly string[];
  readonly doc: string;
}

export function functionParams(e: FunctionEntry): FormParam[] {
  return e.params.map((p) => ({ name: p.name, type: p.type, required: p.required, def: p.default, choices: enumChoices(p.type), doc: p.doc }));
}

/** Field params: a function-like field (no dot, e.g. a series lookup) takes its default-less params positionally. */
export function fieldParams(f: FieldEntry): FormParam[] {
  const callLike = !f.id.includes(".");
  return f.params.map((p) => ({
    name: p.name,
    type: p.type,
    required: callLike && p.default === null,
    def: p.default,
    choices: p.choices ?? (p.type === "bool" ? ["true", "false"] : enumChoices(p.type)),
    doc: p.doc,
  }));
}

const STRINGY = new Set(["string", "id"]);
const HINT: Record<string, string> = {
  window: "20B · 3M · 1Y · all",
  int: "integer",
  f64: "number",
  num: "expression",
  any: "expression",
  expr: "expression",
  key: "ref.sector or (a, b)",
  sint_range: "0 or -8..0",
  int_range: "1 or 1..3",
  fiscal_range: "FY2023 or 2023Q3..2024Q2",
  dbound: "-1M or 2026-06-30",
  date: "date expression",
  bool: "true / false",
  string: "text",
  id: "FIGI:…",
};

function argText(p: FormParam, v: string): string {
  const t = v.trim();
  if (STRINGY.has(p.type) && unquote(t) === undefined) return quote(t);
  return squash(t);
}

/** Emits `name(args)`: required params positionally, filled optional ones as `name = value`. */
export function emitCall(name: string, params: readonly FormParam[], values: ReadonlyMap<string, string>, bareWhenEmpty: boolean): string {
  const args: string[] = [];
  for (const p of params) {
    const v = (values.get(p.name) ?? "").trim();
    if (p.required) args.push(v === "" ? "" : argText(p, v));
    else if (v !== "") args.push(`${p.name} = ${argText(p, v)}`);
  }
  if (args.length === 0 && bareWhenEmpty) return name;
  return `${name}(${args.join(", ")})`;
}

export interface ParamForm {
  readonly el: HTMLElement;
  readonly values: Map<string, string>;
  /** Names of required params still empty. */
  missing(): string[];
}

/** Builds the parameter rows; `onChange` fires on every edit. */
export function paramForm(params: readonly FormParam[], cat: SqqCatalog, d: Disposer, onChange: () => void, openReference: (name: string) => void): ParamForm {
  const values = new Map<string, string>();
  const grid = el("div", "sqqb-form");
  for (const p of params) {
    const label = el("span", "sqqb-form__label", p.name);
    if (p.required) label.append(el("span", "sqqb-form__req", "*"));
    d.add(attachTooltip(label, `${p.doc}${p.def !== null ? ` Default ${p.def}.` : ""}`));
    let control: HTMLElement;
    if (p.choices.length > 0) {
      const options = [{ value: "", label: p.def !== null ? `default · ${p.def.replace(/"/g, "")}` : "—" }, ...p.choices.map((c) => ({ value: c, label: c }))];
      const sel = d.own(
        Select<string>({
          options,
          value: "",
          label: p.name,
          onChange: (v) => {
            values.set(p.name, v === "" ? "" : enumLiteral(p, v));
            onChange();
          },
        }),
      );
      control = sel.el;
    } else {
      const ti = d.own(
        TextInput({
          value: "",
          size: "md",
          label: p.name,
          placeholder: p.def !== null ? p.def : (HINT[p.type.replace(/\.\.\.$/, "")] ?? p.type),
          onInput: (v) => {
            values.set(p.name, v);
            onChange();
          },
        }),
      );
      const w = wrapInput(ti, true);
      if (!STRINGY.has(p.type)) {
        attachSuggest(ti.input, w.el, { mode: "token", source: expressionSource(cat), onAccept: (v) => (values.set(p.name, v), onChange()), openReference }, d);
      }
      control = w.el;
    }
    const type = el("span", "sqqb-form__type", p.type);
    grid.append(label, control, type);
  }
  return { el: grid, values, missing: () => params.filter((p) => p.required && (values.get(p.name) ?? "").trim() === "").map((p) => p.name) };
}

/**
 * Field enum values are emitted as written in the catalog: upper-case period kinds (`FY`) are ENUM
 * tokens, lower-case words are identifiers resolved against the parameter's enum (SPEC-0015 §4.6.1).
 * Defaults written as string literals in the catalog (`"human_verified"`) stay quoted.
 */
function enumLiteral(p: FormParam, v: string): string {
  return p.def !== null && unquote(p.def) !== undefined ? quote(v) : v;
}
