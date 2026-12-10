// Company pack (batch M, PersonalBB parity): FDMT, COMP, SEGM, OWNN, MGMT, INS, FHLD, RELS, IDS and CNPJ over the
// host's `company.data` op (brapi v2 BYOK, CVM open data, BrasilAPI, GLEIF, OpenFIGI, SEC). Discovered by
// registry/bootstrap.ts through the `widgets/*/index.ts` glob. The CVM section of HDS lives in the equities
// pack and mounts this panel with the `holders` kind.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "./company.css";
import { createCompanyApi } from "./api";
import { mountCompanyWith, type CompanySpec } from "./panel";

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
};

function bind(code: string): WidgetRegistration["mount"] {
  const spec = SPECS[code];
  if (spec === undefined) throw new Error(`no company spec for ${code}`);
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
