// SQQ Builder stage cards in pipeline order (SPEC-0016 §4.10): Universe, Let, Where, Select, Group by,
// Dates, As of, Order / Limit, Options, Shape and (when the loader kept any) Raw stages. Each card is
// rebuilt only on structural edits (add/remove/constructor change); value edits just re-emit.
import { Button, Chip, Segmented, Select, Statement, TextInput, attachTooltip } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import type { SqqEnv } from "./api";
import { fieldSignature, type SqqCatalog, signature } from "./catalog";
import { emitCall, fieldParams, functionParams, paramForm } from "./forms";
import { type BuilderState, CANONICAL_ID, type NamedExpr, RFC3339, type SetOp, type UniverseTerm } from "./model";
import { attachSuggest, expressionSource, fieldSource, functionSource, identifierSource } from "./suggest";
import { fullText } from "./text";
import { type WrappedInput, wrapInput } from "./wrap";

export type CardId = "universe" | "let" | "where" | "select" | "group" | "dates" | "asof" | "order" | "options" | "shape" | "raw";
export const CARD_ORDER: readonly CardId[] = ["universe", "let", "where", "select", "group", "dates", "asof", "order", "options", "shape", "raw"];

export interface CardCtx {
  readonly env: SqqEnv;
  readonly cat: SqqCatalog;
  state(): BuilderState;
  /** A value changed: re-emit the text. */
  changed(): void;
  /** The card's structure changed: rebuild it, then re-emit. */
  rebuild(id: CardId): void;
}

interface CardSpec {
  readonly title: string;
  /** Registry stage entry opened by the card's `?` ("" = none). */
  readonly ref: string;
  readonly add?: { readonly label: string; run(ctx: CardCtx): void };
  /** Hidden when it returns false. */
  readonly visible?: (s: BuilderState) => boolean;
  body(ctx: CardCtx, d: Disposer): HTMLElement[];
}

const ID_PREFIXES = ["FIGI", "LEI", "ODI", "IDX", "PORT"];
/** Grammar order of the universe constructors offered first (SPEC-0015 §4.6.1). */
const CTOR_ORDER = ["members", "ids", "screen", "watchlist", "saved", "holdings", "portfolio", "peers", "all", "listing", "primary"];

// ---- Small builders ----

function textInput(d: Disposer, value: string, label: string, placeholder: string, onInput: (v: string) => void, code = true): WrappedInput {
  return wrapInput(d.own(TextInput({ value, size: "md", label, placeholder, onInput })), code);
}

function exprInput(ctx: CardCtx, d: Disposer, value: string, label: string, placeholder: string, onInput: (v: string) => void): HTMLElement {
  const ti = textInput(d, value, label, placeholder, onInput);
  ti.el.classList.add("sqqb-grow");
  const names = (): string[] => ctx.state().lets.map((l) => l.alias.trim()).filter((n) => n !== "");
  attachSuggest(ti.input, ti.el, { mode: "token", source: expressionSource(ctx.cat, names), onAccept: onInput, openReference: (n) => ctx.env.openReference(n) }, d);
  return ti.el;
}

function removeButton(d: Disposer, label: string, run: () => void): HTMLElement {
  return d.own(Button({ icon: "close", label, iconOnly: true, variant: "ghost", size: "sm", title: label, onClick: run })).el;
}

function refButton(d: Disposer, name: string, env: SqqEnv): HTMLElement {
  const b = d.own(Button({ label: "?", variant: "ghost", size: "sm", title: `Reference: ${name}`, onClick: () => env.openReference(name) }));
  b.el.classList.add("sqqb-help");
  return b.el;
}

function row(...kids: HTMLElement[]): HTMLElement {
  const r = el("div", "sqqb-row");
  r.append(...kids);
  return r;
}

function field(labelText: string, control: HTMLElement): HTMLElement {
  const r = el("div", "sqqb-kv");
  r.append(fullText(el("span", "sqqb-kv__label", labelText)), control);
  return r;
}

function eq(): HTMLElement {
  return el("span", "sqqb-eq", "=");
}

