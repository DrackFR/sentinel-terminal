// Auto-generated control bar (SPEC-0016 §4.5 A1): ungrouped params in one row, grouped params in an
// accordion (collapsed state persisted per panel), run button labelled `run_label` (default "Run"),
// progress bar + message + Cancel while a run is in flight. Selection params (`select_param`
// targets) show as a chip with a clear action instead of an input. Tokens only; keyboard-operable.
import { Button, Chip, Select, Slider, Switch, TextInput } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import { Accordion, ProgressBar } from "../shared/primitives";
import type { DotWidgetSpec, ParamSpec } from "./contracts";
import { type ParamValidator, type ParamValue, type ParamValues, coerce, kindName, validate } from "../shared/params";

export interface ControlBarOptions {
  readonly spec: DotWidgetSpec;
  readonly values: ParamValues;
  readonly selectionParams: ReadonlySet<string>;
  readonly validators: Readonly<Record<string, ParamValidator>>;
  readonly collapsedGroups: ReadonlySet<string>;
  readonly onToggleGroup: (group: string, collapsed: boolean) => void;
  readonly onChange: (id: string, value: ParamValue) => void;
  readonly onRun: () => void;
  readonly onCancel: () => void;
}

export interface ControlBar {
  readonly el: HTMLElement;
  /** Current values (validated ones only are ever run). */
  values(): ParamValues;
  /** Programmatic set (selection) without re-rendering the whole bar. */
  setValue(id: string, v: ParamValue): void;
  /** Shows the value a run used for an empty selection param (display only). */
  showEffective(id: string, v: string | undefined): void;
  /** Validation errors by param id. */
  errors(): Readonly<Record<string, string>>;
  setRunning(running: boolean): void;
  setProgress(done: number, total: number, message: string): void;
  /** Last-run status shown next to the run button ("Completed · 40/40", "Cancelled"). */
  setStatus(text: string): void;
  focusRun(): void;
  destroy(): void;
}

function fmtValue(v: ParamValue): string {
  return v === null ? "" : String(v);
}

