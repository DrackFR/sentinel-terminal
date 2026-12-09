// "Add to my projects" dialog (SPEC-0016 §4.11): a kit popover anchored to the button with
// "New project" / "Existing project" (+ project Select from `studio.project.list`). Confirm calls
// `studio.project.create_from_example` and opens Studio on the first copied notebook. Keyboard:
// focus starts on the radio group, Tab reaches Select / Cancel / Add, Esc closes (kit popover).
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
  const title = el("div", "sq-add__title", "Add to my projects");
  const sub = el("div", "sq-add__sub", example.title);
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
  const cancel = Button({ label: "Cancel", variant: "ghost", size: "sm", onClick: () => handle.close() });
  const add = Button({ label: "Add", variant: "accent", size: "sm", onClick: () => confirm() });
  add.el.dataset["sqAction"] = "add-confirm";
  actions.append(cancel.el, add.el);
  box.append(title, sub, radio.el, field, note, err, actions);

  function sync(): void {
    field.hidden = target !== "existing";
    const proj = projects.find((p) => p.id === projectId);
    note.textContent =
      target === "new"
        ? `Creates the project “${example.title}” with notebooks/${example.notebook} and opens it in Studio.`
        : `Copies the example into examples/${example.id}/ of “${proj?.name ?? "the project"}” and opens it in Studio.`;
    add.update({ disabled: busy || (target === "existing" && projectId === "") });
  }

  function confirm(): void {
    if (busy) return;
    if (target === "existing" && projectId === "") return;
    busy = true;
    err.hidden = true;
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
        add.update({ label: "Add" });
        err.textContent = `Could not add the example: ${e instanceof Error ? e.message : String(e)}`;
        err.hidden = false;
        sync();
      },
    );
  }

  sync();
  const pop = openPopover(anchor, box, {
    placement: "below",
    width: 320,
    align: "end",
    className: "sq-add-pop",
    onClose: () => {
      closed = true;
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
