// @vitest-environment jsdom
// SPEC-0016 §7 M1 dot-app host: `.VOLARB figi=…` on a fixture registration mounts the host, renders
// the generated control bar, runs and renders Table/TimeSeries/Kpi/Text; unknown kinds show
// "renderer unavailable"; Text never uses innerHTML; unmount cancels the run; accordion groups,
// run_label, progress "n/N completed" with Cancel, output tabs and select_param re-runs; (A1.1, P-1)
// the output metadata contract: oversized / unparsable / mistyped values are treated as absent.
import { adaptShell } from "../shared/host";
import { afterEach, describe, expect, it, vi } from "vitest";
import { buildRegistry } from "../../../registry/bootstrap";
import type { WidgetRegistration } from "../../../registry/contracts";
import { createMemoryPersistence } from "../../../shell/persistence";
import { Shell } from "../../../shell/Shell";
import { type AppDescription, type DotWidgetSpec, JOB_TOPICS, META_MAX_BYTES, type OutputKind, type OutputRenderer } from "../apps/contracts";
import { mountDotApp } from "../apps/host";
import { findRenderer } from "../apps/renderers";
import type { PickedClient } from "../shared/client";
import type { SquantClient, SquantEvent } from "../shared/squant-client";
import { buildArrow, f64, utf8 } from "../demo/arrow";
import { demoPicked, fakeHost, flush, mountCtx, until } from "./helpers";

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe("dot-app host", () => {
  it("typing `.VOLARB figi=FIGI:BBG000B9XRY4` on a fixture registration mounts the host and renders all outputs", async () => {
    const picked = demoPicked();
    const runs: unknown[] = [];
    const orig = picked.client.control.bind(picked.client);
    picked.client.control = (<T>(op: string, payload: unknown): Promise<T> => {
      if (op === "studio.app.run") runs.push(payload);
      return orig<T>(op, payload);
    }) as typeof picked.client.control;
    const reg: WidgetRegistration = { codes: [".VOLARB"], title: "Fixture app", supportedAssetClasses: [], mount: (c, ctx) => mountDotApp(c, adaptShell(c, ctx), { client: picked }) };
    const root = document.createElement("div");
    document.body.append(root);
    const shell = new Shell(root, { registry: buildRegistry({}, { "../widgets/fixture/index.ts": { WIDGET_REGISTRATIONS: [reg] } }), persistence: createMemoryPersistence(), clock: false, autosave: false });
    expect(shell.executeInput(".VOLARB figi=FIGI:BBG000B9XRY4")).toBeUndefined();
    const body = (): HTMLElement => root.querySelector<HTMLElement>(".panel__body") as HTMLElement;
    await until(() => body().querySelector('[data-output="note"] .sq-out-text__p') !== null);
    expect(body().querySelector(".sq-cbar")).not.toBeNull();
    expect(body().querySelector('[data-param="window"]')).not.toBeNull();
    expect((runs[0] as { params: Record<string, unknown> }).params["figi"]).toBe("FIGI:BBG000B9XRY4");
    expect(body().querySelector('[data-output="vols"] [role="table"]')).not.toBeNull();
    expect(body().querySelector('[data-output="summary"] .ui-stat')).not.toBeNull();
    expect(body().querySelector('[data-output="history"] .sq-out__body')?.childElementCount).toBeGreaterThan(0);
    // Text renders literally: the fixture paragraph contains markup that must stay text.
    const note = body().querySelector('[data-output="note"]') as HTMLElement;
    expect(note.querySelector("b")).toBeNull();
    expect(note.textContent).toContain("<b>Not HTML</b>");
    expect(body().querySelector(".sq-app__prov")?.textContent).toContain("VOLARB@1.2.0");
    shell.destroy();
  });

  it("shows 'renderer unavailable · N rows' for a kind without a renderer", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const ctx = mountCtx(".EARNMON");
    const m = mountDotApp(host, adaptShell(host, ctx), { client: demoPicked() });
    await until(() => host.querySelector('[data-output="bubble"] .sq-out__unavailable') !== null);
    expect(host.querySelector('[data-output="bubble"]')?.textContent).toMatch(/renderer unavailable\s*· \d+ rows/);
    m.unmount();
  });

  it("generated control bar: accordion groups, run_label, demo data and output tabs through the Panel Host API", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const m = mountDotApp(box, adaptShell(box, mountCtx(".FSCORE")), { client: demoPicked() });
    await until(() => box.querySelector('[data-output="final"] [role="table"]') !== null);
    expect(h.calls.demo).toContain(true);
    expect(box.querySelector('[data-sq-action="run"]')?.textContent).toBe("Refresh");
    expect([...box.querySelectorAll(".sq-accordion__title")].map((e) => e.textContent)).toEqual(["Factor settings"]);
    const tabs = h.calls.tabs.at(-1);
    expect(tabs?.tabs.map((t) => t.label)).toEqual(["Final score", "Quantitative score", "Security detail"]);
    h.select("Security detail");
    expect((box.querySelector('[data-view="Security detail"]') as HTMLElement).hidden).toBe(false);
    expect((box.querySelector('[data-view="Final score"]') as HTMLElement).hidden).toBe(true);
    m.unmount();
    h.unregister();
  });

  it("progress 'n/N completed' with Cancel; Cancel stops the run; unmount cancels the run in flight", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const picked = demoPicked(20);
    const cancels: string[] = [];
    const orig = picked.client.control.bind(picked.client);
    picked.client.control = (<T>(op: string, payload: unknown): Promise<T> => {
      if (op === "studio.job.cancel") cancels.push((payload as { run_id: string }).run_id);
      return orig<T>(op, payload);
    }) as typeof picked.client.control;
    const m = mountDotApp(box, adaptShell(box, mountCtx(".OSCBT")), { client: picked });
    await until(() => /^\d+\/\d+ completed$/.test(box.querySelector(".sq-progress__text")?.textContent ?? ""));
    expect((box.querySelector('[data-sq-action="cancel"]') as HTMLElement).hidden).toBe(false);
    expect(box.querySelector('[data-sq-action="run"]')?.textContent).toBe("GO");
    // Cancel stops the run in flight.
    (box.querySelector('[data-sq-action="cancel"]') as HTMLButtonElement).click();
    await until(() => cancels.length === 1);
    expect((box.querySelector('[data-sq-action="cancel"]') as HTMLElement).hidden).toBe(true);
    // Start again, then unmount while running: the run is cancelled.
    (box.querySelector('[data-sq-action="run"]') as HTMLButtonElement).click();
    await until(() => /^\d+\/\d+ completed$/.test(box.querySelector(".sq-progress__text")?.textContent ?? "") && !(box.querySelector('[data-sq-action="cancel"]') as HTMLElement).hidden);
    m.unmount();
    await flush();
    expect(cancels.length).toBe(2);
  });

  it("Text never uses innerHTML", async () => {
    const spy = vi.spyOn(Element.prototype, "innerHTML", "set");
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountDotApp(box, adaptShell(box, mountCtx(".VOLARB")), { client: demoPicked() });
    await until(() => box.querySelector(".sq-out-text__p") !== null);
    expect(spy).not.toHaveBeenCalled();
    m.unmount();
  });

  it("20 mount/unmount cycles leave no DOM, listeners or runs behind", async () => {
    const picked = demoPicked();
    let disposed = 0;
    let created = 0;
    const counting = (kind: OutputKind): OutputRenderer | undefined => {
      const real = findRenderer(kind);
      if (real === undefined) return undefined;
      return {
        kind,
        render(c, a, o, s) {
          created += 1;
          const h = real.render(c, a, o, s);
          return { ...h, dispose: () => (disposed += 1, h.dispose()) };
        },
      };
    };
    for (let i = 0; i < 20; i += 1) {
      const box = document.createElement("div");
      document.body.append(box);
      const m = mountDotApp(box, adaptShell(box, mountCtx(".VOLARB")), { client: picked, renderers: counting });
      await until(() => box.querySelector(".sq-out-text__p") !== null);
      m.unmount();
      expect(box.childElementCount).toBe(0);
      box.remove();
    }
    expect(created).toBeGreaterThan(0);
    expect(disposed).toBe(created);
  });
});

