// SQuant widget pack (SPEC-0016 §4.5): `QNT` (Studio + Help Center + Featured), `WIDGETS` (app
// gallery), the seven built-in sample dot-apps and `.*` (user dot-apps, resolved by the SPEC-0015
// `findWidget` fallback). Discovered by the existing `../widgets/*/index.ts` glob of the registry.
import "./shared/squant.css";
import type { WidgetRegistration } from "../../registry/contracts";
import { mountWidgetsGallery } from "./apps/gallery";
import { mountDotApp } from "./apps/host";
import { mountQnt } from "./studio/qnt";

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

const QNT: WidgetRegistration = {
  codes: ["QNT"],
  title: "SQuant Studio",
  supportedAssetClasses: [],
  mount: (container, ctx) => mountQnt(container, ctx),
};

const WIDGETS: WidgetRegistration = {
  codes: ["WIDGETS"],
  title: "SQuant apps",
  supportedAssetClasses: [],
  mount: (container, ctx) => mountWidgetsGallery(container, ctx),
};

const SAMPLES: readonly WidgetRegistration[] = SAMPLE_APPS.map(([code, title]) => ({
  codes: [code],
  title,
  supportedAssetClasses: [],
  mount: (container, ctx) => mountDotApp(container, ctx),
}));

/** User dot-apps: resolved through SPEC-0015 M3's `.*` fallback in `findWidget`. */
const DOT_APPS: WidgetRegistration = {
  codes: [".*"],
  title: "SQuant app",
  supportedAssetClasses: [],
  mount: (container, ctx) => mountDotApp(container, ctx),
};

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [QNT, WIDGETS, ...SAMPLES, DOT_APPS, ...siblingRegistrations(extensionModules)];
