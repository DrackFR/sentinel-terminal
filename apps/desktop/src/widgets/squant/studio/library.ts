// Project Library (SPEC-0016 §4.3.2 left rail): projects → folders → files, plus History (last 50
// commits). Composes the UI-kit TreeNav; item ids are `p:<project>`, `f:<path>`, `c:<commit>`.
import { Button, TreeNav, type TreeNavSection, openMenu } from "../../../ui";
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

  return {
    el: root,
    render(projects, active, t, activeItem) {
      const sections: TreeNavSection[] = [
        {
          id: "projects",
          label: "Projects",
          collapsed: collapsed.has("projects"),
          items: projects.map((p) => ({ id: `p:${p.id}`, label: p.id === active.id ? `${p.name} · open` : p.name })),
        },
      ];
      if (t !== undefined) {
        for (const folder of FOLDERS) {
          const files = t.files.filter((f) => f.folder === folder);
          if (files.length === 0) continue;
          sections.push({ id: folder, label: `${folder}/`, collapsed: collapsed.has(folder), items: files.map((f) => ({ id: `f:${f.path}`, label: fileLabel(f.path, folder) })) });
        }
        sections.push({
          id: "history",
          label: "History",
          collapsed: collapsed.has("history"),
          items: t.history.slice(0, 50).map((c) => ({ id: `c:${c.id}`, label: `${c.message} · ${c.at.slice(0, 10)}` })),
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
      tree.el.addEventListener("click", (ev) => {
        const sec = (ev.target as HTMLElement).closest<HTMLElement>("[data-section]")?.dataset["section"];
        if (sec === undefined) return;
        if (collapsed.has(sec)) collapsed.delete(sec);
        else collapsed.add(sec);
      });
      treeHost.replaceChildren(tree.el);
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
