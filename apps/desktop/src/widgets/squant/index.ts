// SQuant widget pack (SPEC-0016 §4.5): `QNT` (Studio + Help Center + Featured), `WIDGETS` (app
// gallery), the seven built-in sample dot-apps and `.*` (user dot-apps, resolved by the SPEC-0015
// `findWidget` fallback). Discovered by the existing `../widgets/*/index.ts` glob of the registry.
//
// Lazy split (SPEC-0016 A1.1, GitHub issue 104): this entry is in the shell's first-paint bundle, so it
// holds only the registrations, the shell adapter and a tiny loading stub. `mount` imports the
// `studio` chunk group (Studio, Help Center, Featured, SQQ) or the `apps` chunk group (dot-app host,
// renderers, WIDGETS) on first use; each brings its own CSS. The Studio group reaches `apps` only
// through the injected `loadApps` loader.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import { type SquantShell, adaptShell } from "./shared/host";
import type { AppServices } from "./shared/services";

/** Built-in sample apps (SPEC-0016 §4.13), in §4.12 card order. */
export const SAMPLE_APPS: readonly (readonly [code: string, title: string])[] = [
  [".FSCORE", "Factor Scoring Dashboard"],
  [".OSCBT", "Oscillator Backtest"],
  [".BONDRV", "Bond Relative Value"],
  [".EQRV", "Equity Relative Value"],
  [".ECODASH", "Economics Dashboard"],
  [".TECHA", "Technical Analysis"],
  [".EARNMON", "Earnings Season Factor Monitor"],
];
export const SAMPLE_CODES: readonly string[] = SAMPLE_APPS.map(([c]) => c);

/** Codes SPEC-0017's registrations may never claim (SPEC-0024 owns them). */
const RESERVED_FOR_OTHERS = new Set(["PORT", "PRTU"]);

const extensionModules: Readonly<Record<string, unknown>> = import.meta.glob("./*/registration.ts", { eager: true });

function isRegistration(v: unknown): v is WidgetRegistration {
  return typeof v === "object" && v !== null && Array.isArray((v as WidgetRegistration).codes) && typeof (v as WidgetRegistration).mount === "function";
}

/** `SQUANT_REGISTRATIONS` of sibling modules (SPEC-0017), minus any claim on a reserved code. */
export function siblingRegistrations(modules: Readonly<Record<string, unknown>>): WidgetRegistration[] {
  const out: WidgetRegistration[] = [];
  for (const path of Object.keys(modules).sort()) {
    const mod = modules[path];
    const list = typeof mod === "object" && mod !== null ? (mod as Record<string, unknown>)["SQUANT_REGISTRATIONS"] : undefined;
    if (!Array.isArray(list)) continue;
    for (const r of list) {
      if (isRegistration(r) && !r.codes.some((c) => RESERVED_FOR_OTHERS.has(c.toUpperCase()))) out.push(r);
    }
  }
  return out;
}

interface Mounted {
  unmount(): void;
  setVisible(visible: boolean): void;
}

/** The `apps` chunk group (memoised by the module loader). */
const loadAppsChunk = (): Promise<typeof import("./apps/services")> => import("./apps/services");
const loadApps = (): Promise<AppServices> => loadAppsChunk().then((m) => m.APP_SERVICES);

/**
 * Mounts a stub at once (an empty busy root, so the panel paints and capture tooling waits) and the
 * real body when its chunk has loaded. Visibility and unmount before the load are honoured.
 */
export function lazyMount(container: HTMLElement, ctx: WidgetMountContext, load: (shell: SquantShell) => Promise<(container: HTMLElement) => Mounted>): Mounted {
  const shell = adaptShell(container, ctx);
  const stub = document.createElement("div");
  stub.className = "sq-lazy";
  stub.dataset["busy"] = "true";
  stub.setAttribute("aria-busy", "true");
  container.append(stub);
  shell.setBusy(true);
  let inner: Mounted | undefined;
  let visible = true;
  let disposed = false;
  const settle = (): void => {
    stub.remove();
    shell.setBusy(false);
  };
  load(shell).then(
    (mount) => {
      if (disposed) return;
      settle();
      inner = mount(container);
      if (!visible) inner.setVisible(false);
    },
    () => {
      if (disposed) return;
      delete stub.dataset["busy"];
      stub.removeAttribute("aria-busy");
      stub.textContent = "This SQuant view could not be loaded. Close the panel and open it again.";
      shell.setBusy(false);
    },
  );
  return {
    unmount() {
      disposed = true;
      inner?.unmount();
      inner = undefined;
      if (stub.isConnected) settle();
    },
    setVisible(v) {
      visible = v;
      stub.hidden = !v;
      inner?.setVisible(v);
    },
  };
}

const QNT: WidgetRegistration = {
  codes: ["QNT"],
  title: "SQuant Studio",
  supportedAssetClasses: [],
  mount: (container, ctx) => lazyMount(container, ctx, (shell) => import("./studio/qnt").then((m) => (c: HTMLElement) => m.mountQnt(c, shell, { loadApps }))),
};

const WIDGETS: WidgetRegistration = {
  codes: ["WIDGETS"],
  title: "SQuant apps",
  supportedAssetClasses: [],
  mount: (container, ctx) => lazyMount(container, ctx, (shell) => loadAppsChunk().then((m) => (c: HTMLElement) => m.mountWidgetsGallery(c, shell))),
};

const mountApp = (container: HTMLElement, ctx: WidgetMountContext): Mounted =>
  lazyMount(container, ctx, (shell) => loadAppsChunk().then((m) => (c: HTMLElement) => m.mountDotApp(c, shell)));

const SAMPLES: readonly WidgetRegistration[] = SAMPLE_APPS.map(([code, title]) => ({
  codes: [code],
  title,
  supportedAssetClasses: [],
  mount: mountApp,
}));

/** User dot-apps: resolved through SPEC-0015 M3's `.*` fallback in `findWidget`. */
const DOT_APPS: WidgetRegistration = {
  codes: [".*"],
  title: "SQuant app",
  supportedAssetClasses: [],
  mount: mountApp,
};

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [QNT, WIDGETS, ...SAMPLES, DOT_APPS, ...siblingRegistrations(extensionModules)];
