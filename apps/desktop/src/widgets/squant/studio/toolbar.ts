// Studio toolbar (SPEC-0016 §4.3.2): project selector · New notebook · SQQ Editor · Run all /
// Interrupt / Restart (live engine, M3) · kernel status chip · environment / network / subprocess
// badges · as_of selector (Rule D3) · Present · Publish… · Help Center · Featured.
import { Button, PanelToolbar, Segmented, Select, TextInput, attachTooltip } from "../../../ui";
import { TIMESTAMP_RE } from "../apps/params";
import { Disposer, el } from "../shared/dom";
import type { EnvStatus, KernelState, ProjectSummary } from "../shared/dto";
import { Badge, type BadgeTone, setBadge } from "../shared/primitives";
import { envBadgeText, networkText } from "./rail-panels";

export interface ToolbarActions {
  onProject(id: string): void;
  onSqqEditor(): void;
  onAsOf(asOf: string): void;
  onPresent(on: boolean): void;
  onPublish(): void;
  onHelp(): void;
  onFeatured(): void;
  onNewNotebook(): void;
}

export interface StudioToolbar {
  readonly el: HTMLElement;
  setProjects(list: readonly ProjectSummary[], activeId: string): void;
  setProject(p: ProjectSummary): void;
  setEnv(env: EnvStatus): void;
  setKernel(state: KernelState): void;
  asOf(): string;
  destroy(): void;
}

const KERNEL_LABEL: Readonly<Record<KernelState, string>> = { idle: "Idle", busy: "Busy", starting: "Starting", disconnected: "Disconnected", dead: "Dead" };
const KERNEL_TONE: Readonly<Record<KernelState, BadgeTone>> = { idle: "neutral", busy: "live", starting: "warn", disconnected: "warn", dead: "down" };
const LIVE_NOTE = "Arrives with the embedded notebook engine";

