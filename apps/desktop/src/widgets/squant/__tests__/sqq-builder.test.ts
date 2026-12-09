// @vitest-environment jsdom
// SPEC-0016 §4.10 / §7 M1 SQQ Builder: lists come from the catalog responses (an injected extra
// function appears without code change), stage edits re-emit SQQ text, Validate surfaces E301 and a
// query without as_of cannot be inserted or saved, Run preview renders ≤ 100 rows, the loader is
// tolerant, and a re-emit does bounded work (16 ms budget, A1.1 P-6 work-done bounds).
import { afterEach, describe, expect, it, vi } from "vitest";
import { createDemoSquantClient } from "../demo/client";
import type { FunctionEntry, FunctionsRegistry } from "../shared/dto";
import type { SquantClient } from "../shared/squant-client";
import type { SqqBuilderMount, SqqEnv } from "../sqq/api";
import { mountSqqBuilder } from "../sqq/builder";
import { buildCatalog } from "../sqq/catalog";
import { emitSqq, parseSqq } from "../sqq/model";
import { demoDatasets, demoFields, demoFunctions } from "../demo/fixtures";
import { until } from "./helpers";

const AS_OF = "2026-12-07T21:00:00Z";
const EXTRA_FN: FunctionEntry = {
  name: "ts.demo_extra",
  namespace: "ts",
  axis: "time",
  params: [
    { name: "x", type: "num", required: true, default: null, doc: "Input series." },
    { name: "w", type: "window", required: true, default: null, doc: "Trailing window." },
    { name: "min_obs", type: "int", required: false, default: "1", doc: "Minimum observations." },
  ],
  returns: "f64",
  alias_of: null,
  aliases: [],
  datasets: [],
  pit: "Window values as known at each evaluation date.",
  doc: "Injected fixture reducer proving the panels read the registry response.",
  examples: [{ sqq: "ts.demo_extra(px.close, 5B)", doc: "Fixture example." }],
};

/** Demo client whose `catalog.functions` response carries `EXTRA_FN`. */
function clientWithExtra(): SquantClient {
  const base = createDemoSquantClient({ stepMs: 0 });
  return {
    async control<T>(op: string, payload: unknown): Promise<T> {
      const res = await base.control<unknown>(op, payload);
      if (op !== "catalog.functions") return res as T;
      const reg = res as FunctionsRegistry;
      return { ...reg, entries: [...reg.entries, EXTRA_FN].sort((a, b) => (a.name < b.name ? -1 : 1)) } as T;
    },
    arrow: (op, payload) => base.arrow(op, payload),
    events: (fn) => base.events(fn),
  };
}

function env(client: SquantClient, project: string | null = "01JF8Z6N4QDEM0PR0JECT00001"): SqqEnv & { refs: string[] } {
  const refs: string[] = [];
  return { client, demo: true, refs, projectId: () => project ?? undefined, defaultAsOf: () => AS_OF, openInBuilder: () => undefined, openReference: (n) => refs.push(n) };
}