describe("select_param re-runs (one run in flight)", () => {
  it("a second row click cancels the first run and only the second run's outputs render", { timeout: 30_000 }, async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const picked = demoPicked();
    const started: { id: string; params: Record<string, unknown> }[] = [];
    const cancels: string[] = [];
    const fetched: string[] = [];
    const origControl = picked.client.control.bind(picked.client);
    picked.client.control = (async <T>(op: string, payload: unknown): Promise<T> => {
      if (op === "studio.job.cancel") cancels.push((payload as { run_id: string }).run_id);
      const res = await origControl<T>(op, payload);
      if (op === "studio.app.run") started.push({ id: (res as unknown as { run_id: string }).run_id, params: (payload as { params: Record<string, unknown> }).params });
      return res;
    }) as typeof picked.client.control;
    const origArrow = picked.client.arrow.bind(picked.client);
    picked.client.arrow = ((op: string, payload: unknown): Promise<ArrayBuffer> => {
      if (op === "studio.app.output") fetched.push((payload as { run_id: string }).run_id);
      return origArrow(op, payload);
    }) as typeof picked.client.arrow;
    const m = mountDotApp(box, adaptShell(box, mountCtx(".FSCORE")), { client: picked });
    await until(() => box.querySelectorAll('[data-output="final"] .ui-table__row').length > 3 && box.querySelector("[data-busy]") === null);
    const initialRuns = started.length;
    fetched.length = 0;
    const rows = [...box.querySelectorAll<HTMLElement>('[data-output="final"] .ui-table__row')];
    const [keyA, keyB] = [rows[1]?.dataset["key"] ?? "", rows[2]?.dataset["key"] ?? ""];
    const row = (k: string): HTMLElement => box.querySelector(`[data-output="final"] .ui-table__row[data-key="${k}"]`) as HTMLElement;
    // Two clicks in the same task: the first run is still in flight when the second starts.
    row(keyA).click();
    row(keyB).click();
    await until(() => started.length >= initialRuns + 2 && box.querySelector("[data-busy]") === null);
    await until(() => fetched.length > 0 && box.querySelector("[data-busy]") === null);
    const first = started[initialRuns] as { id: string };
    const second = started[initialRuns + 1] as { id: string; params: Record<string, unknown> };
    expect(cancels).toContain(first.id);
    expect(second.params["security"]).toBe(keyB);
    expect(new Set(fetched)).toEqual(new Set([second.id]));
    m.unmount();
  });
});

