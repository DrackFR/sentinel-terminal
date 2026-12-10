// Company pack (batch M, PersonalBB parity): FDMT, COMP, SEGM, OWNN, MGMT, INS, FHLD, RELS, IDS and CNPJ over the
// host's `company.data` op; batch O adds the valuation pack (WACC, DCF, DCFMC, FFLD, SCORE, ERNM, EST, MODL), all
// computed by the host (Rule S4) — the panels send overrides and draw the answer. Batch M: over the
// host's `company.data` op (brapi v2 BYOK, CVM open data, BrasilAPI, GLEIF, OpenFIGI, SEC). Discovered by
// registry/bootstrap.ts through the `widgets/*/index.ts` glob. The CVM section of HDS lives in the equities
// pack and mounts this panel with the `holders` kind.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "./company.css";
import { createCompanyApi } from "./api";
import { estimateForm } from "./estimate-form";
import { mountCompanyWith, type Choice, type CompanySpec } from "./panel";

const opts = (values: readonly string[], label: (v: string) => string): { value: string; label: string }[] => values.map((v) => ({ value: v, label: label(v) }));
const YEARS: Choice = { param: "years", label: "Explicit years", initial: "5", options: opts(["5", "7", "10"], (v) => `${v} years`) };

const EQ: readonly string[] = ["EQ"];

export const SPECS: Readonly<Record<string, CompanySpec>> = {
  FDMT: { kind: "fdmt", noun: "Fundamentals", input: "many", brapi: true, placeholder: "PETR4 VALE3 ITUB4" },
  COMP: {
    kind: "comp",
    noun: "Comparables",
    input: "many",
    brapi: true,
    placeholder: "PETR4 (peers optional: PETR4 PRIO3 RECV3)",
    choices: [{ param: "n", label: "Peers", initial: "8", options: ["5", "8", "12", "15"].map((v) => ({ value: v, label: `${v} peers` })) }],
  },
  SEGM: {
    kind: "segm",
    noun: "Revenue segments",
    input: "many",
    brapi: true,
    placeholder: "PETR4",
    modes: [
      { id: "co", label: "Company" },
      { id: "cmp", label: "Compare" },
      { id: "list", label: "Activities" },
    ],
    noSymbol: ["cmp", "list"],
    textParam: { param: "activity", label: "Activity", mode: "cmp", placeholder: "activity code, e.g. oil.upstream" },
    choices: [
      {
        param: "period",
        label: "Period",
        initial: "annual",
        options: [
          { value: "annual", label: "Annual" },
          { value: "quarterly", label: "Quarterly" },
        ],
      },
    ],
  },
  OWNN: {
    kind: "ownn",
    noun: "Ownership network",
    input: "one",
    brapi: true,
    placeholder: "PETR4",
    modes: [
      { id: "co", label: "Company" },
      { id: "mkt", label: "Market" },
    ],
    noSymbol: ["mkt"],
    choices: [
      { param: "depth", label: "Depth", initial: "2", options: ["1", "2", "3", "4"].map((v) => ({ value: v, label: `${v} levels` })) },
      { param: "min", label: "Minimum stake", initial: "5", options: ["1", "5", "10", "25"].map((v) => ({ value: v, label: `≥ ${v}%` })) },
      {
        param: "pf",
        label: "Individuals",
        initial: "false",
        options: [
          { value: "false", label: "Companies" },
          { value: "true", label: "With individuals" },
        ],
      },
    ],
  },
  MGMT: { kind: "mgmt", noun: "Management", input: "one", placeholder: "PETR4" },
  INS: {
    kind: "ins",
    noun: "Insider trades",
    input: "one",
    brapi: true,
    placeholder: "PETR4",
    choices: [{ param: "months", label: "Window", initial: "12", options: ["3", "6", "12", "24", "60"].map((v) => ({ value: v, label: `${v} months` })) }],
  },
  FHLD: { kind: "fhld", noun: "Fund holders", input: "one", brapi: true, placeholder: "PETR4" },
  RELS: { kind: "rels", noun: "Related securities", input: "one", placeholder: "PETR4" },
  IDS: { kind: "ids", noun: "Identifiers", input: "id", placeholder: "PETR4 or a CNPJ" },
  CNPJ: { kind: "cnpj", noun: "Company registry", input: "id", placeholder: "PETR4 or a CNPJ" },
  // ---- batch O: valuation pack (overrides in %; an empty box keeps the host's default)
  WACC: {
    kind: "wacc",
    noun: "WACC",
    input: "one",
    brapi: true,
    placeholder: "PETR4",
    choices: [{ param: "debt", label: "Debt", initial: "net", options: [{ value: "net", label: "Net debt" }, { value: "gross", label: "Gross debt" }] }],
    fields: [
      { param: "rf", label: "Risk-free % (default DI1 10y)", placeholder: "rf %" },
      { param: "beta", label: "Beta (default 2y weekly vs IBOV)", placeholder: "beta" },
      { param: "erp", label: "Equity risk premium % (default 5)", placeholder: "ERP %" },
      { param: "crp", label: "Country risk premium % (default 0)", placeholder: "CRP %" },
      { param: "kd", label: "Pre-tax cost of debt %", placeholder: "Kd %" },
      { param: "tax", label: "Tax rate % (default 34)", placeholder: "tax %" },
    ],
  },
  DCF: {
    kind: "dcf",
    noun: "DCF",
    input: "one",
    brapi: true,
    placeholder: "PETR4",
    choices: [
      YEARS,
      { param: "method", label: "Terminal value", initial: "gordon", options: [{ value: "gordon", label: "Gordon growth" }, { value: "exit", label: "Exit multiple" }] },
      { param: "mid", label: "Discounting", initial: "1", options: [{ value: "1", label: "Mid-year" }, { value: "0", label: "End of year" }] },
    ],
    fields: [
      { param: "wacc", label: "WACC % (default from WACC)", placeholder: "WACC %" },
      { param: "g", label: "Terminal growth % (default 4)", placeholder: "g %" },
      { param: "exit", label: "Exit EV/EBITDA (default 8)", placeholder: "exit x" },
      { param: "growth", label: "Revenue growth %: 8, 12:4 (fade) or 10,8,6", placeholder: "growth %" },
      { param: "margin", label: "EBIT margin %: constant, a:b or per year", placeholder: "margin %" },
    ],
  },
  DCFMC: {
    kind: "dcfmc",
    noun: "DCF Monte Carlo",
    input: "one",
    brapi: true,
    placeholder: "PETR4",
    choices: [YEARS, { param: "n", label: "Draws", initial: "5000", options: opts(["1000", "5000", "20000"], (v) => `${v} draws`) }],
    fields: [
      { param: "wacc", label: "WACC % (default from WACC)", placeholder: "WACC %" },
      { param: "g", label: "Terminal growth % (default 4)", placeholder: "g %" },
      { param: "seed", label: "Random seed (default 7)", placeholder: "seed" },
    ],
  },
  FFLD: {
    kind: "ffld",
    noun: "Football field",
    input: "one",
    brapi: true,
    placeholder: "PETR4",
    fields: [
      { param: "wacc", label: "WACC % for the DCF bars", placeholder: "WACC %" },
      { param: "g", label: "Terminal growth % for the DCF bars", placeholder: "g %" },
    ],
  },
  SCORE: { kind: "score", noun: "Scores", input: "one", brapi: true, placeholder: "PETR4", choices: [{ param: "years", label: "Years", initial: "5", options: opts(["3", "5", "10"], (v) => `${v} years`) }] },
  ERNM: {
    kind: "ernm",
    noun: "Earnings move",
    input: "one",
    brapi: true,
    placeholder: "PETR4",
    choices: [{ param: "timing", label: "Release timing", initial: "amc", options: [{ value: "amc", label: "After close" }, { value: "bmo", label: "Before open" }] }],
    fields: [{ param: "date", label: "Next release date (YYYY-MM-DD; default estimated)", placeholder: "next release" }],
  },
  EST: { kind: "est", noun: "Estimates", input: "one", brapi: true, placeholder: "PETR4" },
  MODL: {
    kind: "modl",
    noun: "Estimates model",
    input: "one",
    placeholder: "PETR4",
    fields: [
      { param: "metric", label: "Metric key (revenue, ebitda, eps…)", placeholder: "metric" },
      { param: "period", label: "Period (2026 or 2026Q1)", placeholder: "period" },
    ],
  },
};

