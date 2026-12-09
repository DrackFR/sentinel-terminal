// @vitest-environment jsdom
// SPEC-0016 §4.3.2 (review round 3, item 6): at a narrow panel width (900 × 560) the toolbar folds
// its groups into the "More" menu. A fixed as_of must stay reachable from there: the menu offers an
// item that opens the As-of editor, and applying an instant updates the project's as_of. The More
// button announces its menu (`aria-haspopup`) and its state (`aria-expanded`).
import { afterEach, describe, expect, it } from "vitest";
import type { SquantTabEnv } from "../shared/env";
import { mountStudio } from "../studio/studio";
import { createStudioToolbar } from "../studio/toolbar";
import { demoPicked, loadAppServices, testShell, until } from "./helpers";

afterEach(() => document.body.replaceChildren());

/** Makes the toolbar row report an overflowing layout (no layout engine in jsdom): every group folds. */
function narrow(row: HTMLElement, width = 900): void {
  Object.defineProperty(row, "clientWidth", { configurable: true, get: () => width });
  Object.defineProperty(row, "scrollWidth", { configurable: true, get: () => width + 400 });
}

function studioEnv(): SquantTabEnv {
  return { client: demoPicked().client, demo: true, shell: testShell(), loadApps: loadAppServices, panelId: "p1", showTab: () => undefined, openInStudio: () => undefined, openSqqBuilder: () => undefined, openHelp: () => undefined, openCommand: () => undefined };
}

const menuItem = (id: string): HTMLElement | null => document.querySelector<HTMLElement>(`.ui-menu .ui-menu__item[data-id="${id}"]`);

describe("Studio toolbar overflow (900 px)", () => {
  it("More carries aria-haspopup and keeps aria-expanded in sync with its menu", () => {
    const calls: string[] = [];
    const tb = createStudioToolbar(
      { onProject: () => undefined, onSqqEditor: () => undefined, onAsOf: (v) => calls.push(v), onPresent: () => undefined, onPublish: () => undefined, onHelp: () => undefined, onFeatured: () => undefined, onNewNotebook: () => undefined },
      "Python 3 (sandboxed)",
    );
    document.body.append(tb.el);
    narrow(tb.el);
    tb.fit();
    const more = tb.el.querySelector('[data-sq-action="toolbar-more"]') as HTMLButtonElement;
    expect(more.hidden).toBe(false);
    expect(more.getAttribute("aria-haspopup")).toBe("menu");
    expect(more.getAttribute("aria-expanded")).toBe("false");
    // The as_of group is folded away.
    expect((tb.el.querySelector('[data-group="asof"]') as HTMLElement).hidden).toBe(true);
    more.click();
    expect(document.querySelector(".ui-menu")).not.toBeNull();
    expect(more.getAttribute("aria-expanded")).toBe("true");
    // Esc closes the menu and the state follows.
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect(document.querySelector(".ui-menu")).toBeNull();
    expect(more.getAttribute("aria-expanded")).toBe("false");
    // A second click toggles it open then closed.
    more.click();
    expect(more.getAttribute("aria-expanded")).toBe("true");
    more.click();
    expect(document.querySelector(".ui-menu")).toBeNull();
    expect(more.getAttribute("aria-expanded")).toBe("false");
    tb.destroy();
  });

  it("the overflow menu opens the As-of editor; an invalid instant is refused, a valid one sets the project as_of", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const s = mountStudio(box, studioEnv());
    const row = box.querySelector(".sq-tb") as HTMLElement;
    narrow(row);
    await until(() => box.querySelector(".sq-tb__project")?.textContent === "Equity factor research");
    await until(() => box.querySelector('.sq-studio__status [data-seg="asof"]') !== null);
    expect(box.querySelector('.sq-studio__status [data-seg="asof"] .sq-status__value')?.textContent).toBe("now (per run)");
    const more = row.querySelector('[data-sq-action="toolbar-more"]') as HTMLButtonElement;
    expect(more.hidden).toBe(false);
    expect((row.querySelector('[data-group="asof"]') as HTMLElement).hidden).toBe(true);
    more.click();
    // The menu offers more than the current instant: an editor for a fixed instant.
    expect(menuItem("asof-now")).not.toBeNull();
    const edit = menuItem("asof-edit") as HTMLElement;
    expect(edit).not.toBeNull();
    expect(edit.textContent).toContain("Set fixed instant");
    edit.click();
    expect(more.getAttribute("aria-expanded")).toBe("false");
    const editor = document.querySelector("[data-sq-asof-editor]") as HTMLElement;
    expect(editor).not.toBeNull();
    const input = editor.querySelector("input") as HTMLInputElement;
    expect(document.activeElement).toBe(input);
    // Invalid text: refused, the editor stays open and the as_of is unchanged.
    input.value = "yesterday";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    (editor.querySelector('[data-sq-action="asof-apply"]') as HTMLElement).click();
    expect(document.querySelector("[data-sq-asof-editor]")).not.toBeNull();
    expect(editor.textContent).toContain("2026-12-07T21:00:00Z");
    expect(box.querySelector('.sq-studio__status [data-seg="asof"] .sq-status__value')?.textContent).toBe("now (per run)");
    // A valid instant committed with Enter: the project as_of becomes that fixed instant.
    input.value = "2026-11-30T21:00:00Z";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(document.querySelector("[data-sq-asof-editor]")).toBeNull();
    expect(box.querySelector('.sq-studio__status [data-seg="asof"] .sq-status__value')?.textContent).toBe("2026-11-30T21:00:00Z");
    // The folded segmented control and the hidden field follow (Fixed + that instant).
    expect(row.querySelector('[data-sq-asof] .ui-seg__item[aria-checked="true"]')?.textContent).toBe("Fixed");
    expect((row.querySelector('[data-sq-asof] input') as HTMLInputElement).value).toBe("2026-11-30T21:00:00Z");
    // Reopening the menu shows the fixed instant as the checked entry.
    more.click();
    expect(menuItem("asof-fixed")?.getAttribute("aria-checked")).toBe("true");
    expect(menuItem("asof-fixed")?.textContent).toContain("2026-11-30T21:00:00Z");
    // "Now" from the menu switches back.
    (menuItem("asof-now") as HTMLElement).click();
    expect(box.querySelector('.sq-studio__status [data-seg="asof"] .sq-status__value')?.textContent).toBe("now (per run)");
    s.unmount();
  });
});
