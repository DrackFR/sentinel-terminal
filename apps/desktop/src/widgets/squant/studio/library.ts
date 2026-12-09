// Project Library (SPEC-0016 §4.3.2 left rail): projects → folders → files, plus History (last 50
// commits). Composes the UI-kit TreeNav; item ids are `p:<project>`, `f:<path>`, `c:<commit>`.
import { Button, type IconName, TreeNav, type TreeNavSection, icon, openMenu } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import type { ProjectSummary, ProjectTree } from "../shared/dto";

export interface LibraryActions {
  onProject(id: string): void;
  onFile(path: string): void;
  onCommit(id: string): void;
  onNewFromExample(): void;
}

export interface Library {
  readonly el: HTMLElement;
  render(projects: readonly ProjectSummary[], active: ProjectSummary, tree: ProjectTree | undefined, activeItem: string | undefined): void;
  focus(): void;
  destroy(): void;
}

const FOLDERS = ["notebooks", "apps", "queries", "universes", "outputs", "examples"] as const;
const M2_NOTE = "Arrives with the Studio core (M2)";

function fileLabel(path: string, folder: string): string {
  return path.startsWith(`${folder}/`) ? path.slice(folder.length + 1) : path;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/** "2026-12-07T14:02:00Z" → "07 Dec" (compact, deterministic). */
export function compactDate(iso: string): string {
  const m = Number(iso.slice(5, 7));
  return /^\d{4}-\d{2}-\d{2}/.test(iso) && m >= 1 && m <= 12 ? `${iso.slice(8, 10)} ${MONTHS[m - 1] ?? ""}` : iso.slice(0, 10);
}

/** Icon per library item: projects, notebooks, app sources, queries, universes, run outputs, commits. */
export function itemIcon(id: string): IconName {
  if (id.startsWith("p:")) return "folder";
  if (id.startsWith("c:")) return "clock";
  const path = id.slice(2);
  if (path.endsWith(".ipynb")) return "doc";
  if (path.startsWith("outputs/")) return "chart";
  if (path.startsWith("universes/")) return "filter";
  if (path.endsWith(".sqq")) return "search";
  if (path.endsWith(".py")) return "pen";
  if (/\.(json|csv|parquet|arrow)$/.test(path)) return "table";
  return "doc";
}

export function createLibrary(a: LibraryActions): Library {
  const d = new Disposer();
  const root = el("nav", "sq-lib");
  root.setAttribute("aria-label", "Project library");
  const head = el("div", "sq-lib__head");
  head.append(el("span", "sq-label", "Project library"));
  const more = d.own(
    Button({
      icon: "more",
      label: "Project actions",
      iconOnly: true,
      variant: "ghost",
      size: "sm",
      onClick: () => {
        openMenu(more.el, [
          { id: "example", label: "New project from example…", onSelect: () => a.onNewFromExample() },
          { id: "rename", label: "Rename project", disabled: true, disabledReason: M2_NOTE, onSelect: () => undefined },
          { id: "trash", label: "Move project to trash", disabled: true, disabledReason: M2_NOTE, onSelect: () => undefined },
        ]);
      },
    }),
  );
  more.el.dataset["sqAction"] = "project-menu";
  head.append(more.el);
  const treeHost = el("div", "sq-lib__tree");
  root.append(head, treeHost);
  let tree: ReturnType<typeof TreeNav> | undefined;
  const collapsed = new Set<string>(["outputs"]);
  const meta = new Map<string, { tip: string; side?: string; badge?: string }>();
  /** Adds a type icon, an end-of-row date or badge and a full-text tooltip to each kit tree row. */
  const decorate = (treeEl: HTMLElement): void => {
    for (const row of treeEl.querySelectorAll<HTMLElement>(".ui-tree__item")) {
      if (row.dataset["sqDecorated"] === "true") continue;
      row.dataset["sqDecorated"] = "true";
      const id = row.dataset["id"] ?? "";
      const m = meta.get(id);
      const ic = el("span", "sq-lib__icon");
      ic.append(icon(itemIcon(id), 12));
      row.prepend(ic);
      if (m?.side !== undefined) row.append(el("span", "sq-lib__side", m.side));
      if (m?.badge !== undefined) row.append(el("span", "sq-lib__badge", m.badge));
      row.title = m?.tip ?? row.textContent ?? "";
      row.classList.add(`sq-lib__row--${id.slice(0, 1)}`);
    }
  };

  return {
    el: root,
    render(projects, active, t, activeItem) {
      const sections: TreeNavSection[] = [
        {
          id: "projects",
          label: "Projects",
          collapsed: collapsed.has("projects"),
          items: projects.map((p) => ({ id: `p:${p.id}`, label: p.name })),
        },
      ];
      meta.clear();
      for (const p of projects) meta.set(`p:${p.id}`, { tip: `${p.name} · ${p.profile} · created ${compactDate(p.created_at)}`, ...(p.id === active.id ? { badge: "open" } : {}) });
      if (t !== undefined) {
        for (const c of t.history.slice(0, 50)) meta.set(`c:${c.id}`, { tip: `${c.message} · ${c.author} · ${c.at.slice(0, 16).replace("T", " ")} UTC · ${c.id.slice(0, 8)}`, side: compactDate(c.at) });
        for (const folder of FOLDERS) {
          const files = t.files.filter((f) => f.folder === folder);
          if (files.length === 0) continue;
          sections.push({ id: folder, label: `${folder}/`, collapsed: collapsed.has(folder), items: files.map((f) => ({ id: `f:${f.path}`, label: fileLabel(f.path, folder) })) });
          for (const f of files) meta.set(`f:${f.path}`, { tip: f.path });
        }
        sections.push({
          id: "history",
          label: "History",
          collapsed: collapsed.has("history"),
          items: t.history.slice(0, 50).map((c) => ({ id: `c:${c.id}`, label: c.message })),
        });
      }
      const props = {
        sections,
        ...(activeItem !== undefined ? { activeId: activeItem } : {}),
        onSelect: (id: string) => {
          const [kind, rest] = [id.slice(0, 2), id.slice(2)];
          if (kind === "p:") a.onProject(rest);
          else if (kind === "f:") a.onFile(rest);
          else if (kind === "c:") a.onCommit(rest);
        },
      };
      // Remember collapsed sections across re-renders.
      tree?.destroy();
      tree = TreeNav(props);
      const treeEl = tree.el;
      treeEl.addEventListener("click", (ev) => {
        const sec = (ev.target as HTMLElement).closest<HTMLElement>("[data-section]")?.dataset["section"];
        if (sec !== undefined) {
          if (collapsed.has(sec)) collapsed.delete(sec);
          else collapsed.add(sec);
        }
        // The kit tree re-renders its rows on click and arrow keys: decorate after it.
        decorate(treeEl);
      });
      treeEl.addEventListener("keydown", () => queueMicrotask(() => decorate(treeEl)));
      decorate(treeEl);
      treeHost.replaceChildren(treeEl);
    },
    focus() {
      root.querySelector<HTMLElement>('.ui-tree__row[tabindex="0"]')?.focus();
    },
    destroy() {
      tree?.destroy();
      d.dispose();
      root.remove();
    },
  };
}
