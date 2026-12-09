// Studio toolbar (SPEC-0016 §4.3.2): project selector · New notebook · SQQ Editor · Run all /
// Interrupt / Restart (live engine, M3) · kernel status chip · environment / network / subprocess
// badges · as_of selector (Rule D3) · Present · Publish… · compact Help Center / Featured shortcuts
// (both are also QNT function tabs). Controls sit in groups separated by hairlines. When the panel
// is too narrow, whole groups move into a "More" menu (measured with ResizeObserver) so every action
// stays reachable. Arrow keys move focus between controls (roving tabindex; Home/End jump).
import { Button, type MenuItem, PanelToolbar, Segmented, Select, TextInput, attachTooltip, openMenu, openPopover } from "../../../ui";
import { TIMESTAMP_RE } from "../shared/params";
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
  /** Opens the Environment rail (overflow menu entry for the hidden badges). */
  onEnvironment?(): void;
}

export interface StudioToolbar {
  readonly el: HTMLElement;
  setProjects(list: readonly ProjectSummary[], activeId: string): void;
  setProject(p: ProjectSummary): void;
  setEnv(env: EnvStatus): void;
  setKernel(state: KernelState): void;
  /** Shows an as_of without firing `onAsOf`: "now" selects Now, an instant selects Fixed and fills it. */
  setAsOf(v: string): void;
  asOf(): string;
  /** Re-measures which groups fit (also runs on resize). */
  fit(): void;
  destroy(): void;
}

const KERNEL_LABEL: Readonly<Record<KernelState, string>> = { idle: "Idle", busy: "Busy", starting: "Starting", disconnected: "Disconnected", dead: "Dead" };
const KERNEL_TONE: Readonly<Record<KernelState, BadgeTone>> = { idle: "neutral", busy: "live", starting: "warn", disconnected: "warn", dead: "down" };
const LIVE_NOTE = "Arrives with the embedded notebook engine";

type GroupId = "project" | "notebook" | "kernel" | "env" | "asof" | "ship" | "learn";
/** Groups that may move into the More menu, in the order they collapse. */
const COLLAPSE_ORDER: readonly GroupId[] = ["env", "learn", "asof", "ship", "kernel"];

