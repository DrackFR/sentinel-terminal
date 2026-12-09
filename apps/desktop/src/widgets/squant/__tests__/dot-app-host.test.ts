// @vitest-environment jsdom
// SPEC-0016 §7 M1 dot-app host: `.VOLARB figi=…` on a fixture registration mounts the host, renders
// the generated control bar, runs and renders Table/TimeSeries/Kpi/Text; unknown kinds show
// "renderer unavailable"; Text never uses innerHTML; unmount cancels the run; accordion groups,
// run_label, progress "n/N completed" with Cancel, output tabs and select_param re-runs.
import { adaptShell } from "../shared/host";
import { afterEach, describe, expect, it, vi } from "vitest";
import { buildRegistry } from "../../../registry/bootstrap";
import type { WidgetRegistration } from "../../../registry/contracts";
import { createMemoryPersistence } from "../../../shell/persistence";
import { Shell } from "../../../shell/Shell";
import type { OutputKind, OutputRenderer } from "../apps/contracts";
import { mountDotApp } from "../apps/host";
import { findRenderer } from "../apps/renderers";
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