/** Rows of `alias = expression` with remove buttons (Let, Select, Group by). */
function namedRows(ctx: CardCtx, d: Disposer, list: () => NamedExpr[], id: CardId, aliasLabel: string, exprPlaceholder: string, requireAlias: boolean): HTMLElement[] {
  return list().map((item, i) => {
    const alias = textInput(d, item.alias, `${aliasLabel} ${i + 1}`, requireAlias ? "name" : "alias", (v) => {
      item.alias = v;
      ctx.changed();
    });
    alias.el.classList.add("sqqb-alias");
    const expr = exprInput(ctx, d, item.expr, `Expression ${i + 1}`, exprPlaceholder, (v) => {
      item.expr = v;
      ctx.changed();
    });
    return row(
      alias.el,
      eq(),
      expr,
      removeButton(d, `Remove ${aliasLabel.toLowerCase()} ${i + 1}`, () => {
        list().splice(i, 1);
        ctx.rebuild(id);
      }),
    );
  });
}

// ---- Universe ----

function ctorOptions(cat: SqqCatalog): { value: string; label: string }[] {
  const names = [...cat.universeSigs.keys()];
  names.sort((a, b) => {
    const ia = CTOR_ORDER.indexOf(a);
    const ib = CTOR_ORDER.indexOf(b);
    return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib) || (a < b ? -1 : 1);
  });
  return names.map((n) => ({ value: n, label: n }));
}

/** A `string` constructor param whose doc names a canonical id prefix takes canonical id literals. */
function takesIds(p: { readonly type: string; readonly doc: string }): boolean {
  return p.type === "string" && /\b(FIGI|LEI|ODI|IDX|PORT):/.test(p.doc);
}

function idsValid(v: string): boolean {
  const t = v.trim();
  if (t === "") return true;
  return t
    .split(/[\s,]+/)
    .filter((x) => x !== "")
    .every((x) => CANONICAL_ID.test(x.replace(/^"|"$/g, "")));
}

function termRows(ctx: CardCtx, d: Disposer, t: UniverseTerm, i: number): HTMLElement[] {
  const s = ctx.state();
  const head: HTMLElement[] = [];
  if (i > 0) {
    const op = d.own(
      Select<SetOp>({
        options: [
          { value: "+", label: "+ union" },
          { value: "&", label: "& intersect" },
          { value: "-", label: "− minus" },
        ],
        value: t.op,
        label: `Set operator ${i + 1}`,
        onChange: (v) => {
          t.op = v;
          ctx.changed();
        },
      }),
    );
    op.el.classList.add("sqqb-op");
    head.push(op.el);
  }
  const ctor = d.own(
    Select<string>({
      options: ctorOptions(ctx.cat),
      value: t.ctor,
      label: `Universe constructor ${i + 1}`,
      onChange: (v) => {
        t.ctor = v;
        t.args = {};
        ctx.rebuild("universe");
      },
    }),
  );
  ctor.el.classList.add("sqqb-ctor");
  head.push(ctor.el, el("span", "sqqb-spacer"), refButton(d, t.ctor, ctx.env));
  if (s.universe.length > 1)
    head.push(
      removeButton(d, `Remove universe term ${i + 1}`, () => {
        s.universe.splice(i, 1);
        const first = s.universe[0];
        if (first !== undefined) first.op = "+";
        ctx.rebuild("universe");
      }),
    );
  const out = [row(...head)];
  for (const p of ctx.cat.universeSigs.get(t.ctor) ?? []) {
    const isId = takesIds(p);
    const ti = textInput(d, t.args[p.name] ?? "", `${t.ctor} ${p.name}`, isId ? (/one or more/i.test(p.doc) ? "FIGI:…, FIGI:…" : "IDX:… · FIGI:… · ODI:…") : p.default !== null ? p.default : p.type, (v) => {
      t.args[p.name] = v;
      if (isId) ti.update({ invalid: !idsValid(v) });
      ctx.changed();
    });
    ti.el.classList.add("sqqb-grow");
    if (isId) {
      ti.update({ invalid: !idsValid(t.args[p.name] ?? "") });
      attachSuggest(ti.input, ti.el, { mode: "whole", source: identifierSource(ID_PREFIXES), onAccept: (v) => ((t.args[p.name] = v), ctx.changed()), openReference: (n) => ctx.env.openReference(n), browse: true }, d);
    } else if (p.type === "any" || p.type === "universe" || p.type === "predicate") {
      attachSuggest(ti.input, ti.el, { mode: "token", source: expressionSource(ctx.cat), onAccept: (v) => ((t.args[p.name] = v), ctx.changed()), openReference: (n) => ctx.env.openReference(n) }, d);
    }
    const lab = el("span", "sqqb-kv__label", `${p.name}${p.required ? "" : "?"}`);
    d.add(attachTooltip(lab, `${lab.textContent ?? ""} · ${p.doc}`));
    const r = el("div", "sqqb-kv sqqb-kv--arg");
    r.append(lab, ti.el);
    out.push(r);
  }
  return out;
}

