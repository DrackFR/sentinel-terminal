// @vitest-environment jsdom
// SPEC-0015 §4.5.2 A1.1 (P-2) / SPEC-0016 §7: the demo `squant.functions.v1` fixture uses only the
// frozen vocabulary that PR #82's registry emits — param `type`, `returns`, `axis`, `namespace` from
// closed lists, param objects with exactly the keys name/type/required/default/doc, no variadic
// marker, no enumerated-choice field (allowed values are stated in the param's doc). The Builder maps
// every type to a control and renders an unknown type as free text (validated by query.compile),
// never as an error; the Reference shows it as text.
import { afterEach, describe, expect, it } from "vitest";
import { createDemoSquantClient } from "../demo/client";
import { demoDatasets, demoFields, demoFunctions } from "../demo/fixtures";
import type { FunctionEntry, FunctionsRegistry } from "../shared/dto";
import type { SquantClient } from "../shared/squant-client";
import type { SqqEnv } from "../sqq/api";
import { mountSqqBuilder } from "../sqq/builder";
import { buildCatalog, docChoices } from "../sqq/catalog";
import { mountSqqReference } from "../sqq/reference";
import { until } from "./helpers";

afterEach(() => document.body.replaceChildren());

// The lists exactly as SPEC-0015 §4.5.2 (A1.1, P-2) states them.
const PARAM_TYPES = ["num", "any", "bool", "utf8", "date", "int", "f64", "window", "reducer", "by", "string", "universe", "predicate", "dbound", "syntax", "word"];
const RETURNS = ["f64", "i64", "bool", "utf8", "date", "timestamp", "universe", "stage"];
const SAME_AS_ARG = /^same_as_arg\((\d+)\)$/;
const AXES = ["time", "cross_section", "scalar", "lookup", "universe", "stage", "output_option", "meta"];
const NAMESPACES = ["ts", "xs", "scalar", "string", "date", "lookup", "universe", "stage", "option", "meta"];
const PARAM_KEYS = ["name", "type", "required", "default", "doc"];