// ---- (A1.1, P-1) output metadata contract ----

/** A one-app client: `describe` returns `spec`, a run finishes at once with the given outputs. */
function metaClient(spec: DotWidgetSpec, outputs: Readonly<Record<string, ArrayBuffer>>): PickedClient {
  let listener: ((e: SquantEvent) => void) | undefined;
  let seq = 0;
  const client: SquantClient = {
    async control<T>(op: string): Promise<T> {
      if (op === "studio.app.describe") {
        const d: AppDescription = { name: spec.name, title: spec.title, version: "1.0.0", kind: "dot", origin: "local", pit: "unverified", signature: "unsigned", versions: ["1.0.0"], last_run: null, schedule: null, hidden: false, commit: "abcdef0123", env_fingerprint: "0123456789ab", spec };
        return d as T;
      }
      if (op === "studio.app.run") {
        seq += 1;
        const run_id = `m-${seq}`;
        setTimeout(() => listener?.({ topic: JOB_TOPICS.finished, payload: { run_id, status: "ok", outputs: spec.outputs.map((o) => ({ id: o.id, kind: o.kind, rows: 2 })) } }), 0);
        return { run_id } as T;
      }
      return {} as T;
    },
    async arrow(_op: string, payload: unknown): Promise<ArrayBuffer> {
      const id = (payload as { output_id: string }).output_id;
      const buf = outputs[id];
      if (buf === undefined) throw new Error(id);
      return buf;
    },
    async events(cb) {
      listener = cb;
      return async () => {
        listener = undefined;
      };
    },
  };
  return { client, demo: false };
}