function type(input: HTMLInputElement, value: string): void {
  input.value = value;
  input.setSelectionRange(value.length, value.length);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

function key(target: HTMLElement, k: string): void {
  target.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
}

const byLabel = <T extends HTMLElement = HTMLInputElement>(root: ParentNode, label: string): T => {
  const n = [...root.querySelectorAll<T>("[aria-label]")].find((x) => x.getAttribute("aria-label") === label);
  if (n === undefined) throw new Error(`no control labelled ${label}`);
  return n;
};
const act = (root: HTMLElement, name: string): HTMLButtonElement => root.querySelector<HTMLButtonElement>(`[data-act="${name}"]`) as HTMLButtonElement;
const suggestions = (): string[] => [...document.querySelectorAll(".sqq-suggest__label")].map((n) => n.textContent ?? "");

async function mount(client: SquantClient = clientWithExtra(), opts: { noProject?: boolean } = {}): Promise<{ b: SqqBuilderMount; host: HTMLElement; e: ReturnType<typeof env> }> {
  const host = document.createElement("div");
  document.body.append(host);
  const e = opts.noProject === true ? env(client, null) : env(client);
  const b = mountSqqBuilder(host, e);
  await until(() => host.querySelector(".sqqb-card") !== null);
  return { b, host, e };
}

const QUERY = `universe members("IDX:DEMO50") | select c = px.close, z = xs.zscore(qual.roe, by = ref.sector) | as_of ${AS_OF} adjust raw`;

// Re-emit budget (SPEC-0016 §5: 16 ms per edit) as work-done bounds (A1.1 P-6; the timing proxy is
// perf/studio.perf.test.ts): a value edit re-emits the text without rebuilding any card.
/** Elements an expression edit may create (code view line + status), measured per edit. */
const BUILDER_EMIT_MAX_CREATES = 40;
/** Elements an expression edit may add inside the stage cards (none: cards are not rebuilt). */
const BUILDER_EMIT_CARD_NODES = 0;

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe("SQQ Builder (SPEC-0016 §4.10)", () => {
  it("mounts with the panel marker, stage cards in pipeline order and a default as_of", async () => {
    const { b, host } = await mount();
    expect(host.querySelector('[data-sq-panel="sqq-builder"]')).not.toBeNull();
    expect([...host.querySelectorAll<HTMLElement>(".sqqb-card")].filter((c) => !c.hidden).map((c) => c.dataset["card"])).toEqual(["universe", "let", "where", "select", "group", "dates", "asof", "order", "options", "shape"]);
    expect(b.text()).toBe(`universe members("")\n| as_of ${AS_OF}`);
    expect(host.querySelector(".sqqb .cm-editor")).not.toBeNull();
    expect(host.querySelector(".cm-content")?.textContent).toContain("universe members");
    b.focus();
    expect(host.contains(document.activeElement)).toBe(true);
  });

  it("function picker lists the registry response (an injected function appears without code change)", async () => {
    const { b, host } = await mount();
    const seg = [...host.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((x) => x.textContent === "Function") as HTMLButtonElement;
    seg.click();
    const picker = host.querySelector<HTMLInputElement>('input[data-picker="true"]') as HTMLInputElement;
    expect(picker.dataset["kind"]).toBe("function");
    type(picker, "demo_extra");
    expect(suggestions()).toContain("ts.demo_extra");
    // Browsing (↓ on an empty picker) lists every namespace group, ts first.
    type(picker, "");
    key(picker, "ArrowDown");
    const groups = [...document.querySelectorAll(".sqq-suggest__group")].map((g) => g.textContent);
    expect(groups.slice(0, 5)).toEqual(["ts", "xs", "scalar", "string", "date"]);
    // Pick it: the signature-driven form has x*, w*, min_obs; Add is disabled until required args exist.
    type(picker, "ts.demo_extra");
    key(picker, "Enter");
    expect(document.querySelector(".sqq-suggest")).toBeNull();
    const form = host.querySelector(".sqqb-form") as HTMLElement;
    expect([...form.querySelectorAll(".sqqb-form__label")].map((l) => l.textContent)).toEqual(["x*", "w*", "min_obs"]);
    const add = [...host.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent === "Add to select") as HTMLButtonElement;
    expect(add.disabled).toBe(true);
    type(byLabel(form, "x"), "px.close");
    type(byLabel(form, "w"), "5B");
    expect(host.querySelector(".sqqb-composer__preview")?.textContent).toBe("ts.demo_extra(px.close, 5B)");
    expect(add.disabled).toBe(false);
    type(byLabel(host, "Alias"), "dx");
    add.click();
    expect(b.text()).toContain("| select dx = ts.demo_extra(px.close, 5B)");
  });

  it("field picker lists catalog fields grouped by namespace with per-field parameter forms", async () => {
    const { b, host } = await mount();
    const picker = host.querySelector<HTMLInputElement>('input[data-picker="true"]') as HTMLInputElement;
    type(picker, "fa.rev");
    expect(suggestions()).toContain("fa.revenue");
    type(picker, "fa.revenue");
    key(picker, "Enter");
    const form = host.querySelector(".sqqb-form") as HTMLElement;
    expect([...form.querySelectorAll(".sqqb-form__label")].map((l) => l.textContent)).toEqual(["period", "offset", "fiscal", "year_end", "calendarize"]);
    // `period` has catalog choices → a kit Select.
    const period = byLabel<HTMLButtonElement>(form, "period");
    period.click();
    const fy = [...document.querySelectorAll<HTMLElement>(".ui-listbox__item")].find((o) => o.textContent === "FY") as HTMLElement;
    fy.click();
    type(byLabel(form, "offset"), "-1");
    expect(host.querySelector(".sqqb-composer__preview")?.textContent).toBe("fa.revenue(period = FY, offset = -1)");
    [...host.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent === "Add to select")?.click();
    expect(b.text()).toContain("select fa.revenue(period = FY, offset = -1)");
  });

  it("typing in an argument offers registry/catalog suggestions with a ? that opens the Reference", async () => {
    const { host, e } = await mount();
    const expr = byLabel(host, "Expression 1");
    type(expr, "xs.zsc");
    expect(suggestions()).toContain("xs.zscore");
    const help = [...document.querySelectorAll<HTMLButtonElement>(".sqq-suggest__help")].find((h) => h.getAttribute("aria-label") === "Reference: xs.zscore") as HTMLButtonElement;
    help.click();
    expect(e.refs).toEqual(["xs.zscore"]);
    type(expr, "xs.zsc");
    key(expr, "Enter");
    expect(expr.value).toBe("xs.zscore()");
    // Card-level ? buttons open the stage entries.
    [...host.querySelectorAll<HTMLButtonElement>(".sqqb-help")].find((h) => h.title === "Reference: dates")?.click();
    expect(e.refs).toContain("dates");
  });

  it("stage edits re-emit the SQQ text live", async () => {
    const { b, host } = await mount();
    b.load(QUERY);
    expect(b.text()).toBe(`universe members("IDX:DEMO50")\n| select c = px.close, z = xs.zscore(qual.roe, by = ref.sector)\n| as_of ${AS_OF} adjust raw`);
    type(byLabel(host, "Expression 1"), "px.open");
    expect(b.text()).toContain("select c = px.open, z = ");
    const idx = byLabel(host, "members index");
    type(idx, "IDX:OTHER");
    expect(b.text()).toContain('universe members("IDX:OTHER")');
    // Rule D1: a bare ticker is flagged (canonical literals only).
    type(idx, "ACME");
    expect(idx.closest(".ui-input")?.classList.contains("is-invalid")).toBe(true);
    type(idx, "IDX:DEMO50");
    // Dates, order/limit, shape and options cards.
    type(byLabel(host, "Date range"), "-1Y..0D");
    type(byLabel(host, "Limit"), "10");
    type(byLabel(host, "Order expression"), "c");
    [...host.querySelectorAll<HTMLButtonElement>('[data-card="shape"] .ui-seg__item')].find((x) => x.textContent === "long")?.click();
    byLabel<HTMLButtonElement>(host, "Option nulls").click();
    [...document.querySelectorAll<HTMLElement>(".ui-listbox__item")].find((o) => o.textContent === "drop_any")?.click();
    expect(b.text()).toBe(
      `universe members("IDX:DEMO50")\n| select c = px.open, z = xs.zscore(qual.roe, by = ref.sector)\n| dates -1Y..0D\n| as_of ${AS_OF} adjust raw\n| order c\n| limit 10\n| shape long\n| options nulls = drop_any`,
    );
    // Adding a universe term with a set operator.
    (host.querySelector('[data-add="universe"]') as HTMLButtonElement).click();
    type(byLabel(host, "ids id"), "FIGI:DMG00DEMO011, FIGI:DMG00DEMO022");
    expect(b.text()).toContain('universe members("IDX:DEMO50") + ids("FIGI:DMG00DEMO011", "FIGI:DMG00DEMO022")');
  });

  it("Validate surfaces E301 for a missing as_of and blocks Insert and Save", async () => {
    const write = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    const { b, host } = await mount();
    b.load('universe members("IDX:DEMO50") | select c = px.close');
    expect(b.text()).not.toContain("as_of");
    expect(act(host, "insert").disabled).toBe(true);
    expect(act(host, "save").disabled).toBe(true);
    expect((host.querySelector(".sqqb__e301") as HTMLElement).hidden).toBe(false);
    act(host, "validate").click();
    await until(() => host.querySelector('.sqqb-error[data-code="E301"]') !== null);
    expect(host.querySelector(".sqqb__status")?.textContent).toMatch(/error/);
    act(host, "insert").click();
    expect(write).not.toHaveBeenCalled();
    // Restoring the project as_of unblocks both; Insert writes the text (write-only clipboard).
    [...host.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent === "Use project as_of")?.click();
    expect(b.text()).toContain(`| as_of ${AS_OF}`);
    expect(act(host, "insert").disabled).toBe(false);
    expect(act(host, "save").disabled).toBe(false);
    act(host, "insert").click();
    expect(write).toHaveBeenCalledWith(b.text());
    act(host, "validate").click();
    await until(() => /^Valid ·/.test(host.querySelector(".sqqb__status")?.textContent ?? ""));
    expect(host.querySelector(".sqqb-error")).toBeNull();
  });

  it("N3: the default empty universe is never valid: message shown, Validate fails locally, Insert/Save/Run off until filled", async () => {
    const client = clientWithExtra();
    const spy = vi.spyOn(client, "control");
    const { b, host } = await mount(client);
    expect(b.text()).toBe(`universe members("")\n| as_of ${AS_OF}`);
    const notice = host.querySelector<HTMLElement>("[data-sqq-no-universe]") as HTMLElement;
    expect(notice.hidden).toBe(false);
    expect(notice.textContent).toContain("No universe yet.");
    expect(act(host, "insert").disabled).toBe(true);
    expect(act(host, "save").disabled).toBe(true);
    expect(act(host, "run").disabled).toBe(true);
    act(host, "validate").click();
    await until(() => host.querySelector(".sqqb__status")?.getAttribute("data-kind") === "error");
    expect(host.querySelector(".sqqb__status")?.textContent).not.toMatch(/^Valid/);
    expect(spy).not.toHaveBeenCalledWith("query.compile", expect.anything());
    type(byLabel(host, "members index"), "IDX:DEMO50");
    expect(b.text()).toContain('universe members("IDX:DEMO50")');
    expect(notice.hidden).toBe(true);
    expect(act(host, "insert").disabled).toBe(false);
    expect(act(host, "save").disabled).toBe(false);
    act(host, "validate").click();
    await until(() => /^Valid ·/.test(host.querySelector(".sqqb__status")?.textContent ?? ""));
  });

  it("I6: focus() before the catalog arrives lands inside the Builder once the cards exist", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const b = mountSqqBuilder(host, env(clientWithExtra()));
    b.focus();
    expect(host.contains(document.activeElement)).toBe(false);
    await until(() => host.querySelector(".sqqb-card") !== null);
    await until(() => host.querySelector(".sqqb")?.contains(document.activeElement) === true);
    expect((document.activeElement as HTMLElement).getAttribute("aria-label")).toBe("members index");
    b.unmount();
  });

  it("Validate highlights the error span in the code view", async () => {
    const { b, host } = await mount();
    b.load(`universe members("IDX:DEMO50") | select c = px.nope | as_of ${AS_OF}`);
    act(host, "validate").click();
    await until(() => host.querySelector('.sqqb-error[data-code="E221"]') !== null);
    await until(() => host.querySelector(".cm-content .sqq-err") !== null);
    expect(host.querySelector(".cm-content .sqq-err")?.textContent).toBe("px.nope");
  });

  it("Save as… calls studio.query.save with the project and is disabled without one", async () => {
    const client = clientWithExtra();
    const spy = vi.spyOn(client, "control");
    const { b, host } = await mount(client);
    b.load(QUERY);
    act(host, "save").click();
    const path = byLabel(host, "Save path");
    expect(path.value).toBe("queries/c.sqq");
    [...host.querySelectorAll<HTMLButtonElement>(".sqqb__save button")].find((x) => x.textContent === "Save")?.click();
    await until(() => /^Saved/.test(host.querySelector(".sqqb__status")?.textContent ?? ""));
    expect(spy).toHaveBeenCalledWith("studio.query.save", { project_id: "01JF8Z6N4QDEM0PR0JECT00001", path: "queries/c.sqq", text: b.text() });
    const noProject = await mount(clientWithExtra(), { noProject: true });
    noProject.b.load(QUERY);
    expect(act(noProject.host, "save").disabled).toBe(true);
    expect(act(noProject.host, "insert").disabled).toBe(false);
  });

  it("Run preview renders the Arrow result in a kit DataTable with at most 100 rows", async () => {
    const client = clientWithExtra();
    const spy = vi.spyOn(client, "arrow");
    const { b, host } = await mount(client);
    b.load(QUERY);
    act(host, "run").click();
    await until(() => host.querySelector(".sqqb__preview .ui-table__row") !== null);
    const rows = host.querySelectorAll(".sqqb__preview .ui-table__row").length;
    expect(rows).toBeGreaterThan(0);
    expect(rows).toBeLessThanOrEqual(100);
    expect(spy).toHaveBeenCalledWith("query.run", { text: b.text(), limit: 100 });
    expect([...host.querySelectorAll(".sqqb__preview .ui-table__th")].map((h) => h.textContent)).toEqual(["date", "figi", "c", "z"]);
    expect(host.querySelector(".sqqb__preview-count")?.textContent).toMatch(/rows · Demo data$/);
  });

  it("load() is tolerant: unknown or unparsable stages stay as raw stages", async () => {
    const { b, host } = await mount();
    b.load(`universe (members("IDX:DEMO50") & ids("FIGI:DMG00DEMO011")) | select x = px.close | explode now | as_of ${AS_OF}`);
    expect((host.querySelector('[data-card="raw"]') as HTMLElement).hidden).toBe(false);
    expect(byLabel(host, "Raw stage 1").value).toBe("explode now");
    expect(byLabel(host, "Universe expression").value).toBe('(members("IDX:DEMO50") & ids("FIGI:DMG00DEMO011"))');
    expect(b.text()).toBe(`universe (members("IDX:DEMO50") & ids("FIGI:DMG00DEMO011"))\n| select x = px.close\n| as_of ${AS_OF}\n| explode now`);
  });

  it("load() before the catalog arrives is applied once it loads; unmount destroys the code view", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const b = mountSqqBuilder(host, env(clientWithExtra()));
    b.load(QUERY);
    expect(b.text()).toBe(QUERY);
    await until(() => host.querySelector(".sqqb-card") !== null);
    expect(b.text()).toContain("| select c = px.close");
    b.setVisible(false);
    expect((host.querySelector(".sqqb") as HTMLElement).hidden).toBe(true);
    b.unmount();
    expect(host.querySelector(".cm-editor")).toBeNull();
    expect(host.childElementCount).toBe(0);
  });

  it(`Builder re-emit on edit: 200 edits, each ≤ ${BUILDER_EMIT_MAX_CREATES} elements created and no card rebuilt`, async () => {
    const { b, host } = await mount();
    b.load(QUERY);
    const input = byLabel(host, "Expression 1");
    const cards = [...host.querySelectorAll(".sqqb-card")];
    const mo = new MutationObserver(() => undefined);
    mo.observe(host, { childList: true, subtree: true });
    const create = vi.spyOn(document, "createElement");
    for (let i = 0; i < 200; i += 1) {
      create.mockClear();
      mo.takeRecords();
      const v = `ts.avg(px.close, ${(i % 60) + 2}B)`;
      type(input, v);
      expect(b.text(), v).toContain(`c = ${v}`);
      expect(create.mock.calls.length, v).toBeLessThanOrEqual(BUILDER_EMIT_MAX_CREATES);
      let inCards = 0;
      for (const rec of mo.takeRecords()) if ((rec.target as Element).closest?.(".sqqb-card") != null) inCards += rec.addedNodes.length;
      expect(inCards, v).toBeLessThanOrEqual(BUILDER_EMIT_CARD_NODES);
    }
    // The same card elements, still focused on the edited input.
    expect([...host.querySelectorAll(".sqqb-card")]).toEqual(cards);
    expect(document.activeElement === input || host.contains(input)).toBe(true);
    create.mockRestore();
    mo.disconnect();
    b.unmount();
  });
});