export function createControlBar(o: ControlBarOptions): ControlBar {
  const d = new Disposer();
  const values: ParamValues = { ...o.values };
  const errs: Record<string, string> = {};
  const root = el("div", "sq-cbar");
  const top = el("div", "sq-cbar__row");
  const runRow = el("div", "sq-cbar__run");
  const chips = new Map<string, HTMLElement>();
  const fieldEls = new Map<string, HTMLElement>();

  const check = (p: ParamSpec): void => {
    const msg = validate(p, values[p.id] ?? null, o.validators[`${o.spec.name}.${p.id}`]);
    if (msg === undefined) delete errs[p.id];
    else errs[p.id] = msg;
    const field = fieldEls.get(p.id);
    if (field !== undefined) {
      field.classList.toggle("is-invalid", msg !== undefined);
      const hint = field.querySelector<HTMLElement>(".sq-cbar__err");
      if (hint !== null) {
        hint.textContent = msg ?? "";
        hint.hidden = msg === undefined;
      }
    }
    // Run stays enabled while a run is in flight: a newer run cancels the older one (§4.5).
    run.update({ disabled: Object.keys(errs).length > 0 });
  };

  const set = (p: ParamSpec, v: ParamValue): void => {
    values[p.id] = v;
    check(p);
    if (errs[p.id] === undefined) o.onChange(p.id, v);
  };

  const control = (p: ParamSpec): HTMLElement => {
    const k = p.kind;
    const v = values[p.id] ?? null;
    if (k === "Bool") return d.own(Switch({ on: v === true, label: p.label, onChange: (on) => set(p, on) })).el;
    if (typeof k === "object" && "Enum" in k) {
      const opts = k.Enum.choices.map((c) => ({ value: c, label: c }));
      return d.own(Select({ options: opts, value: typeof v === "string" ? v : (k.Enum.choices[0] ?? ""), label: p.label, onChange: (nv) => set(p, nv) })).el;
    }
    if (typeof k === "object" && ("Number" in k || "Integer" in k)) {
      const range = "Number" in k ? k.Number : { ...k.Integer, step: 1 };
      if (range.min !== null && range.max !== null && range.max - range.min <= 1000) {
        const step = range.step ?? 1;
        const dp = step < 1 ? Math.min(3, String(step).split(".")[1]?.length ?? 2) : 0;
        return d.own(
          Slider({
            value: typeof v === "number" ? v : range.min,
            min: range.min,
            max: range.max,
            step,
            label: p.label,
            format: (x) => x.toFixed(dp),
            onChange: (nv) => set(p, nv),
          }),
        ).el;
      }
    }
    const kn = kindName(k);
    const input = d.own(
      TextInput({
        value: fmtValue(v),
        size: "sm",
        kind: kn === "Date" ? "date" : kn === "Number" || kn === "Integer" ? "number" : "text",
        label: p.label,
        placeholder: kn === "Figi" ? "FIGI:…" : kn === "AsOf" ? "now or 2026-12-07T21:00:00Z" : kn === "Universe" ? 'members("IDX:…")' : "",
        onInput: (raw) => {
          const cv = coerce(p, raw);
          values[p.id] = cv === undefined ? raw : cv;
          check(p);
        },
        onCommit: (raw) => {
          const cv = coerce(p, raw);
          if (cv !== undefined) set(p, cv);
        },
      }),
    );
    input.el.classList.add(`sq-cbar__input--${kn.toLowerCase()}`);
    return input.el;
  };

  const field = (p: ParamSpec): HTMLElement => {
    const f = el("div", "sq-cbar__field");
    f.dataset["param"] = p.id;
    const c = control(p);
    // Switches and sliders carry their own label.
    if (p.kind !== "Bool" && !c.classList.contains("ui-slider")) f.append(el("span", "sq-cbar__label", p.label));
    f.append(c);
    const hint = el("span", "sq-cbar__err");
    hint.hidden = true;
    f.append(hint);
    fieldEls.set(p.id, f);
    return f;
  };

  const selectionChip = (p: ParamSpec): HTMLElement => {
    const f = el("span", "sq-cbar__field sq-cbar__field--selection");
    f.dataset["param"] = p.id;
    f.append(el("span", "sq-cbar__label", p.label));
    const holder = el("span", "sq-cbar__chip");
    f.append(holder);
    chips.set(p.id, holder);
    paintChip(p);
    return f;
  };

  /** Values the last run chose for empty selection params (display only; never sent back). */
  const effective = new Map<string, string>();
  const paintChip = (p: ParamSpec): void => {
    const holder = chips.get(p.id);
    if (holder === undefined) return;
    const v = values[p.id] ?? null;
    holder.replaceChildren();
    holder.removeAttribute("title");
    if (v === null || v === "") {
      const auto = effective.get(p.id);
      if (auto === undefined) {
        holder.append(el("span", "sq-cbar__none", "Select a row"));
        return;
      }
      const chip = d.own(Chip({ text: auto, kind: "tag", tone: "neutral" }));
      chip.el.classList.add("sq-cbar__auto");
      holder.append(chip.el, el("span", "sq-cbar__auto-note", "default"));
      holder.title = "Chosen by the app for this run · click a row to change";
      return;
    }
    const chip = d.own(Chip({ text: String(v), kind: "tag", tone: "accent", ...(p.required ? {} : { onRemove: () => set(p, null) }) }));
    holder.append(chip.el);
  };

  // Ungrouped params, then the run controls, then grouped params in an accordion.
  const groups = new Map<string, ParamSpec[]>();
  for (const p of o.spec.params) {
    const g = p.group ?? null;
    if (o.selectionParams.has(p.id)) top.append(selectionChip(p));
    else if (g === null || g === "") top.append(field(p));
    else {
      const list = groups.get(g) ?? [];
      list.push(p);
      groups.set(g, list);
    }
  }
  const run = d.own(Button({ label: o.spec.run_label ?? "Run", variant: "accent", size: "md", onClick: () => o.onRun() }));
  run.el.dataset["sqAction"] = "run";
  const cancel = d.own(Button({ label: "Cancel", variant: "ghost", size: "md", onClick: () => o.onCancel() }));
  cancel.el.dataset["sqAction"] = "cancel";
  cancel.el.hidden = true;
  const progress = d.own(ProgressBar());
  progress.el.hidden = true;
  const status = el("span", "sq-cbar__status");
  status.setAttribute("aria-live", "polite");
  runRow.append(status, progress.el, cancel.el, run.el);
  top.append(runRow);
  root.append(top);
  if (groups.size > 0) {
    const acc = d.own(
      Accordion(
        [...groups].map(([title, ps]) => {
          const body = el("div", "sq-cbar__row sq-cbar__row--group");
          for (const p of ps) body.append(field(p));
          return { id: title, title, body, collapsed: o.collapsedGroups.has(title) };
        }),
        o.onToggleGroup,
      ),
    );
    root.append(acc.el);
  }
  for (const p of o.spec.params) if (!o.selectionParams.has(p.id)) check(p);

  return {
    el: root,
    values: () => ({ ...values }),
    setValue(id, v) {
      const p = o.spec.params.find((x) => x.id === id);
      if (p === undefined) return;
      values[id] = v;
      paintChip(p);
    },
    showEffective(id, v) {
      const p = o.spec.params.find((x) => x.id === id);
      if (p === undefined) return;
      if (v === undefined) effective.delete(id);
      else effective.set(id, v);
      paintChip(p);
    },
    errors: () => ({ ...errs }),
    setRunning(r) {
      run.update({ disabled: Object.keys(errs).length > 0 });
      cancel.el.hidden = !r;
      progress.el.hidden = !r;
      if (r) {
        status.textContent = "";
        progress.set(0, 0, "Starting…");
      }
    },
    setStatus(text) {
      status.textContent = text;
    },
    setProgress(done, total, message) {
      progress.el.hidden = false;
      progress.set(done, total, message);
    },
    focusRun() {
      run.el.focus();
    },
    destroy() {
      d.dispose();
      root.remove();
    },
  };
}