export function createStudioToolbar(a: ToolbarActions, kernelspec: string): StudioToolbar {
  const d = new Disposer();
  const tip = (node: HTMLElement, text: string | (() => string)): void => d.add(attachTooltip(node, text));
  const action = (b: { el: HTMLElement }, id: string): HTMLElement => {
    b.el.dataset["sqAction"] = id;
    return b.el;
  };
  let projects: readonly ProjectSummary[] = [];
  let envText = "environment";
  let kernelState: KernelState = "idle";
  const projectSel = d.own(Select<string>({ options: [], value: "", label: "Project", onChange: (v) => a.onProject(v) }));
  projectSel.el.classList.add("sq-tb__project");
  const newNb = d.own(Button({ icon: "plus", label: "New notebook", iconOnly: true, variant: "ghost", size: "md", onClick: () => a.onNewNotebook() }));
  const sqq = d.own(Button({ label: "SQQ Editor", icon: "pen", variant: "glass", size: "md", onClick: () => a.onSqqEditor() }));
  const runAll = d.own(Button({ icon: "forward", label: "Run all", iconOnly: true, variant: "ghost", size: "md", disabled: true, onClick: () => undefined }));
  const interrupt = d.own(Button({ icon: "close", label: "Interrupt kernel", iconOnly: true, variant: "ghost", size: "md", disabled: true, onClick: () => undefined }));
  const restart = d.own(Button({ icon: "refresh", label: "Restart kernel", iconOnly: true, variant: "ghost", size: "md", disabled: true, onClick: () => undefined }));
  for (const b of [runAll, interrupt, restart]) tip(b.el, `${b.el.getAttribute("aria-label") ?? ""} · ${LIVE_NOTE}`);
  tip(sqq.el, "Open the SQQ Builder · Ctrl+Shift+E");
  const kernel = Badge(`${kernelspec} · Idle`, "neutral", { dot: true });
  kernel.classList.add("sq-tb__kernel");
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
  const chooseMode = (id: string, focus: boolean): void => {
    fixed.el.hidden = id !== "fixed";
    asOf = id === "now" ? "now" : fixed.input.value;
    a.onAsOf(asOf);
    if (id === "fixed" && focus) fixed.input.focus();
    fit();
  };
  const mode = d.own(
    Segmented({
      items: [
        { id: "now", label: "Now" },
        { id: "fixed", label: "Fixed" },
      ],
      activeId: "now",
      size: "sm",
      onSelect: (id) => chooseMode(id, true),
    }),
  );
  const asOfLabel = el("span", "sq-label sq-tb__label", "As of");
  tip(asOfLabel, "Knowledge instant of every run (Rule D3): now, resolved per run, or a fixed RFC 3339 UTC instant");
  asOfBox.append(asOfLabel, mode.el, fixed.el);
  let presentOn = false;
  const togglePresent = (): void => {
    presentOn = !presentOn;
    present.update({ pressed: presentOn });
    a.onPresent(presentOn);
  };
  const present = d.own(Button({ label: "Present", variant: "ghost", size: "md", pressed: false, onClick: () => togglePresent() }));
  tip(present.el, "Present · hide code cells and show outputs");
  const publish = d.own(Button({ label: "Publish…", variant: "outline", size: "md", onClick: () => a.onPublish() }));
  // Help Center and Featured are QNT function tabs; the toolbar keeps compact shortcuts to them.
  const help = d.own(Button({ icon: "doc", label: "Help Center", iconOnly: true, variant: "ghost", size: "md", onClick: () => a.onHelp() }));
  const featured = d.own(Button({ icon: "star", label: "Featured apps", iconOnly: true, variant: "ghost", size: "md", onClick: () => a.onFeatured() }));
  tip(help.el, "Help Center · guides, examples and the SQQ reference");
  tip(featured.el, "Featured · curated apps and templates");
  tip(newNb.el, "New notebook from a template");
  // The project name may be cut by the select's width: its tooltip always holds the full name.
  let projectTipOff: () => void = () => undefined;
  const setProjectTip = (): void => {
    projectTipOff();
    projectTipOff = attachTooltip(projectSel.el, projects.find((p) => p.id === projectSel.el.dataset["value"])?.name ?? "Project");
  };
  setProjectTip();
  d.add(() => projectTipOff());

  const groups = new Map<GroupId, { box: HTMLElement; sep: HTMLElement | undefined }>();
  const group = (id: GroupId, sepBefore: boolean, ...kids: HTMLElement[]): HTMLElement[] => {
    const g = el("span", `sq-tb__group sq-tb__group--${id}`);
    g.setAttribute("role", "group");
    g.dataset["group"] = id;
    g.append(...kids);
    const s = sepBefore ? el("span", "vsep sq-tb__sep") : undefined;
    groups.set(id, { box: g, sep: s });
    return s !== undefined ? [s, g] : [g];
  };

  // ---- Overflow ("More") ----
  let moreMenu: { close(): void } | undefined;
  const setExpanded = (on: boolean): void => more.el.setAttribute("aria-expanded", String(on));
  const more = d.own(
    Button({
      icon: "more",
      label: "More toolbar actions",
      iconOnly: true,
      variant: "ghost",
      size: "md",
      onClick: () => {
        if (moreMenu !== undefined) {
          moreMenu.close();
          return;
        }
        const items = overflowItems();
        if (items.length === 0) return;
        setExpanded(true);
        moreMenu = openMenu(more.el, items, {
          align: "end",
          onClose: () => {
            moreMenu = undefined;
            setExpanded(false);
          },
        });
      },
    }),
  );
  more.el.classList.add("sq-tb__more");
  more.el.dataset["sqAction"] = "toolbar-more";
  more.el.setAttribute("aria-haspopup", "menu");
  setExpanded(false);
  more.el.hidden = true;
  d.add(() => moreMenu?.close());

  // As-of editor reachable from the overflow at any width: a small popover with the instant field.
  let asOfPop: { close(): void } | undefined;
  const openAsOfEditor = (): void => {
    asOfPop?.close();
    // The editor's own components live as long as the popover.
    const pd = new Disposer();
    const box = el("div", "sq-tb__asof-pop");
    box.dataset["sqAsofEditor"] = "";
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-label", "Set a fixed as_of instant");
    const lab = el("span", "sq-label sq-tb__label", "Fixed as_of (RFC 3339 UTC)");
    const err = el("span", "sq-tb__asof-err");
    err.setAttribute("aria-live", "polite");
    const apply = (v: string): void => {
      const t = v.trim();
      if (!TIMESTAMP_RE.test(t)) {
        field.update({ invalid: true });
        err.textContent = "Use an instant such as 2026-12-07T21:00:00Z.";
        return;
      }
      fixed.update({ value: t });
      asOfPop?.close();
      setMode("fixed", true);
    };
    const field = pd.own(TextInput({ value: fixed.input.value, size: "md", label: "Fixed as_of instant", placeholder: "YYYY-MM-DDTHH:MM:SSZ", onCommit: (v) => apply(v), onInput: () => field.update({ invalid: false }) }));
    const ok = pd.own(Button({ label: "Apply", variant: "glass", size: "sm", onClick: () => apply(field.input.value) }));
    ok.el.dataset["sqAction"] = "asof-apply";
    const now = pd.own(
      Button({
        label: "Use now",
        variant: "ghost",
        size: "sm",
        onClick: () => {
          asOfPop?.close();
          setMode("now", true);
        },
      }),
    );
    now.el.dataset["sqAction"] = "asof-now";
    const acts = el("div", "sq-tb__asof-acts");
    acts.append(now.el, ok.el);
    box.append(lab, field.el, err, acts);
    const anchor = more.el.hidden ? asOfBox : more.el;
    asOfPop = openPopover(anchor, box, {
      align: "end",
      width: 260,
      onClose: () => {
        asOfPop = undefined;
        pd.dispose();
      },
    });
    field.input.focus();
    field.input.select();
  };
  d.add(() => asOfPop?.close());
  tip(more.el, "More · actions that do not fit the panel width");
  const hiddenGroups = (): GroupId[] => COLLAPSE_ORDER.filter((id) => groups.get(id)?.box.hidden === true);
  const overflowItems = (): MenuItem[] => {
    const out: MenuItem[] = [];
    for (const id of hiddenGroups()) {
      if (out.length > 0) out.push({ separator: true });
      if (id === "env") {
        out.push({ section: "Environment" });
        out.push({ id: "env", label: envText, icon: "gear", onSelect: () => a.onEnvironment?.() });
        out.push({ id: "net", label: netB.textContent ?? "Network", disabled: true, disabledReason: "Project network policy", onSelect: () => undefined });
      } else if (id === "learn") {
        out.push({ section: "Learn" });
        out.push({ id: "help", label: "Help Center", icon: "doc", onSelect: () => a.onHelp() });
        out.push({ id: "featured", label: "Featured", icon: "star", onSelect: () => a.onFeatured() });
      } else if (id === "asof") {
        out.push({ section: "As of" });
        out.push({ id: "asof-now", label: "Now (resolved per run)", checked: asOf === "now", onSelect: () => setMode("now", true) });
        out.push({ id: "asof-fixed", label: `Fixed · ${fixed.input.value}`, checked: asOf !== "now", onSelect: () => setMode("fixed", true) });
        out.push({ id: "asof-edit", label: "Set fixed instant…", icon: "pen", onSelect: () => openAsOfEditor() });
      } else if (id === "ship") {
        out.push({ section: "Share" });
        out.push({ id: "present", label: "Present", checked: presentOn, onSelect: () => togglePresent() });
        out.push({ id: "publish", label: "Publish…", icon: "export", onSelect: () => a.onPublish() });
      } else if (id === "kernel") {
        out.push({ section: "Kernel" });
        out.push({ id: "kernel", label: `${kernelspec} · ${KERNEL_LABEL[kernelState]}`, disabled: true, disabledReason: LIVE_NOTE, onSelect: () => undefined });
      }
    }
    return out;
  };
  const setMode = (id: "now" | "fixed", fire: boolean): void => {
    mode.update({ activeId: id });
    if (fire) chooseMode(id, false);
    else {
      fixed.el.hidden = id !== "fixed";
      fit();
    }
  };

  const tb = d.own(
    PanelToolbar({
      left: [
        ...group("project", false, projectSel.el, action(newNb, "new-notebook")),
        ...group("notebook", true, action(sqq, "open-sqq-builder")),
        ...group("kernel", true, action(runAll, "run-all"), action(interrupt, "interrupt"), action(restart, "restart"), kernel),
      ],
      right: [
        ...group("env", false, envB, netB, subB),
        ...group("asof", true, asOfBox),
        ...group("ship", true, action(present, "present"), action(publish, "publish")),
        ...group("learn", true, action(help, "open-help"), action(featured, "open-featured")),
        more.el,
      ],
    }),
  );
  tb.el.classList.add("sq-tb");
  tb.el.setAttribute("aria-label", "Studio toolbar");

  // Hides whole groups (COLLAPSE_ORDER) until the row fits; jsdom (no layout) keeps everything.
  function fit(): void {
    const row = tb.el;
    for (const id of COLLAPSE_ORDER) {
      const g = groups.get(id);
      if (g === undefined) continue;
      g.box.hidden = false;
      if (g.sep !== undefined) g.sep.hidden = false;
    }
    more.el.hidden = true;
    if (row.clientWidth === 0 || row.scrollWidth <= row.clientWidth) return;
    more.el.hidden = false;
    for (const id of COLLAPSE_ORDER) {
      const g = groups.get(id);
      if (g === undefined) continue;
      g.box.hidden = true;
      if (g.sep !== undefined) g.sep.hidden = true;
      if (row.scrollWidth <= row.clientWidth) break;
    }
    // A right-hand group that leads after hiding keeps no separator in front of it.
    const firstRight = (["env", "asof", "ship", "learn"] as const).find((id) => groups.get(id)?.box.hidden === false);
    const lead = firstRight !== undefined ? groups.get(firstRight)?.sep : undefined;
    if (lead !== undefined) lead.hidden = true;
  }
  let ro: ResizeObserver | undefined;
  if (typeof ResizeObserver === "function") {
    ro = new ResizeObserver(() => fit());
    ro.observe(tb.el);
    d.add(() => ro?.disconnect());
  }

  // ---- Roving focus: arrows move between visible, enabled controls ----
  const stops = (): HTMLElement[] =>
    [...tb.el.querySelectorAll<HTMLElement>("button, input")].filter(
      (n) => !(n as HTMLButtonElement).disabled && n.closest("[hidden]") === null && !(n.classList.contains("ui-seg__item") && n.getAttribute("aria-checked") !== "true"),
    );
  const setRoving = (current: HTMLElement | undefined): void => {
    const list = stops();
    const cur = current !== undefined && list.includes(current) ? current : list[0];
    for (const n of tb.el.querySelectorAll<HTMLElement>("button")) n.tabIndex = n === cur ? 0 : -1;
  };
  d.on<FocusEvent>(tb.el, "focusin", (ev) => setRoving(ev.target as HTMLElement));
  d.on<KeyboardEvent>(
    tb.el,
    "keydown",
    (ev) => {
      const t = ev.target as HTMLElement;
      if (t.tagName === "INPUT") return;
      const keys = ["ArrowLeft", "ArrowRight", "Home", "End"];
      if (!keys.includes(ev.key)) return;
      const list = stops();
      const seg = t.closest(".ui-seg");
      const i = list.findIndex((n) => n === t || (seg !== null && seg.contains(n)));
      if (i < 0) return;
      ev.preventDefault();
      ev.stopPropagation();
      const next = ev.key === "Home" ? list[0] : ev.key === "End" ? list[list.length - 1] : list[(i + (ev.key === "ArrowRight" ? 1 : -1) + list.length) % list.length];
      next?.focus();
    },
    true,
  );
  setRoving(undefined);

  return {
    el: tb.el,
    setProjects(list, activeId) {
      projects = list;
      projectSel.update({ options: list.map((p) => ({ value: p.id, label: p.name })), value: activeId });
      projectSel.el.dataset["value"] = activeId;
      setProjectTip();
    },
    setProject(p) {
      if (projects.some((x) => x.id === p.id)) {
        projectSel.update({ value: p.id });
        projectSel.el.dataset["value"] = p.id;
        setProjectTip();
      }
      const net = networkText(p);
      setBadge(netB, `Network: ${net}`, net === "denied" ? "neutral" : "accent");
      subB.hidden = !p.allow_subprocess;
      fit();
    },
    setEnv(env) {
      envText = envBadgeText(env);
      setBadge(envB, envText, env.license_warnings.length > 0 ? "warn" : "neutral");
      envB.title = env.license_warnings.length > 0 ? `Licence warnings: ${env.license_warnings.join(", ")}` : `Environment ${env.fingerprint}`;
      fit();
    },
    setKernel(state) {
      kernelState = state;
      setBadge(kernel, `${kernelspec} · ${KERNEL_LABEL[state]}`, KERNEL_TONE[state]);
      kernel.dataset["sqKernel"] = state;
    },
    setAsOf(v) {
      asOf = v === "now" ? "now" : v;
      if (v !== "now") fixed.update({ value: v });
      setMode(v === "now" ? "now" : "fixed", false);
    },
    asOf: () => asOf,
    fit,
    destroy() {
      d.dispose();
    },
  };
}