const TITLES: Readonly<Record<string, string>> = {
  FDMT: "Fundamentals table",
  COMP: "Comparable companies",
  SEGM: "Revenue segments",
  OWNN: "Ownership network",
  MGMT: "Company management",
  INS: "Insider trades",
  FHLD: "Funds holding the stock",
  RELS: "Related securities",
  IDS: "Identifier map",
  CNPJ: "Company registry (Brazil)",
  WACC: "Cost of capital (WACC)",
  DCF: "Discounted cash flow",
  DCFMC: "DCF Monte Carlo",
  FFLD: "Valuation football field",
  SCORE: "Piotroski, Altman, Beneish",
  ERNM: "Implied earnings move",
  EST: "My estimates and surprises",
  MODL: "Estimates model",
};

function bind(code: string): WidgetRegistration["mount"] {
  const spec = SPECS[code];
  if (spec === undefined) throw new Error(`no company spec for ${code}`);
  if (code === "EST") {
    return (container: HTMLElement, ctx: WidgetMountContext) => {
      const api = createCompanyApi();
      return mountCompanyWith(container, ctx, api, spec, { addon: (hooks) => estimateForm(api, hooks) });
    };
  }
  return (container: HTMLElement, ctx: WidgetMountContext) => mountCompanyWith(container, ctx, createCompanyApi(), spec);
}

// Filing and end-of-day data: the badge is `*` (reported by the panel), never STALE.
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = Object.keys(SPECS).map((code) => ({
  codes: [code],
  title: TITLES[code] ?? code,
  supportedAssetClasses: EQ,
  freshnessMode: "eod" as const,
  mount: bind(code),
}));