const universeCard: CardSpec = {
  title: "Universe",
  ref: "universe",
  add: {
    label: "Term",
    run(ctx) {
      const s = ctx.state();
      if (s.universeRaw !== null) return;
      s.universe.push({ op: "+", ctor: ctx.cat.universeSigs.has("ids") ? "ids" : (ctorOptions(ctx.cat)[0]?.value ?? "ids"), args: {} });
      ctx.rebuild("universe");
    },
  },
  body(ctx, d) {
    const s = ctx.state();
    if (s.universeRaw !== null) {
      const ti = textInput(d, s.universeRaw, "Universe expression", "members(\"IDX:…\")", (v) => {
        s.universeRaw = v;
        ctx.changed();
      });
      ti.el.classList.add("sqqb-grow");
      const reset = d.own(
        Button({
          label: "Guided",
          variant: "ghost",
          size: "sm",
          title: "Replace with guided terms",
          onClick: () => {
            s.universeRaw = null;
            s.universe = [{ op: "+", ctor: ctorOptions(ctx.cat)[0]?.value ?? "ids", args: {} }];
            ctx.rebuild("universe");
          },
        }),
      );
      return [row(ti.el, reset.el), el("div", "sqqb-note", "Kept as written: the guided form does not cover this expression.")];
    }
    return s.universe.flatMap((t, i) => {
      const block = el("div", "sqqb-term");
      block.append(...termRows(ctx, d, t, i));
      return [block];
    });
  },
};

// ---- Let / Where / Select / Group by ----

const letCard: CardSpec = {
  title: "Let",
  ref: "let",
  add: { label: "Binding", run: (ctx) => (ctx.state().lets.push({ alias: "", expr: "" }), ctx.rebuild("let")) },
  body: (ctx, d) => namedRows(ctx, d, () => ctx.state().lets, "let", "Binding", "ts.ret(63)", true),
};

const whereCard: CardSpec = {
  title: "Where",
  ref: "where",
  add: { label: "Filter", run: (ctx) => (ctx.state().wheres.push(""), ctx.rebuild("where")) },
  body(ctx, d) {
    const s = ctx.state();
    return s.wheres.map((w, i) =>
      row(
        exprInput(ctx, d, w, `Filter ${i + 1}`, "qual.roe > 0.15", (v) => {
          s.wheres[i] = v;
          ctx.changed();
        }),
        removeButton(d, `Remove filter ${i + 1}`, () => {
          s.wheres.splice(i, 1);
          ctx.rebuild("where");
        }),
      ),
    );
  },
};