export function createStudioToolbar(a: ToolbarActions, kernelspec: string): StudioToolbar {
  const d = new Disposer();
  const tip = (node: HTMLElement, text: string): void => d.add(attachTooltip(node, text));
  const action = (b: { el: HTMLElement }, id: string): HTMLElement => {
    b.el.dataset["sqAction"] = id;
    return b.el;
  };
  let projects: readonly ProjectSummary[] = [];
  const projectSel = d.own(Select<string>({ options: [], value: "", label: "Project", onChange: (v) => a.onProject(v) }));
  projectSel.el.classList.add("sq-tb__project");
  const newNb = d.own(Button({ icon: "plus", label: "New notebook", iconOnly: true, variant: "ghost", size: "md", title: "New notebook from a template", onClick: () => a.onNewNotebook() }));
  const sqq = d.own(Button({ label: "SQQ Editor", icon: "pen", variant: "glass", size: "md", title: "Open the SQQ Builder (Ctrl+Shift+E)", onClick: () => a.onSqqEditor() }));
  const runAll = d.own(Button({ icon: "forward", label: "Run all", iconOnly: true, variant: "ghost", size: "md", disabled: true, onClick: () => undefined }));
  const interrupt = d.own(Button({ icon: "close", label: "Interrupt kernel", iconOnly: true, variant: "ghost", size: "md", disabled: true, onClick: () => undefined }));
  const restart = d.own(Button({ icon: "refresh", label: "Restart kernel", iconOnly: true, variant: "ghost", size: "md", disabled: true, onClick: () => undefined }));
  for (const b of [runAll, interrupt, restart]) tip(b.el, `${b.el.getAttribute("aria-label") ?? ""} · ${LIVE_NOTE}`);
  const kernel = Badge(`${kernelspec} · Idle`, "neutral", { dot: true });
  kernel.dataset["sqKernel"] = "idle";
  kernel.setAttribute("role", "status");
  const envB = Badge("environment", "neutral");
  envB.dataset["sqBadge"] = "env";
  const netB = Badge("Network: denied", "neutral");
  netB.dataset["sqBadge"] = "network";
  const subB = Badge("Subprocess allowed", "warn");
  subB.dataset["sqBadge"] = "subprocess";
  subB.hidden = true;
  tip(subB, "This project lets its kernels create processes (allow_subprocess = true).");

  // as_of selector: Now | Fixed instant (RFC 3339 UTC).
  let asOf = "now";
  const asOfBox = el("span", "sq-tb__asof");
  asOfBox.dataset["sqAsof"] = "";
  const fixed = d.own(
    TextInput({
      value: "2026-12-07T21:00:00Z",
      size: "sm",
      label: "Fixed as_of instant",
      placeholder: "YYYY-MM-DDTHH:MM:SSZ",
      onCommit: (v) => {
        if (TIMESTAMP_RE.test(v)) {
          asOf = v;
          a.onAsOf(v);
        }
      },
    }),
  );
  fixed.el.hidden = true;
  const mode = d.own(
    Segmented({
      items: [
        { id: "now", label: "Now" },
        { id: "fixed", label: "Fixed" },
      ],
      activeId: "now",
      size: "sm",
      onSelect: (id) => {
        fixed.el.hidden = id !== "fixed";
        asOf = id === "now" ? "now" : fixed.input.value;
        a.onAsOf(asOf);
        if (id === "fixed") fixed.input.focus();
      },
    }),
  );
  asOfBox.append(el("span", "sq-label", "As of"), mode.el, fixed.el);
  let presentOn = false;
  const present = d.own(
    Button({
      label: "Present",
      variant: "ghost",
      size: "md",
      pressed: false,
      title: "Hide code cells and show outputs",
      onClick: () => {
        presentOn = !presentOn;
        present.update({ pressed: presentOn });
        a.onPresent(presentOn);
      },
    }),
  );
  const publish = d.own(Button({ label: "Publish…", variant: "outline", size: "md", onClick: () => a.onPublish() }));
  const help = d.own(Button({ label: "Help Center", variant: "ghost", size: "md", onClick: () => a.onHelp() }));
  const featured = d.own(Button({ label: "Featured", variant: "ghost", size: "md", onClick: () => a.onFeatured() }));
  const tb = d.own(
    PanelToolbar({
      left: [
        projectSel.el,
        action(newNb, "new-notebook"),
        action(sqq, "open-sqq-builder"),
        el("span", "vsep"),
        action(runAll, "run-all"),
        action(interrupt, "interrupt"),
        action(restart, "restart"),
        kernel,
      ],
      right: [envB, netB, subB, asOfBox, action(present, "present"), action(publish, "publish"), el("span", "vsep"), action(help, "open-help"), action(featured, "open-featured")],
    }),
  );
  tb.el.classList.add("sq-tb");
  return {
    el: tb.el,
    setProjects(list, activeId) {
      projects = list;
      projectSel.update({ options: list.map((p) => ({ value: p.id, label: p.name })), value: activeId });
    },
    setProject(p) {
      if (projects.some((x) => x.id === p.id)) projectSel.update({ value: p.id });
      const net = networkText(p);
      setBadge(netB, `Network: ${net}`, net === "denied" ? "neutral" : "accent");
      subB.hidden = !p.allow_subprocess;
    },
    setEnv(env) {
      setBadge(envB, envBadgeText(env), env.license_warnings.length > 0 ? "warn" : "neutral");
      envB.title = env.license_warnings.length > 0 ? `Licence warnings: ${env.license_warnings.join(", ")}` : `Environment ${env.fingerprint}`;
    },
    setKernel(state) {
      setBadge(kernel, `${kernelspec} · ${KERNEL_LABEL[state]}`, KERNEL_TONE[state]);
      kernel.dataset["sqKernel"] = state;
    },
    asOf: () => asOf,
    destroy() {
      d.dispose();
    },
  };
}
