// "Add to my projects" dialog (SPEC-0016 §4.11): a kit popover anchored to the button with
// "New project" / "Existing project" (+ project Select from `studio.project.list`). Confirm calls
// `studio.project.create_from_example` and opens Studio on the first copied notebook. Keyboard:
// focus starts on the radio group, Tab / Shift+Tab cycle inside the dialog (focus never leaks to the
// page behind), Enter confirms from anywhere but a button, Esc closes (kit popover).
import { Button, Radio, Select, openPopover } from "../../../ui";
import { el } from "../shared/dom";
import type { CreateFromExampleRequest, CreateFromExampleResult, ExampleDef, ProjectSummary } from "../shared/dto";
import type { SquantTabEnv } from "../shared/env";
import type { HelpData } from "./data";

type Target = "new" | "existing";

export interface AddDialogHandle {
  readonly el: HTMLElement;
  close(): void;
}

let openDialog: AddDialogHandle | undefined;

/** Opens the dialog for `example` (closing any other one first). */
export function openAddDialog(anchor: HTMLElement, env: SquantTabEnv, data: HelpData, example: ExampleDef): AddDialogHandle {
  openDialog?.close();
  const box = el("div", "sq-add");
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-label", `Add ${example.title} to my projects`);
  box.dataset["exampleId"] = example.id;
  const titleId = `sq-add-title-${example.id}`;
  const head = el("div", "sq-add__head");
  const title = el("div", "sq-add__title", "Add to my projects");
  title.id = titleId;
  box.setAttribute("aria-labelledby", titleId);
  box.removeAttribute("aria-label");
  const closeBtn = Button({ icon: "close", iconOnly: true, label: "Close", variant: "ghost", size: "sm", onClick: () => handle.close() });
  closeBtn.el.classList.add("sq-add__close");
  closeBtn.el.tabIndex = -1;
  head.append(title, closeBtn.el);
  const sub = el("div", "sq-add__sub");
  const subTitle = el("span", "sq-add__sub-title", example.title);
  subTitle.title = example.title;
  sub.append(el("span", "sq-add__sub-label", "Example"), subTitle);
  const targetLabel = el("div", "sq-label sq-add__label", "Add to");
  let target: Target = "new";
  let projects: readonly ProjectSummary[] = [];
  let projectId = "";
  let busy = false;
  let closed = false;

  const radio = Radio<Target>({
    items: [
      { value: "new", label: "New project" },
      { value: "existing", label: "Existing project", disabled: true, disabledReason: "Loading projects…" },
    ],
    value: "new",
    onChange: (v) => {
      target = v;
      sync();
    },
  });
  radio.el.classList.add("sq-add__radio");
  const field = el("div", "sq-add__field");
  const fieldLabel = el("span", "sq-label", "Project");
  let select: ReturnType<typeof Select<string>> | undefined;
  field.append(fieldLabel);
  const note = el("p", "sq-add__note");
  const err = el("p", "sq-add__err");
  err.setAttribute("role", "alert");
  err.hidden = true;
  const actions = el("div", "sq-add__actions");
  const cancel = Button({ label: "Cancel", variant: "ghost", size: "md", onClick: () => handle.close() });
  const add = Button({ label: "Add", variant: "accent", size: "md", onClick: () => confirm() });
  add.el.dataset["sqAction"] = "add-confirm";
  actions.append(cancel.el, add.el);
  box.append(head, sub, targetLabel, radio.el, field, note, err, actions);

  // Keyboard: Enter confirms (buttons, the radio group and the project Select keep their own
  // Enter); Tab / Shift+Tab wrap inside the dialog.
  const focusables = (): HTMLElement[] =>
    [...box.querySelectorAll<HTMLElement>('button:not([disabled]), input, [tabindex]:not([tabindex="-1"])')].filter((n) => !n.closest("[hidden]") && n.tabIndex >= 0);
  const onKey = (ev: KeyboardEvent): void => {
    const t = ev.target as HTMLElement;
    if (ev.key === "Enter" && !ev.shiftKey && !ev.ctrlKey && !ev.altKey) {
      if (t.closest("button, .ui-select, [role=listbox]") !== null) return;
      ev.preventDefault();
      confirm();
      return;
    }
    if (ev.key !== "Tab") return;
    const list = focusables();
    const first = list[0];
    const last = list[list.length - 1];
    if (first === undefined || last === undefined) return;
    const active = document.activeElement;
    if (ev.shiftKey && (active === first || !box.contains(active))) {
      ev.preventDefault();
      last.focus();
    } else if (!ev.shiftKey && (active === last || !box.contains(active))) {
      ev.preventDefault();
      first.focus();
    }
  };
  box.addEventListener("keydown", onKey);

  function sync(): void {
    field.hidden = target !== "existing";
    const proj = projects.find((p) => p.id === projectId);
    note.textContent =
      target === "new"
        ? `Creates the project “${example.title}” with notebooks/${example.notebook}, then opens it in Studio.`
        : `Copies the example into examples/${example.id}/ of “${proj?.name ?? "the project"}”, then opens it in Studio.`;
    add.update({ disabled: busy || (target === "existing" && projectId === "") });
  }

  function confirm(): void {
    if (busy) return;
    if (target === "existing" && projectId === "") return;
    busy = true;
    err.hidden = true;
    box.dataset["state"] = "busy";
    box.setAttribute("aria-busy", "true");
    add.update({ label: "Adding…" });
    sync();
    const req: CreateFromExampleRequest = { example_id: example.id, target: target === "new" ? "new" : { project_id: projectId } };
    env.client.control<CreateFromExampleResult>("studio.project.create_from_example", req).then(
      (res) => {
        if (closed) return;
        handle.close();
        env.openInStudio(res.project_id, res.opened[0]);
      },
      (e: unknown) => {
        if (closed) return;
        busy = false;
        box.dataset["state"] = "error";
        box.removeAttribute("aria-busy");
        add.update({ label: "Try again" });
        err.textContent = `Could not add the example: ${e instanceof Error ? e.message : String(e)}`;
        err.hidden = false;
        sync();
      },
    );
  }

  sync();
  const pop = openPopover(anchor, box, {
    placement: "below",
    width: 340,
    align: "end",
    className: "sq-add-pop",
    onClose: () => {
      closed = true;
      box.removeEventListener("keydown", onKey);
      closeBtn.destroy();
      select?.destroy();
      radio.destroy();
      cancel.destroy();
      add.destroy();
      if (openDialog === handle) openDialog = undefined;
    },
  });
  const handle: AddDialogHandle = { el: box, close: () => pop.close() };
  openDialog = handle;

  data.projects().then(
    (list) => {
      if (closed) return;
      projects = list;
      projectId = list[0]?.id ?? "";
      if (list.length > 0) {
        select = Select<string>({
          options: list.map((p) => ({ value: p.id, label: p.name })),
          value: projectId,
          label: "Project",
          onChange: (v) => {
            projectId = v;
            sync();
          },
        });
        select.el.classList.add("sq-add__select");
        field.append(select.el);
      }
      const hadFocus = radio.el.contains(document.activeElement);
      radio.update({
        items: [
          { value: "new", label: "New project" },
          list.length > 0 ? { value: "existing", label: "Existing project" } : { value: "existing", label: "Existing project", disabled: true, disabledReason: "No projects yet" },
        ],
      });
      if (hadFocus) radio.el.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
      sync();
    },
    () => {
      if (closed) return;
      radio.update({
        items: [
          { value: "new", label: "New project" },
          { value: "existing", label: "Existing project", disabled: true, disabledReason: "Projects could not be listed" },
        ],
      });
    },
  );
  return handle;
}

/** Closes the open dialog, if any (Help Center unmount). */
export function closeAddDialog(): void {
  openDialog?.close();
}