/** The Select composer: pick a field or function, fill its generated form, add it as an item. */
function composer(ctx: CardCtx, d: Disposer): HTMLElement {
  const box = el("div", "sqqb-composer");
  let kind: "field" | "function" = "field";
  const formHost = el("div", "sqqb-composer__form");
  let formD = new Disposer();
  d.add(() => formD.dispose());
  const search = textInput(d, "", "Search", "", () => undefined);
  search.el.classList.add("sqqb-grow");
  search.input.dataset["picker"] = "true";
  const setPlaceholder = (): void => search.update({ placeholder: kind === "field" ? "Field · type to search, ↓ to browse" : "Function · type to search, ↓ to browse" });
  setPlaceholder();
  const seg = d.own(
    Segmented({
      items: [
        { id: "field", label: "Field" },
        { id: "function", label: "Function" },
      ],
      activeId: kind,
      size: "sm",
      onSelect: (id) => {
        kind = id === "function" ? "function" : "field";
        search.input.dataset["kind"] = kind;
        setPlaceholder();
        search.input.focus();
      },
    }),
  );
  search.input.dataset["kind"] = kind;
  const fSource = fieldSource(ctx.cat);
  const fnSource = functionSource(ctx.cat);
  const pick = (name: string): void => {
    formD.dispose();
    formD = new Disposer();
    formHost.replaceChildren();
    const fieldEntry = ctx.cat.fieldById.get(name);
    const fnEntry = ctx.cat.fnByName.get(name);
    if (fieldEntry === undefined && fnEntry === undefined) return;
    const params = fieldEntry !== undefined ? fieldParams(fieldEntry) : functionParams(fnEntry as NonNullable<typeof fnEntry>);
    const head = el("div", "sqqb-composer__head");
    head.append(
      d.own(Chip({ text: fieldEntry !== undefined ? (name.split(".")[0] ?? name) : (fnEntry?.namespace ?? ""), kind: "code" })).el,
      fullText(el("span", "sqqb-composer__sig", fieldEntry !== undefined ? fieldSignature(fieldEntry) : signature(fnEntry as NonNullable<typeof fnEntry>))),
      refButton(formD, name, ctx.env),
    );
    const doc = el("div", "sqqb-note", fieldEntry?.doc ?? fnEntry?.doc ?? "");
    const preview = el("div", "sqqb-composer__preview sqqb-mono");
    const alias = textInput(formD, "", "Alias", "alias", () => undefined);
    alias.el.classList.add("sqqb-alias");
    const call = (): string => emitCall(name, params, form.values, fieldEntry !== undefined && name.includes("."));
    const addBtn = formD.own(
      Button({
        label: "Add to select",
        icon: "plus",
        variant: "glass",
        size: "sm",
        onClick: () => {
          if (form.missing().length > 0) return;
          ctx.state().selects.push({ alias: alias.input.value.trim(), expr: call() });
          formD.dispose();
          formHost.replaceChildren();
          search.input.value = "";
          ctx.rebuild("select");
        },
      }),
    );
    const sync = (): void => {
      preview.textContent = call();
      addBtn.update({ disabled: form.missing().length > 0, title: form.missing().length > 0 ? `Required: ${form.missing().join(", ")}` : "Add the call as a select item" });
    };
    const form = paramForm(params, ctx.cat, formD, sync, (n) => ctx.env.openReference(n));
    sync();
    formHost.append(head, doc, form.el, preview, row(alias.el, addBtn.el));
  };
  attachSuggest(
    search.input,
    search.el,
    {
      mode: "whole",
      browse: true,
      source: (q) => (kind === "field" ? fSource(q) : fnSource(q)),
      onAccept: (v) => pick(v.trim()),
      openReference: (n) => ctx.env.openReference(n),
    },
    d,
  );
  d.on<KeyboardEvent>(search.input, "keydown", (ev) => {
    if (ev.key === "Enter" && !ev.defaultPrevented) pick(search.input.value.trim());
  });
  box.append(row(seg.el, search.el), formHost);
  return box;
}

const selectCard: CardSpec = {
  title: "Select",
  ref: "select",
  add: { label: "Item", run: (ctx) => (ctx.state().selects.push({ alias: "", expr: "" }), ctx.rebuild("select")) },
  body: (ctx, d) => [...namedRows(ctx, d, () => ctx.state().selects, "select", "Alias", "px.close", false), composer(ctx, d)],
};

const groupCard: CardSpec = {
  title: "Group by",
  ref: "group by",
  add: { label: "Key", run: (ctx) => (ctx.state().groupBy.push({ alias: "", expr: "" }), ctx.rebuild("group")) },
  body: (ctx, d) => namedRows(ctx, d, () => ctx.state().groupBy, "group", "Key", "ref.sector", false),
};

// ---- Dates / As of / Order / Options / Shape ----

function choiceSelect(d: Disposer, label: string, values: readonly string[], current: string, empty: string, onChange: (v: string) => void): HTMLElement {
  const opts = [{ value: "", label: empty }, ...values.map((v) => ({ value: v, label: v }))];
  if (current !== "" && !values.includes(current)) opts.push({ value: current, label: current });
  return d.own(Select<string>({ options: opts, value: current, label, onChange })).el;
}

const datesCard: CardSpec = {
  title: "Dates",
  ref: "dates",
  body(ctx, d) {
    const s = ctx.state();
    const range = textInput(d, s.dates.range, "Date range", "-1Y..0D · 2024-01-01..2024-12-31", (v) => {
      s.dates.range = v;
      range.update({ invalid: v.trim() !== "" && !/^\S+\.\.\S+$|^[+-]?\d+[BDWMQY]$|^\d{4}-\d{2}-\d{2}$/.test(v.trim()) });
      ctx.changed();
    });
    range.el.classList.add("sqqb-grow");
    const freq = choiceSelect(d, "Frequency", ["D", "W", "M", "Q", "Y"], s.dates.freq, "daily (default)", (v) => ((s.dates.freq = v), ctx.changed()));
    const fill = choiceSelect(d, "Fill", ["none", "prev", "prev(5)", "prev(20)"], s.dates.fill, "none (default)", (v) => ((s.dates.fill = v), ctx.changed()));
    return [field("Range", range.el), field("Freq", freq), field("Fill", fill)];
  },
};