describe("Builder model (emit ⇄ load)", () => {
  const cat = buildCatalog(demoFunctions(), demoFields(), demoDatasets());
  it("round-trips the reference queries through the stage state", () => {
    const queries = [
      QUERY,
      `universe screen(members("IDX:DEMO50"), mkt.market_cap > 1bn) | let m = ts.ret(63) | where m > 0 | select m, cap = mkt.market_cap(currency = "USD", scale = bn) | as_of ${AS_OF} adjust raw | order cap desc | limit 10`,
      `universe holdings("ODI:DEMOFUND01", at = -1M) | select w = xs.sum(member.weight) | group by s = ref.sector | dates -1Y..0D freq Q fill prev | as_of ${AS_OF} pit fixed`,
      `universe all(asset_class = "equity", country = ("BR", "US")) | select n = ref.name | as_of ${AS_OF} adjust raw currency "USD" | options nulls = drop_any, scale = m`,
    ];
    for (const q of queries) {
      const s = parseSqq(q, cat.universeSigs);
      expect(s.raw, q).toEqual([]);
      expect(s.universeRaw, q).toBeNull();
      const text = emitSqq(s, cat.universeSigs);
      expect(text.replace(/\n\| /g, " | "), q).toBe(q);
      expect(emitSqq(parseSqq(text, cat.universeSigs), cat.universeSigs)).toBe(text);
    }
  });
});
