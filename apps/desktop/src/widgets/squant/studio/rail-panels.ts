// Right-rail panels of the Studio (SPEC-0016 §4.3.2): Environment (§4.1), Publish (§4.4) and
// Schedules (§4.6). M1 shows the demo client's state; actions that need the Studio core (M2) are
// present but disabled with a statement saying so.
import { Button, Chip, DataTable, KeyValue, Select, Statement, TextInput } from "../../../ui";
import type { AppSummary } from "../apps/contracts";
import { Disposer, el } from "../shared/dom";
import type { EnvStatus, ProjectSummary } from "../shared/dto";
import type { TabMount } from "../shared/env";
import type { SquantClient } from "../shared/squant-client";
import { fullText } from "../sqq/text";

const M2_NOTE = "Arrives with the Studio core (M2).";

function panel(container: HTMLElement, id: string): { root: HTMLElement; d: Disposer; mount: TabMount } {
  const d = new Disposer();
  const root = el("div", `sq-railpanel sq-railpanel--${id}`);
  root.dataset["sqPanel"] = id;
  container.append(root);
  return {
    root,
    d,
    mount: {
      setVisible(v) {
        root.hidden = !v;
      },
      unmount() {
        d.dispose();
        root.remove();
      },
    },
  };
}

/** House-style section header: "TITLE dimmed descriptor", optional right-side meta. */
export function railHead(title: string, descriptor = "", meta = ""): HTMLElement {
  const h = el("div", "sq-railhead");
  h.append(el("span", "sq-railhead__title", title));
  if (descriptor !== "") h.append(fullText(el("span", "sq-railhead__desc", descriptor)));
  if (meta !== "") h.append(el("span", "sq-railhead__meta", meta));
  return h;
}

export function envBadgeText(env: EnvStatus): string {
  return `${env.profile} · ${env.fingerprint.slice(0, 8)} · ${env.layers.length} layers`;
}

export function networkText(p: ProjectSummary): string {
  return "policy" in p.network ? "denied" : `${p.network.allow.length} host${p.network.allow.length === 1 ? "" : "s"}`;
}

export function mountEnvironment(container: HTMLElement, client: SquantClient, project: () => ProjectSummary | undefined): TabMount {
  const { root, d, mount } = panel(container, "environment");
  void client.control<EnvStatus>("studio.env.status", { project_id: project()?.id ?? "" }).then((env) => {
    if (d.disposed) return;
    const p = project();
    const kv = d.own(
      KeyValue({
        dense: true,
        groups: [
          {
            rows: [
              { key: "Profile", value: env.profile },
              { key: "Fingerprint", value: env.fingerprint },
              { key: "Layers", value: env.layers.join(", ") },
              { key: "Kernel", value: env.kernelspec },
              { key: "Live kernels", value: env.kernels.length === 0 ? "none (preview mode)" : String(env.kernels.length) },
              { key: "Licence warnings", value: env.license_warnings.length === 0 ? "none" : env.license_warnings.join(", "), tone: env.license_warnings.length > 0 ? "warn" : "neutral" },
            ],
          },
          ...(p !== undefined
            ? [
                {
                  rows: [
                    { key: "Network", value: networkText(p) },
                    { key: "Subprocess", value: p.allow_subprocess ? "allowed" : "denied", tone: p.allow_subprocess ? ("warn" as const) : ("neutral" as const) },
                    { key: "as_of", value: p.as_of_default },
                  ],
                },
              ]
            : []),
        ],
      }),
    );
    const pk = d.own(
      DataTable({
        columns: [
          { id: "name", header: "Package", value: (r: EnvStatus["packages"][number]) => r.name },
          { id: "version", header: "Version", align: "right", value: (r) => r.version },
          { id: "license", header: "Licence", value: (r) => r.license },
        ],
        rows: env.packages,
        rowKey: (r) => r.name,
        size: "xs",
      }),
    );
    const actions = el("div", "sq-railpanel__actions");
    for (const label of ["Add package", "Lock", "Provision"]) {
      const b = d.own(Button({ label, variant: "outline", size: "sm", disabled: true, title: M2_NOTE, onClick: () => undefined }));
      actions.append(b.el);
    }
    const envKv = el("div", "sq-railpanel__kv");
    envKv.append(kv.el);
    root.append(
      railHead("Environment", `${env.profile} · ${env.layers.length} layers`, env.license_warnings.length === 0 ? "verified" : `${env.license_warnings.length} licence warnings`),
      envKv,
      railHead("Packages", "locked in the environment", String(env.packages.length)),
      pk.el,
      actions,
      d.own(Statement({ lead: "Changes need the Studio core.", rest: M2_NOTE, size: "sm" })).el,
    );
  });
  return mount;
}