const asOfCard: CardSpec = {
  title: "As of",
  ref: "as_of",
  body(ctx, d) {
    const s = ctx.state();
    const missing = el("div", "sqqb-missing");
    const paintMissing = (): void => {
      missing.hidden = s.asOf.instant.trim() !== "";
    };
    const inst = textInput(d, s.asOf.instant, "as_of instant", "2026-12-07T21:00:00Z", (v) => {
      s.asOf.instant = v;
      inst.update({ invalid: v.trim() !== "" && !RFC3339.test(v.trim()) });
      paintMissing();
      ctx.changed();
    });
    inst.el.classList.add("sqqb-grow");
    inst.update({ invalid: s.asOf.instant.trim() !== "" && !RFC3339.test(s.asOf.instant.trim()) });
    const useDefault = d.own(
      Button({
        label: "Use project as_of",
        variant: "glass",
        size: "sm",
        onClick: () => {
          s.asOf.instant = ctx.env.defaultAsOf();
          ctx.rebuild("asof");
        },
      }),
    );
    missing.append(d.own(Statement({ lead: "No as_of.", rest: "Every query needs an explicit knowledge instant (E301).", size: "sm" })).el, useDefault.el);
    paintMissing();
    const pit = d.own(
      Segmented({
        items: [
          { id: "", label: "default" },
          { id: "rolling", label: "rolling" },
          { id: "fixed", label: "fixed" },
        ],
        activeId: s.asOf.pit,
        size: "sm",
        onSelect: (v) => ((s.asOf.pit = v), ctx.changed()),
      }),
    );
    const adjust = choiceSelect(d, "Adjustment", ["raw", "split_adjusted", "total_return"], s.asOf.adjust, "none", (v) => ((s.asOf.adjust = v), ctx.changed()));
    const cur = textInput(d, s.asOf.currency, "Output currency", "ISO code, e.g. USD", (v) => ((s.asOf.currency = v), ctx.changed()), false);
    cur.el.classList.add("sqqb-grow");
    return [field("Instant", inst.el), missing, field("PIT", pit.el), field("Adjust", adjust), field("Currency", cur.el)];
  },
};

const orderCard: CardSpec = {
  title: "Order / Limit",
  ref: "order",
  body(ctx, d) {
    const s = ctx.state();
    const expr = exprInput(ctx, d, s.order.expr, "Order expression", "an alias or expression", (v) => ((s.order.expr = v), ctx.changed()));
    const dir = choiceSelect(d, "Direction", ["asc", "desc"], s.order.dir, "asc (default)", (v) => ((s.order.dir = v), ctx.changed()));
    const lim = wrapInput(
      d.own(
        TextInput({
        value: s.limit,
        size: "md",
        kind: "number",
        min: 1,
        step: 1,
        label: "Limit",
        placeholder: "rows per date",
          onInput: (v) => ((s.limit = /^\d*$/.test(v.trim()) ? v.trim() : s.limit), ctx.changed()),
        }),
      ),
      false,
    );
    lim.el.classList.add("sqqb-grow");
    return [field("Order", expr), field("Dir", dir), field("Limit", lim.el)];
  },
};

const optionsCard: CardSpec = {
  title: "Options",
  ref: "options",
  visible: () => true,
  body(ctx, d) {
    const s = ctx.state();
    return ctx.cat.options.map((o) => {
      const cur = s.options.find((x) => x.key === o.key)?.value ?? "";
      const sel = choiceSelect(d, `Option ${o.key}`, o.choices, cur, o.def !== null ? `default · ${o.def}` : "default", (v) => {
        const i = s.options.findIndex((x) => x.key === o.key);
        if (i >= 0) s.options.splice(i, 1);
        if (v !== "") s.options.push({ key: o.key, value: v });
        s.options.sort((a, b) => ctx.cat.options.findIndex((x) => x.key === a.key) - ctx.cat.options.findIndex((x) => x.key === b.key));
        ctx.changed();
      });
      const lab = el("span", "sqqb-kv__label", o.key);
      d.add(attachTooltip(lab, `${o.key} · ${o.entry.doc}`));
      const r = el("div", "sqqb-kv");
      r.append(lab, sel);
      return r;
    });
  },
};