describe("squant.functions.v1 demo fixture: frozen vocabulary (SPEC-0015 A1.1, P-2)", () => {
  const reg = demoFunctions();

  it("every namespace, axis, returns and param type is in its closed list", () => {
    const bad: string[] = [];
    for (const e of reg.entries) {
      if (!NAMESPACES.includes(e.namespace)) bad.push(`${e.name} namespace ${e.namespace}`);
      if (!AXES.includes(e.axis)) bad.push(`${e.name} axis ${e.axis}`);
      const same = SAME_AS_ARG.exec(e.returns);
      if (same !== null) {
        if (Number(same[1]) >= e.params.length) bad.push(`${e.name} returns ${e.returns}: no param ${same[1]}`);
      } else if (!RETURNS.includes(e.returns)) bad.push(`${e.name} returns ${e.returns}`);
      for (const p of e.params) if (!PARAM_TYPES.includes(p.type)) bad.push(`${e.name}.${p.name} type ${p.type}`);
    }
    expect(bad).toEqual([]);
    // The enumeration covers what the fixture uses: every list value the fixture needs is there.
    const used = new Set(reg.entries.flatMap((e) => e.params.map((p) => p.type)));
    expect([...used].filter((t) => !PARAM_TYPES.includes(t))).toEqual([]);
  });

  it("param objects have exactly the v1 keys; no variadic marker, no choice field, no enum(...) type", () => {
    const bad: string[] = [];
    for (const e of reg.entries)
      for (const p of e.params) {
        const keys = Object.keys(p);
        if (keys.join(",") !== PARAM_KEYS.join(",")) bad.push(`${e.name}.${p.name} keys ${keys.join(",")}`);
        if (/\.\.\.|…/.test(p.name) || /\.\.\.|…/.test(p.type)) bad.push(`${e.name}.${p.name} variadic marker`);
        if (/^enum\(/.test(p.type)) bad.push(`${e.name}.${p.name} enum type`);
        if (typeof p.required !== "boolean") bad.push(`${e.name}.${p.name} required`);
        if (p.default !== null && typeof p.default !== "string") bad.push(`${e.name}.${p.name} default`);
      }
    expect(bad).toEqual([]);
  });

  it("enum-like params state their allowed values in `doc`; the Builder reads them from there", () => {
    const cat = buildCatalog(reg, demoFields(), demoDatasets());
    // Every `word` / `reducer` param lists at least two values in its doc (or its option entry's doc).
    const silent: string[] = [];
    for (const e of reg.entries)
      for (const p of e.params) if ((p.type === "word" || p.type === "reducer") && docChoices(p.doc).length < 2 && docChoices(e.doc).length < 2) silent.push(`${e.name}.${p.name}`);
    expect(silent).toEqual([]);
    expect(cat.options.find((o) => o.key === "nulls")?.choices).toEqual(["keep", "drop_empty_rows", "drop_any"]);
    expect(cat.options.find((o) => o.key === "scale")?.choices).toEqual(["none", "k", "m", "bn", "tn"]);
    expect(docChoices(reg.entries.find((e) => e.name === "rolling")?.params.find((p) => p.name === "R")?.doc ?? "")).toContain("cagr");
    // The registry's own spellings (values in the option entry's doc) parse the same way.
    expect(docChoices("keep | drop_empty_rows | drop_any.")).toEqual(["keep", "drop_empty_rows", "drop_any"]);
    expect(docChoices("none | meta: adds every legal accessor of each bare field item.")).toEqual(["none", "meta"]);
    expect(docChoices("date_id | id_date (id_date conflicts with an order stage).")).toEqual(["date_id", "id_date"]);
    expect(docChoices("avg, sum, min, max, median, std, var, skew, kurt, first, last, count, product, cagr")).toHaveLength(14);
    expect(docChoices("Two or more values.")).toEqual([]);
    expect(docChoices("option value")).toEqual([]);
  });
});

// ---- Unknown types render as free text ----

const ODD_FN: FunctionEntry = {
  name: "ts.demo_odd",
  namespace: "ts",
  axis: "time",
  params: [
    { name: "x", type: "num", required: true, default: null, doc: "Input series." },
    { name: "mode", type: "fancy_new_type", required: true, default: null, doc: "A parameter of a type this build does not know." },
  ],
  returns: "f64",
  alias_of: null,
  aliases: [],
  datasets: [],
  pit: "Window values as known at each evaluation date.",
  doc: "Fixture entry with an unknown param type (a newer registry version).",
  examples: [{ sqq: "ts.demo_odd(px.close, 3)", doc: "Fixture example." }],
};
const ODD_CTOR: FunctionEntry = {
  name: "odd_universe",
  namespace: "universe",
  axis: "universe",
  params: [{ name: "spec", type: "fancy_new_type", required: true, default: null, doc: "Unknown kind." }],
  returns: "universe",
  alias_of: null,
  aliases: [],
  datasets: [],
  pit: "Members valid at each evaluation date.",
  doc: "Fixture universe constructor with an unknown param type.",
  examples: [{ sqq: 'universe odd_universe(abc) | select c = px.close | as_of 2026-12-07T21:00:00Z adjust raw', doc: "Fixture example." }],
};

function clientWithOdd(): SquantClient {
  const base = createDemoSquantClient({ stepMs: 0 });
  return {
    async control<T>(op: string, payload: unknown): Promise<T> {
      const res = await base.control<unknown>(op, payload);
      if (op !== "catalog.functions") return res as T;
      const r = res as FunctionsRegistry;
      return { ...r, entries: [...r.entries, ODD_FN, ODD_CTOR].sort((a, b) => (a.name < b.name ? -1 : 1)) } as T;
    },
    arrow: (op, payload) => base.arrow(op, payload),
    events: (fn) => base.events(fn),
  };
}

function env(client: SquantClient): SqqEnv {
  return { client, demo: true, projectId: () => "p1", defaultAsOf: () => "2026-12-07T21:00:00Z", openInBuilder: () => undefined, openReference: () => undefined };
}
function type(input: HTMLInputElement, value: string): void {
  input.value = value;
  input.setSelectionRange(value.length, value.length);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}
const byLabel = (root: ParentNode, label: string): HTMLInputElement => {
  const n = [...root.querySelectorAll<HTMLInputElement>("[aria-label]")].find((x) => x.getAttribute("aria-label") === label);
  if (n === undefined) throw new Error(`no control labelled ${label}`);
  return n;
};

describe("unknown param types (a newer registry) render as free text", () => {
  it("Builder: the function form shows a text input for the unknown type and emits what was typed", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const b = mountSqqBuilder(host, env(clientWithOdd()));
    await until(() => host.querySelector(".sqqb-card") !== null);
    ([...host.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((x) => x.textContent === "Function") as HTMLButtonElement).click();
    const picker = host.querySelector<HTMLInputElement>('input[data-picker="true"]') as HTMLInputElement;
    type(picker, "ts.demo_odd");
    picker.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    const form = host.querySelector(".sqqb-form") as HTMLElement;
    expect([...form.querySelectorAll(".sqqb-form__label")].map((l) => l.textContent)).toEqual(["x*", "mode*"]);
    const mode = byLabel(form, "mode");
    expect(mode.tagName).toBe("INPUT");
    expect(mode.placeholder).toBe("fancy_new_type");
    expect([...form.querySelectorAll(".sqqb-form__type")].map((t) => t.textContent)).toEqual(["num", "fancy_new_type"]);
    type(byLabel(form, "x"), "px.close");
    type(mode, "3");
    expect(host.querySelector(".sqqb-composer__preview")?.textContent).toBe("ts.demo_odd(px.close, 3)");
    // A universe constructor with an unknown param type: a plain text input, written as typed.
    b.load('universe odd_universe(abc) | select c = px.close | as_of 2026-12-07T21:00:00Z adjust raw');
    const arg = byLabel(host, "odd_universe spec");
    expect(arg.value).toBe("abc");
    type(arg, "xyz");
    expect(b.text()).toContain("universe odd_universe(xyz)");
    b.unmount();
  });

  it("Reference: the unknown type is listed as text in the signature and the parameter table", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const r = mountSqqReference(host, env(clientWithOdd()));
    await until(() => host.querySelector(".sqqr__list .ui-table") !== null);
    r.show("ts.demo_odd");
    await until(() => host.querySelector(".sqqr__sig") !== null);
    expect(host.querySelector(".sqqr__sig")?.textContent).toBe("ts.demo_odd(x: num, mode: fancy_new_type) → f64");
    expect([...host.querySelectorAll(".sqqr__params .sqqr__type")].map((t) => t.textContent)).toEqual(["num", "fancy_new_type"]);
    r.unmount();
  });
});
