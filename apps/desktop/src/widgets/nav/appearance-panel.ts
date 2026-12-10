// SET > Appearance (v2, 2026-12-10; PersonalBB FONTS / appearance port): colour theme and user themes with a
// colour editor, widget style, corners, tab shape, and a font per text role (default, a font installed on the
// system, or a font file the user owns). Every change goes through the appearance engine, which applies it to
// every open window and saves it on the host (`user.state` ns `appearance`).
import {
  BUILTIN_THEMES,
  EDITABLE_COLORS,
  FONT_ROLES,
  deleteTheme,
  duplicateTheme,
  fontAvailable,
  getAppearance,
  onAppearanceChange,
  renameTheme,
  resetAllFonts,
  resetFont,
  resetThemeColors,
  selectTheme,
  setThemeColor,
  updateAppearance,
  useFontFile,
  useSystemFont,
  type AppearancePrefs,
  type Corners,
  type FontRole,
  type TabShape,
  type WidgetStyle,
} from "../../appearance";
import { Button, Segmented, Select, TextInput, type UiComponent } from "../../ui";
import { h } from "../../ui/types";

const SAMPLE = "NVDA 182.34 +1.27%  Aa Bb 0O 1lI";

type FontMode = "default" | "system" | "file";

export interface AppearanceSection {
  readonly el: HTMLElement;
  destroy(): void;
}