const shapeCard: CardSpec = {
  title: "Shape",
  ref: "shape",
  body(ctx, d) {
    const s = ctx.state();
    const seg = d.own(
      Segmented({
        items: [
          { id: "", label: "default" },
          { id: "long", label: "long" },
          { id: "wide", label: "wide" },
        ],
        activeId: s.shape,
        size: "sm",
        onSelect: (v) => ((s.shape = v), ctx.changed()),
      }),
    );
    return [field("Layout", seg.el)];
  },
};

const rawCard: CardSpec = {
  title: "Raw stages",
  ref: "",
  visible: (s) => s.raw.length > 0,
  body(ctx, d) {
    const s = ctx.state();
    return [
      el("div", "sqqb-note", "Stages the guided cards do not cover, kept verbatim."),
      ...s.raw.map((r, i) => {
        const ti = textInput(d, r, `Raw stage ${i + 1}`, "stage", (v) => ((s.raw[i] = v), ctx.changed()));
        ti.el.classList.add("sqqb-grow");
        return row(
          ti.el,
          removeButton(d, `Remove raw stage ${i + 1}`, () => {
            s.raw.splice(i, 1);
            ctx.rebuild("raw");
          }),
        );
      }),
    ];
  },
};

export const CARDS: Readonly<Record<CardId, CardSpec>> = {
  universe: universeCard,
  let: letCard,
  where: whereCard,
  select: selectCard,
  group: groupCard,
  dates: datesCard,
  asof: asOfCard,
  order: orderCard,
  options: optionsCard,
  shape: shapeCard,
  raw: rawCard,
};

/** Dimmed descriptor after each stage title ("TITLE dimmed descriptor"). */
const CARD_DESC: Readonly<Record<CardId, string>> = {
  universe: "who is in the query",
  let: "named expressions",
  where: "row filters",
  select: "output columns",
  group: "one row per group",
  dates: "date axis",
  asof: "knowledge instant · required",
  order: "ranking and row cap",
  options: "output formatting",
  shape: "table layout",
  raw: "kept verbatim",
};

/** Structural count shown at the right of a stage header ("" = none shown). */
function cardCount(id: CardId, s: BuilderState): string {
  const n = (k: number, one: string, many: string): string => (k === 0 ? "none" : `${k} ${k === 1 ? one : many}`);
  if (id === "universe") return s.universeRaw !== null ? "expression" : n(s.universe.length, "term", "terms");
  if (id === "let") return n(s.lets.length, "binding", "bindings");
  if (id === "where") return n(s.wheres.length, "filter", "filters");
  if (id === "select") return n(s.selects.length, "item", "items");
  if (id === "group") return n(s.groupBy.length, "key", "keys");
  if (id === "raw") return n(s.raw.length, "stage", "stages");
  return "";
}

/** Renders one card frame (header + body) into `host`. */
export function renderCard(host: HTMLElement, id: CardId, ctx: CardCtx, d: Disposer): void {
  const spec = CARDS[id];
  host.hidden = spec.visible !== undefined && !spec.visible(ctx.state());
  if (host.hidden) {
    host.replaceChildren();
    return;
  }
  const head = el("div", "sqqb-card__head");
  const count = cardCount(id, ctx.state());
  head.append(el("span", "sq-label sqqb-card__title", spec.title), fullText(el("span", "sqqb-card__desc", CARD_DESC[id])), el("span", "sqqb-spacer"));
  if (count !== "") head.append(el("span", `sqqb-card__count${count === "none" ? " is-none" : ""}`, count));
  if (spec.add !== undefined) {
    const add = spec.add;
    const b = d.own(Button({ label: add.label, icon: "plus", variant: "ghost", size: "sm", title: `Add ${add.label.toLowerCase()}`, onClick: () => add.run(ctx) }));
    b.el.dataset["add"] = id;
    head.append(b.el);
  }
  if (spec.ref !== "") head.append(refButton(d, spec.ref, ctx.env));
  const body = el("div", "sqqb-card__body");
  body.append(...spec.body(ctx, d));
  host.replaceChildren(head, body);
  host.classList.toggle("is-empty", body.childElementCount === 0);
}
