// @vitest-environment jsdom
// SPEC-0016 §4.5 `WIDGETS` gallery (A1-r1: kit DataTable): registered apps with origin incl.
// builtin, PIT badge, signature, last run and schedule; select → actions + detail; Hide removes a
// built-in from the list; Open mounts the app in place.
import { adaptShell } from "../shared/host";
import { afterEach, describe, expect, it } from "vitest";
import { mountWidgetsGallery } from "../apps/gallery";
import { demoPicked, fakeHost, mountCtx, until } from "./helpers";

afterEach(() => document.body.replaceChildren());

describe("WIDGETS gallery", () => {
  it("lists the built-ins and the fixture user app with provenance columns", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const m = mountWidgetsGallery(box, adaptShell(box, mountCtx("WIDGETS")), { client: demoPicked() });
    await until(() => box.querySelectorAll(".sq-gallery__table .ui-table__row").length === 8);
    expect([...box.querySelectorAll(".ui-table__th")].map((t) => t.textContent)).toEqual(["App", "Title", "Version", "Kind", "Origin", "PIT", "Signature", "Last run", "Schedule"]);
    const keys = [...box.querySelectorAll<HTMLElement>(".ui-table__row")].map((r) => r.dataset["key"]);
    expect(keys).toEqual(expect.arrayContaining(["FSCORE", "OSCBT", "BONDRV", "EQRV", "ECODASH", "TECHA", "EARNMON", "VOLARB"]));
    expect(box.querySelector('.ui-table__row[data-key="FSCORE"]')?.textContent).toContain("builtin");
    expect(h.calls.demo).toContain(true);
    m.unmount();
    h.unregister();
  });

  it("select shows actions and the spec detail; Hide removes a built-in; Open mounts the app in place", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountWidgetsGallery(box, adaptShell(box, mountCtx("WIDGETS")), { client: demoPicked() });
    await until(() => box.querySelectorAll(".sq-gallery__table .ui-table__row").length === 8);
    (box.querySelector('.ui-table__row[data-key="EQRV"]') as HTMLElement).click();
    expect(box.querySelector('[data-sq-action="unpublish"]')?.textContent).toBe("Hide");
    await until(() => (box.querySelector(".sq-gallery__detail")?.textContent ?? "").includes("history_years"));
    (box.querySelector('[data-sq-action="unpublish"]') as HTMLElement).click();
    await until(() => box.querySelectorAll(".sq-gallery__table .ui-table__row").length === 7);
    expect(box.querySelector('.ui-table__row[data-key="EQRV"]')).toBeNull();
    (box.querySelector('.ui-table__row[data-key="VOLARB"]') as HTMLElement).click();
    expect(box.querySelector('[data-sq-action="unpublish"]')?.textContent).toBe("Unpublish");
    (box.querySelector('[data-sq-action="open-app"]') as HTMLElement).click();
    await until(() => box.querySelector('.sq-gallery__overlay [data-sq-app="VOLARB"] .sq-out-text__p') !== null);
    m.unmount();
    expect(box.childElementCount).toBe(0);
  });
});

describe("WIDGETS gallery with the shell's openFunction (SPEC-0011 C3)", () => {
  it("Open asks the shell for a new panel instead of mounting in place", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const opened: string[] = [];
    const m = mountWidgetsGallery(box, adaptShell(box, mountCtx("WIDGETS", { openFunction: (code) => opened.push(code) })), { client: demoPicked() });
    await until(() => box.querySelectorAll(".sq-gallery__table .ui-table__row").length === 8);
    (box.querySelector('.ui-table__row[data-key="TECHA"]') as HTMLElement).click();
    (box.querySelector('[data-sq-action="open-app"]') as HTMLElement).click();
    expect(opened).toEqual([".TECHA"]);
    expect((box.querySelector(".sq-gallery__overlay") as HTMLElement).hidden).toBe(true);
    m.unmount();
  });
});

describe("WIDGETS preview (review round 3: explicit as_of, nit 10 busy until painted, nit 12 PIT chip)", () => {
  it("stays busy until the preview has painted and states the run's as_of", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountWidgetsGallery(box, adaptShell(box, mountCtx("WIDGETS")), { client: demoPicked() });
    const root = box.querySelector<HTMLElement>(".sq-gallery");
    expect(root?.dataset["busy"]).toBe("true");
    await until(() => box.querySelectorAll(".sq-gallery__table .ui-table__row").length === 8);
    (box.querySelector('.ui-table__row[data-key="FSCORE"]') as HTMLElement).click();
    expect(root?.dataset["busy"]).toBe("true");
    await until(() => root?.dataset["busy"] === undefined);
    expect(box.querySelectorAll(".sq-gallery__preview-body").length).toBeGreaterThan(0);
    expect(box.querySelectorAll(".sq-gallery__preview .sq-skel").length).toBe(0);
    expect(box.querySelector(".sq-gallery__preview-sub")?.textContent).toBe("default parameters · as of 2026-12-07 21:00 UTC · Demo data");
    m.unmount();
  });

  it("the PIT chip uses a neutral tone, never a market colour", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountWidgetsGallery(box, adaptShell(box, mountCtx("WIDGETS")), { client: demoPicked() });
    await until(() => box.querySelectorAll(".sq-gallery__table .ui-table__row").length === 8);
    const chips = [...box.querySelectorAll<HTMLElement>(".sq-gallery__table .ui-chip")].filter((c) => c.textContent === "PIT · lint-checked");
    expect(chips.length).toBeGreaterThan(0);
    for (const c of chips) expect(c.className).not.toMatch(/\b(up|down)\b|--up|--down|tone-up|tone-down/);
    m.unmount();
  });
});