export function mountPublish(container: HTMLElement, client: SquantClient, project: () => ProjectSummary | undefined): TabMount {
  const { root, d, mount } = panel(container, "publish");
  const form = el("div", "sq-form");
  const row = (label: string, ctl: HTMLElement): HTMLElement => {
    const r = el("div", "sq-form__row");
    r.append(el("span", "sq-label", label), ctl);
    return r;
  };
  form.append(
    row("Name", d.own(TextInput({ value: "FSCORE", size: "sm", label: "App name" })).el),
    row(
      "Kind",
      d.own(
        Select({
          options: [
            { value: "dot", label: "dot (native)" },
            { value: "notebook", label: "notebook (App view)" },
          ],
          value: "dot",
          label: "App kind",
          onChange: () => undefined,
        }),
      ).el,
    ),
    row("Version", d.own(TextInput({ value: "1.1.0", size: "sm", label: "Version" })).el),
    row("Notes", d.own(TextInput({ value: "", placeholder: "Release notes", size: "sm", label: "Release notes" })).el),
  );
  const steps = el("ol", "sq-steps");
  const STEPS: readonly (readonly [string, string])[] = [
    ["Lint", "static checks, no execution"],
    ["Dry run", "in a fresh sandboxed worker"],
    ["Snapshot", "source + manifest hashes"],
    ["Tag", "the project commit"],
    ["Register", "in the app registry"],
  ];
  STEPS.forEach(([lead, rest], i) => {
    const li = el("li", "sq-steps__item");
    li.append(el("span", "sq-steps__n", String(i + 1)), el("span", "sq-steps__lead", lead), el("span", "sq-steps__rest", rest));
    li.title = `${lead} · ${rest}`;
    steps.append(li);
  });
  const go = d.own(Button({ label: "Publish", variant: "accent", size: "sm", disabled: true, title: M2_NOTE, onClick: () => undefined }));
  go.el.dataset["sqAction"] = "publish";
  const note = d.own(Statement({ lead: "Publishing is a preview here.", rest: M2_NOTE, size: "sm" }));
  const goRow = el("div", "sq-railpanel__actions");
  goRow.append(go.el);
  root.append(railHead("Publish", `from ${project()?.name ?? "the open project"}`), form, railHead("Pipeline", "runs in order on Publish", String(STEPS.length)), steps, goRow, note.el);
  const list = el("div", "sq-railpanel__list");
  const appsHead = railHead("Published apps", "in the app registry");
  root.append(appsHead, list);
  void client.control<AppSummary[]>("studio.app.list", {}).then((apps) => {
    if (d.disposed) return;
    appsHead.append(el("span", "sq-railhead__meta", String(apps.length)));
    if (apps.length === 0) {
      list.append(d.own(Statement({ lead: "Nothing published yet.", rest: "Published apps appear here with their versions.", size: "sm" })).el);
      return;
    }
    for (const a of apps) {
      const item = el("div", "sq-railpanel__item");
      item.title = `${a.title} · v${a.version} · ${a.origin}`;
      item.append(el("span", "sq-railpanel__code", `.${a.name}`), el("span", "sq-railpanel__title", a.title), el("span", "sq-railpanel__muted", `v${a.version}`), d.own(Chip({ text: a.origin, kind: "tag" })).el);
      list.append(item);
    }
  });
  return mount;
}

export function mountSchedules(container: HTMLElement, client: SquantClient): TabMount {
  const { root, d, mount } = panel(container, "schedules");
  void client.control<AppSummary[]>("studio.app.list", {}).then((apps) => {
    if (d.disposed) return;
    const rows = apps.filter((a) => a.schedule !== null).map((a) => ({ target: `.${a.name}`, cron: a.schedule ?? "", catchUp: "skip", last: a.last_run ?? "—" }));
    root.append(railHead("Schedules", "local, while Sentinel runs", String(rows.length)));
    if (rows.length === 0) {
      root.append(d.own(Statement({ lead: "No schedules.", rest: "Schedules run apps, notebooks or queries while Sentinel is running.", size: "sm" })).el);
      return;
    }
    const t = d.own(
      DataTable({
        columns: [
          { id: "target", header: "Target", value: (r: (typeof rows)[number]) => r.target },
          { id: "cron", header: "Cron · tz", value: (r) => r.cron },
          { id: "catchUp", header: "Catch-up", value: (r) => r.catchUp },
          { id: "last", header: "Last run", align: "right", value: (r) => (r.last === "—" ? "—" : r.last.slice(5, 16).replace("T", " ")) },
        ],
        rows,
        rowKey: (r) => r.target,
        size: "xs",
      }),
    );
    root.append(t.el, d.own(Statement({ lead: "Runs only while Sentinel is running.", rest: "Each run carries its trigger instant as as_of (Rule D3).", size: "sm" })).el);
  });
  return mount;
}