const tableArrow = (extra: Readonly<Record<string, string>>): ArrayBuffer =>
  buildArrow({ id: utf8(["a", "b"]), v: f64([0.12, -0.3]) }, { asOf: "2026-12-07T21:00:00Z", queryHash: "q0123456789", key: "id", extra });

describe("output metadata contract (A1.1, P-1)", () => {
  const spec = (outputs: readonly string[]): DotWidgetSpec => ({
    name: "METAFIX",
    title: "Metadata fixture",
    params: [{ id: "pick", label: "Pick", kind: { Text: { max_len: 64 } }, default_json: null, required: false }],
    outputs: outputs.map((id) => ({ id, kind: "Table" as const, title: `Output ${id}`, select_param: "pick" })),
    refresh: "Manual",
  });

  async function mountWith(outputs: Readonly<Record<string, ArrayBuffer>>): Promise<{ box: HTMLElement; seen: Map<string, Readonly<Record<string, unknown>>>; unmount(): void }> {
    const box = document.createElement("div");
    document.body.append(box);
    const seen = new Map<string, Readonly<Record<string, unknown>>>();
    const renderers = (kind: OutputKind): OutputRenderer | undefined => {
      const real = findRenderer(kind);
      if (real === undefined) return undefined;
      return {
        kind,
        render(c, a, o, s) {
          seen.set(c.closest<HTMLElement>("[data-output]")?.dataset["output"] ?? "", o);
          return real.render(c, a, o, s);
        },
      };
    };
    const m = mountDotApp(box, adaptShell(box, mountCtx(".METAFIX")), { client: metaClient(spec(Object.keys(outputs)), outputs), renderers });
    await until(() => Object.keys(outputs).every((id) => /rows/.test(box.querySelector(`[data-output="${id}"] .sq-out__meta`)?.textContent ?? "")));
    return { box, seen, unmount: () => m.unmount() };
  }
  const cells = (box: HTMLElement, id: string): string[] => [...box.querySelectorAll(`[data-output="${id}"] .ui-table__row`)].map((r) => r.children[1]?.textContent ?? "");
  const sub = (box: HTMLElement, id: string): HTMLElement => box.querySelector(`[data-output="${id}"] .sq-out__sub`) as HTMLElement;

  it("an oversized, non-object or unparsable squant.render is treated as absent (spec options still apply)", async () => {
    const pct = JSON.stringify({ columns: { v: { format: "pct" } } });
    const big = JSON.stringify({ columns: { v: { format: "pct" } }, pad: "x".repeat(META_MAX_BYTES["squant.render"]) }).slice(0, META_MAX_BYTES["squant.render"] + 1);
    const atLimit = `${pct}${" ".repeat(META_MAX_BYTES["squant.render"] - pct.length)}`;
    const { box, seen, unmount } = await mountWith({
      ok: tableArrow({ "squant.render": pct }),
      limit: tableArrow({ "squant.render": atLimit }),
      big: tableArrow({ "squant.render": `${atLimit} ` }),
      big2: tableArrow({ "squant.render": big }),
      array: tableArrow({ "squant.render": JSON.stringify([1, 2]) }),
      text: tableArrow({ "squant.render": JSON.stringify("pct") }),
      broken: tableArrow({ "squant.render": "{ columns: " }),
    });
    expect(new TextEncoder().encode(`${atLimit} `).length).toBe(16 * 1024 + 1);
    expect(cells(box, "ok")).toEqual(["12.00%", "−30.00%"]);
    expect(cells(box, "limit")).toEqual(["12.00%", "−30.00%"]);
    for (const id of ["big", "big2", "array", "text", "broken"]) {
      // Absent: the renderer receives only the host's own options (none here), and still renders.
      expect(seen.get(id), id).toEqual({});
      expect(cells(box, id), id).toEqual(["0.12", "−0.30"]);
    }
    unmount();
  });

  it("squant.effective_params that is not an object of strings is treated as absent", async () => {
    const good = await mountWith({ o: tableArrow({ "squant.effective_params": JSON.stringify({ pick: "b" }) }) });
    expect(good.box.querySelector('[data-param="pick"] .sq-cbar__auto')?.textContent).toBe("b");
    good.unmount();
    for (const bad of [JSON.stringify({ pick: 5 }), JSON.stringify(["b"]), JSON.stringify("b"), "{pick:", JSON.stringify({ pick: "x".repeat(META_MAX_BYTES["squant.effective_params"]) })]) {
      const m = await mountWith({ o: tableArrow({ "squant.effective_params": bad }) });
      expect(m.box.querySelector('[data-param="pick"] .sq-cbar__auto'), bad.slice(0, 20)).toBeNull();
      expect(m.box.querySelector('[data-param="pick"] .sq-cbar__none')?.textContent).toBe("Select a row");
      m.unmount();
    }
  });

  it("squant.subtitle: 256 bytes shown (full text as title), 257 bytes absent, markup stays text", async () => {
    const s256 = "é".repeat(128);
    const s257 = `${s256}x`;
    const { box, unmount } = await mountWith({ a: tableArrow({ "squant.subtitle": s256 }), b: tableArrow({ "squant.subtitle": s257 }), c: tableArrow({ "squant.subtitle": "<b>x</b>" }) });
    expect(new TextEncoder().encode(s257).length).toBe(257);
    expect(sub(box, "a").textContent).toBe(s256);
    expect(sub(box, "a").title).toBe(s256);
    expect(sub(box, "b").textContent).toBe("");
    expect(sub(box, "b").hasAttribute("title")).toBe(false);
    expect(sub(box, "c").textContent).toBe("<b>x</b>");
    expect(sub(box, "c").querySelector("b")).toBeNull();
    // Every output still rendered its rows.
    for (const id of ["a", "b", "c"]) expect(cells(box, id)).toEqual(["0.12", "−0.30"]);
    unmount();
  });

  it("an unknown render key and a value of the wrong type are ignored; the rest applies", async () => {
    const { box, seen, unmount } = await mountWith({ o: tableArrow({ "squant.render": JSON.stringify({ bogus: 1, size: 3, columns: { v: { label: 7, format: "pct" }, id: { label: "Key" } } }) }) });
    expect(seen.get("o")).toEqual({ bogus: 1, size: 3, columns: { v: { label: 7, format: "pct" }, id: { label: "Key" } } });
    expect([...box.querySelectorAll('[data-output="o"] .ui-table__th')].map((n) => n.textContent)).toEqual(["Key", "v"]);
    expect(cells(box, "o")).toEqual(["12.00%", "−30.00%"]);
    unmount();
  });

  it("the host reads only the §4.5 keys: an undeclared key changes nothing", async () => {
    const a = await mountWith({ o: tableArrow({}) });
    const plain = a.box.querySelector('[data-output="o"]')?.textContent;
    a.unmount();
    const b = await mountWith({ o: tableArrow({ "squant.title": "Injected", "squant.html": "<i>x</i>", "squant.options": "{}" }) });
    expect(b.box.querySelector('[data-output="o"]')?.textContent).toBe(plain);
    b.unmount();
  });
});

describe("output headers expose the full text of what may truncate (nit 11)", () => {
  it("title and subtitle carry their full text; charts are named by them", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountDotApp(box, adaptShell(box, mountCtx(".OSCBT")), { client: demoPicked() });
    await until(() => /rows/.test(box.querySelector('[data-output="kde"] .sq-out__meta')?.textContent ?? ""));
    for (const head of box.querySelectorAll<HTMLElement>(".sq-out__head")) {
      const title = head.querySelector(".sq-out__title") as HTMLElement;
      const subEl = head.querySelector(".sq-out__sub") as HTMLElement;
      expect(title.title).toBe(title.textContent);
      if ((subEl.textContent ?? "") !== "") expect(subEl.title).toBe(subEl.textContent);
      const body = head.parentElement?.querySelector<HTMLElement>(".sq-out__body");
      expect(body?.dataset["sqLabelledby"]).toBe(`${title.id} ${subEl.id}`);
    }
    m.unmount();
  });
});
