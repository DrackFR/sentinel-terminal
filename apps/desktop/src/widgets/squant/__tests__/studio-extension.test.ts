// @vitest-environment jsdom
// SPEC-0016 §7 M1 StudioExtension host (demo notebooks): one Read approval per notebook per session
// (readSelection reuses it); stale baseRevision → conflict; a rejected proposal changes nothing; an
// approved one is applied and its revision matches the §4.8.2 fixtures; runCells never starts without
// a Run approval; openSqqEditor opens the Builder with the given text.
import { afterEach, describe, expect, it } from "vitest";
import fixturesRaw from "../demo/revision-fixtures.json?raw";
import { notebookRevision } from "../shared/revision";
import type { SquantTabEnv } from "../shared/env";
import type { NotebookSnapshot, StudioContext, StudioExtension } from "../studio/extension-contract";
import { discoverExtensions } from "../studio/extensions";
import { mountStudio } from "../studio/studio";
import { demoPicked, until, loadAppServices, testShell } from "./helpers";

afterEach(() => document.body.replaceChildren());

const NB = "notebooks/factor_scoring.ipynb";

interface Harness {
  box: HTMLElement;
  ctx: StudioContext;
  approve(): void;
  reject(): void;
  cards(): number;
  unmount(): void;
}

async function harness(): Promise<Harness> {
  const picked = demoPicked();
  let ctx: StudioContext | undefined;
  const fixture: StudioExtension = {
    id: "fixture",
    title: "Fixture",
    mount(c, x) {
      ctx = x;
      c.append(document.createElement("div"));
      return { unmount() {}, setVisible() {} };
    },
  };
  const env: SquantTabEnv = {
    client: picked.client,
    demo: true,
    shell: testShell(), loadApps: loadAppServices,
    panelId: "p1",
    showTab: () => undefined,
    openInStudio: () => undefined,
    openSqqBuilder: () => undefined,
    openHelp: () => undefined,
    openCommand: () => undefined,
  };
  const box = document.createElement("div");
  document.body.append(box);
  const m = mountStudio(box, env, { extensions: [fixture] });
  await until(() => box.querySelector(".sq-nb__cell") !== null);
  (box.querySelector('[data-sq-rail-tab="ext:fixture"]') as HTMLElement).click();
  await until(() => ctx !== undefined);
  const click = (sel: string): void => (box.querySelector(`.sq-approval ${sel}`) as HTMLElement).click();
  return {
    box,
    ctx: ctx as StudioContext,
    approve: () => click('[data-sq-action="approve"]'),
    reject: () => click('[data-sq-action="reject"]'),
    cards: () => box.querySelectorAll(".sq-approval").length,
    unmount: () => m.unmount(),
  };
}