export function mountAppearanceSection(): AppearanceSection {
  const el = h("div", "ap");
  const status = h("p", "ap-row__note");
  const body = h("div");
  el.append(body, status);
  let parts: UiComponent<never>[] = [];
  /** A role switched to "system" or "file" before anything is chosen keeps that mode across re-renders. */
  const pendingMode = new Map<FontRole, FontMode>();

  const keep = <T>(c: T): T => {
    parts.push(c as unknown as UiComponent<never>);
    return c;
  };
  const run = (p: Promise<unknown>, ok = ""): void => {
    status.className = "ap-row__note";
    status.textContent = "";
    void p.then(
      () => {
        if (ok !== "") status.textContent = ok;
      },
      (e: unknown) => {
        status.className = "ap-row__note is-bad";
        status.textContent = e instanceof Error ? e.message : "The change could not be applied.";
      },
    );
  };
  const row = (label: string, ...kids: Node[]): HTMLElement => {
    const r = h("div", "ap-row");
    r.append(h("span", "ap-row__label", label), ...kids);
    return r;
  };
  const seg = <T extends string>(items: [T, string][], active: T, set: (v: T) => void): HTMLElement =>
    keep(Segmented({ items: items.map(([id, label]) => ({ id, label })), activeId: active, size: "sm", onSelect: (id) => set(id as T) })).el;

  const themeRows = (p: AppearancePrefs): Node[] => {
    const options = [
      ...BUILTIN_THEMES.map(([id, label]) => ({ value: id as string, label })),
      ...p.userThemes.map((u) => ({ value: u.id, label: u.name })),
    ];
    const user = p.userThemes.find((u) => u.id === p.theme);
    const sel = keep(Select({ options, value: p.theme, label: "Colour theme", onChange: (v) => run(selectTheme(v)) }));
    const dup = keep(Button({ label: "Duplicate", variant: "outline", size: "sm", onClick: () => run(duplicateTheme(p.theme), "Copied: edit the colours below.") }));
    const out: Node[] = [row("Colour theme", sel.el, dup.el)];
    const about = BUILTIN_THEMES.find(([id]) => id === p.theme)?.[2];
    if (user === undefined) {
      out.push(row("", h("span", "ap-row__note", `${about ?? ""} Duplicate a theme to edit its colours.`.trim())));
      return out;
    }
    const name = keep(TextInput({ value: user.name, size: "sm", label: "Theme name", onCommit: (v) => run(renameTheme(user.id, v)) }));
    const reset = keep(Button({ label: "Reset colours", variant: "ghost", size: "sm", onClick: () => run(resetThemeColors(user.id)) }));
    const del = keep(Button({ label: "Delete theme", variant: "ghost", size: "sm", onClick: () => run(deleteTheme(user.id)) }));
    out.push(row("Name", name.el, reset.el, del.el));
    const grid = h("div", "ap-colors");
    for (const [key, label] of EDITABLE_COLORS) {
      const c = h("label", "ap-color");
      const input = h("input");
      input.type = "color";
      input.value = user.colors[key];
      input.setAttribute("aria-label", label);
      const code = h("code", "", user.colors[key]);
      input.addEventListener("input", () => (code.textContent = input.value));
      input.addEventListener("change", () => run(setThemeColor(user.id, key, input.value)));
      c.append(input, h("span", "", label), code);
      grid.append(c);
    }
    out.push(grid);
    return out;
  };

  const fontRow = (p: AppearancePrefs, role: FontRole, label: string, hint: string): HTMLElement => {
    const choice = p.fonts[role];
    const mode: FontMode = choice?.source ?? pendingMode.get(role) ?? "default";
    const r = h("div", "ap-font");
    const ctl = h("div", "ap-font__ctl");
    const file = h("input");
    file.type = "file";
    file.accept = ".ttf,.otf,.woff,.woff2,font/ttf,font/otf,font/woff,font/woff2";
    file.addEventListener("change", () => {
      const f = file.files?.[0];
      if (f !== undefined) {
        pendingMode.delete(role);
        run(useFontFile(role, f), `${label}: ${f.name}`);
      }
    });
    const source = keep(
      Select<FontMode>({
        options: [
          { value: "default", label: role === "body" ? "Default (bundled mono)" : "Default (same as default text)" },
          { value: "system", label: "Installed font" },
          { value: "file", label: "Font file" },
        ],
        value: mode,
        label: `${label} font`,
        onChange: (v) => {
          if (v === "default") {
            pendingMode.delete(role);
            run(resetFont(role));
          } else {
            pendingMode.set(role, v);
            render();
            if (v === "file") file.click();
          }
        },
      }),
    );
    ctl.append(source.el);
    if (mode === "system") {
      const note = h("span", "ap-row__note");
      const check = (name: string): void => {
        if (name.trim() === "") {
          note.textContent = "";
          return;
        }
        const ok = fontAvailable(name);
        note.className = `ap-row__note ${ok ? "is-ok" : "is-bad"}`;
        note.textContent = ok ? "Installed" : "Not found on this system";
      };
      const input = keep(
        TextInput({
          value: choice?.source === "system" ? choice.name : "",
          placeholder: "Font name, e.g. Consolas",
          size: "sm",
          label: `${label}: installed font name`,
          onInput: check,
          onCommit: (v) => {
            pendingMode.delete(role);
            run(useSystemFont(role, v));
          },
        }),
      );
      ctl.append(input.el, note);
      if (choice?.source === "system") check(choice.name);
    } else if (mode === "file") {
      const pickBtn = keep(Button({ label: choice?.source === "file" ? "Replace file…" : "Choose file…", variant: "outline", size: "sm", onClick: () => file.click() }));
      ctl.append(pickBtn.el, h("span", "ap-row__note", choice?.source === "file" ? choice.name : "No file loaded"), file);
    }
    if (choice !== undefined) {
      ctl.append(keep(Button({ label: "Reset", variant: "ghost", size: "sm", onClick: () => run(resetFont(role)) })).el);
    }
    const sample = h("span", "ap-font__sample", SAMPLE);
    sample.dataset["fontRole"] = role;
    sample.style.setProperty("font-family", `var(--stack-${role})`);
    r.append(h("span", "ap-row__label", label), ctl, h("span", "ap-font__hint", hint), h("span", "ap-font__hint"), sample);
    return r;
  };

  const render = (): void => {
    for (const c of parts) c.destroy();
    parts = [];
    const p = getAppearance();
    const nodes: Node[] = [
      ...themeRows(p),
      row(
        "Widget style",
        seg<WidgetStyle>([["standard", "Standard"], ["quiet", "Quiet"], ["sheet", "Sheet"]], p.widgetStyle, (v) =>
          run(updateAppearance((x) => void (x.widgetStyle = v))),
        ),
      ),
      row(
        "Corners",
        seg<Corners>([["default", "Default"], ["square", "Square"], ["round", "Rounded"]], p.corners, (v) =>
          run(updateAppearance((x) => void (x.corners = v))),
        ),
      ),
      row(
        "Tabs",
        seg<TabShape>([["underline", "Underline"], ["filled", "Filled"], ["boxed", "Boxed"]], p.tabShape, (v) =>
          run(updateAppearance((x) => void (x.tabShape = v))),
        ),
      ),
      h("h4", "nav__title", "Fonts"),
      h("p", "ap-row__note", "A font per group of elements. An unset role uses default text; default text uses the bundled mono face. Font files stay on this computer."),
      ...FONT_ROLES.map(([role, label, hint]) => fontRow(p, role, label, hint)),
    ];
    if (Object.keys(p.fonts).length > 0) {
      nodes.push(row("", keep(Button({ label: "Reset all fonts", variant: "outline", size: "sm", onClick: () => run(resetAllFonts()) })).el));
    }
    body.replaceChildren(...nodes);
  };

  render();
  const off = onAppearanceChange(() => {
    // Keep a text field the user is typing in; anything else redraws from the new prefs.
    const a = document.activeElement;
    if (!(a instanceof HTMLInputElement && a.type === "text" && el.contains(a))) render();
  });
  return {
    el,
    destroy() {
      off();
      for (const c of parts) c.destroy();
      parts = [];
      el.remove();
    },
  };
}