describe("StudioExtension host", () => {
  it("revision of the shared fixtures (§4.8.2)", async () => {
    const fx = JSON.parse(fixturesRaw) as { cells: [string, string, string][]; revision: string }[];
    for (const f of fx) expect(await notebookRevision(f.cells.map(([id, type, source]) => ({ id, type, source })))).toBe(f.revision);
  });

  it("one Read approval per notebook per session; readSelection reuses it", async () => {
    const h = await harness();
    expect(h.ctx.activeNotebook).toBe(NB);
    const first = h.ctx.readNotebook(NB);
    await until(() => h.cards() === 1);
    expect(h.box.querySelector(".sq-approval")?.textContent).toContain(NB);
    h.approve();
    const snap = await first;
    expect(snap.cells.length).toBeGreaterThan(3);
    const again = await h.ctx.readNotebook(NB);
    expect(again.revision).toBe(snap.revision);
    expect(h.cards()).toBe(0);
    (h.box.querySelectorAll<HTMLElement>(".sq-nb__cell")[1] as HTMLElement).click();
    const sel = await h.ctx.readSelection();
    expect(h.cards()).toBe(0);
    expect(sel?.cellIds).toEqual([snap.cells[1]?.id]);
    expect(sel?.text).toBe(snap.cells[1]?.source);
    h.unmount();
  });

  it("a rejected Read rejects the promise and grants nothing", async () => {
    const h = await harness();
    const p = h.ctx.readNotebook(NB);
    await until(() => h.cards() === 1);
    h.reject();
    await expect(p).rejects.toThrow();
    const p2 = h.ctx.readNotebook(NB);
    await until(() => h.cards() === 1);
    h.approve();
    await p2;
    h.unmount();
  });

  it("proposeEdit: stale base → conflict; rejected → untouched; approved → applied with the fixture revision rule", async () => {
    const h = await harness();
    const r0 = h.ctx.readNotebook(NB);
    await until(() => h.cards() === 1);
    h.approve();
    const base: NotebookSnapshot = await r0;
    const op = { kind: "insert" as const, index: 1, cellType: "markdown" as const, source: "### Note\r\nchecked" };
    expect(await h.ctx.proposeEdit({ notebookPath: NB, baseRevision: "0".repeat(64), ops: [op], summary: "stale", runAfterApply: false })).toBe("conflict");
    expect(h.cards()).toBe(0);
    const rej = h.ctx.proposeEdit({ notebookPath: NB, baseRevision: base.revision, ops: [op], summary: "Insert a note", runAfterApply: false });
    await until(() => h.cards() === 1);
    expect(h.box.querySelector(".sq-diff__op--insert")).not.toBeNull();
    h.reject();
    expect(await rej).toBe("rejected");
    expect((await h.ctx.readNotebook(NB)).revision).toBe(base.revision);
    const ok = h.ctx.proposeEdit({ notebookPath: NB, baseRevision: base.revision, ops: [op], summary: "Insert a note", runAfterApply: false });
    await until(() => h.cards() === 1);
    h.approve();
    expect(await ok).toBe("applied");
    const after = await h.ctx.readNotebook(NB);
    expect(after.cells.length).toBe(base.cells.length + 1);
    expect(after.cells[1]?.source).toBe(op.source);
    const expected = await notebookRevision(after.cells.map((c) => ({ id: c.id, type: c.type, source: c.source })));
    expect(after.revision).toBe(expected);
    expect(after.revision).not.toBe(base.revision);
    h.unmount();
  });

  it("runCells never starts without a Run approval; the card lists the executed prefix", async () => {
    const h = await harness();
    const r0 = h.ctx.readNotebook(NB);
    await until(() => h.cards() === 1);
    h.approve();
    const snap = await r0;
    const ids = [snap.cells[2]?.id ?? "", snap.cells[4]?.id ?? ""];
    const rej = h.ctx.runCells(NB, ids);
    await until(() => h.cards() === 1);
    expect(h.box.querySelector(".sq-approval")?.textContent).toContain("runs cells 1–5 (requested: 3, 5)");
    h.reject();
    expect(await rej).toBe("rejected");
    const ok = h.ctx.runCells(NB, ids);
    await until(() => h.cards() === 1);
    h.approve();
    expect(await ok).toBe("started");
    expect(await h.ctx.runCells(NB, ["missing"])).toBe("unavailable");
    h.unmount();
  });

  it("openSqqEditor opens the SQQ Builder with the given text", async () => {
    const h = await harness();
    h.ctx.openSqqEditor({ text: 'universe members("IDX:DEMO50") | select pe = val.pe | as_of 2026-12-07T21:00:00Z' });
    await until(() => (h.box.querySelector('[data-rail-pane="builder"]') as HTMLElement | null)?.hidden === false);
    await until(() => (h.box.querySelector('[data-rail-pane="builder"]')?.textContent ?? "").includes("val.pe"));
    h.unmount();
  });

  it("discovers STUDIO_EXTENSIONS from sibling modules and skips invalid entries", () => {
    const ext: StudioExtension = { id: "a", title: "A", mount: () => ({ unmount() {}, setVisible() {} }) };
    expect(discoverExtensions({ "../assistant/studio-extension.ts": { STUDIO_EXTENSIONS: [ext, { id: 1 }] }, "../x/studio-extension.ts": {} })).toEqual([ext]);
  });
});
