// Portfolio pack (batch R, PersonalBB parity): PORT, ALOC, VTGT, PLAN, LOOK, RMSI, RMST, UDF and JRNL over the
// host's `portfolio.board` / `portfolio.write` ops (the host's append-only ledger, custom fields, journal and
// allocation sleeves; brapi Pro B3 prices, personal-use Yahoo only when enabled). Discovered by
// registry/bootstrap.ts through the `widgets/*/index.ts` glob.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../company/company.css";
import "./portfolio.css";
import { createPortfolioApi, type PortfolioWriteReq } from "./api";
import { mountPortfolioWith, opt, parseMembers, parseNum, type Field, type FormSpec, type PortfolioSpec } from "./panel";

/** RMST follows the linked equity; the other boards read the user's own book. */
const CLASSES: Readonly<Record<string, readonly string[]>> = { RMST: ["EQ"] };

const opts = (values: readonly string[]): { value: string; label: string }[] => values.map((v) => ({ value: v, label: v }));

export const LEDGER_KINDS = ["BUY", "SELL", "DIVIDEND", "JCP", "FEE", "DEPOSIT", "WITHDRAW", "SPLIT"] as const;
export const IDEA_STAGES = ["IDEA", "WIP", "ACTIVE", "APPROVED", "INVESTED", "EXITED", "PASSED"] as const;
export const UDF_KINDS = ["enum", "text", "longtext", "number", "price", "percent", "date", "tickers"] as const;
export const JOURNAL_KINDS = ["NOTE", "THESIS", "DECISION", "REVIEW"] as const;
export const SLEEVE_METHODS = ["FIXED", "EW", "IVOL", "RP"] as const;

// ------------------------------------------------------------------ forms

export const LEDGER_ADD: FormSpec = {
  id: "ledger_add",
  label: "Add a ledger line",
  fields: [
    { param: "kind", label: "Kind", options: opts(LEDGER_KINDS) },
    { param: "trade_date", label: "Date", placeholder: "YYYY-MM-DD" },
    { param: "ticker", label: "Ticker", placeholder: "PETR4" },
    { param: "qty", label: "Quantity", placeholder: "100" },
    { param: "price", label: "Price", placeholder: "30,50 (split: ratio)" },
    { param: "amount", label: "Amount", placeholder: "cash lines" },
    { param: "account", label: "Account", placeholder: "optional" },
    { param: "currency", label: "Currency", placeholder: "BRL" },
    { param: "note", label: "Note", placeholder: "optional" },
  ],
  build: (v) => {
    const kind = v["kind"] ?? "BUY";
    const trade = ["BUY", "SELL", "SPLIT"].includes(kind);
    const ticker = opt(v["ticker"])?.toUpperCase();
    if (trade && ticker === undefined) return "A trade needs a ticker.";
    const qty = parseNum(v["qty"]);
    const price = parseNum(v["price"]);
    const amount = parseNum(v["amount"]);
    if ((kind === "BUY" || kind === "SELL") && (qty === undefined || price === undefined)) return "A trade needs a quantity and a price.";
    if (!trade && amount === undefined) return "A cash line needs an amount.";
    const entry: PortfolioWriteReq & { action: "ledger_add" } = { action: "ledger_add", entry: { kind, trade_date: (v["trade_date"] ?? "").trim() } };
    const e = entry.entry;
    if (ticker !== undefined) e.ticker = ticker;
    if (qty !== undefined) e.qty = qty;
    if (price !== undefined) e.price = price;
    if (amount !== undefined) e.amount = amount;
    const account = opt(v["account"]);
    if (account !== undefined) e.account = account;
    const ccy = opt(v["currency"])?.toUpperCase();
    if (ccy !== undefined) e.currency = ccy;
    const note = opt(v["note"]);
    if (note !== undefined) e.note = note;
    return entry;
  },
};

export const LEDGER_REVERSE: FormSpec = {
  id: "ledger_reverse",
  label: "Reverse a line",
  fields: [
    { param: "id", label: "Line #", placeholder: "the # column of LEDGER" },
    { param: "note", label: "Why", placeholder: "optional" },
  ],
  build: (v) => {
    const id = parseNum(v["id"]);
    if (id === undefined || !Number.isInteger(id) || id <= 0) return "Type the line's # from the LEDGER view.";
    const note = opt(v["note"]);
    return note === undefined ? { action: "ledger_reverse", id } : { action: "ledger_reverse", id, note };
  },
};

export const LEDGER_IMPORT: FormSpec = {
  id: "ledger_import",
  label: "Import CSV",
  fields: [{ param: "csv", label: "CSV", long: true, placeholder: "tipo;data;ativo;quantidade;preco;valor\nCOMPRA;05/01/2026;PETR4;100;30,50;" }],
  build: (v) => {
    const csv = v["csv"] ?? "";
    if (csv.trim() === "") return "Paste the CSV first (a header line, then one line per entry).";
    return { action: "ledger_import", csv };
  },
};

export const UDF_SET: FormSpec = {
  id: "udf_set",
  label: "Set a field",
  fields: [
    { param: "ticker", label: "Ticker", placeholder: "the box's ticker" },
    { param: "field", label: "Field", placeholder: "UD_BUYSIDE_EQ_IDEA_STAGE" },
    { param: "value", label: "Value", placeholder: "empty clears" },
  ],
  build: (v, ctx) => {
    const ticker = (opt(v["ticker"]) ?? ctx.key.split(/[\s:]/)[0] ?? "").toUpperCase();
    if (ticker === "") return "Type a ticker.";
    const field = (opt(v["field"]) ?? "").toUpperCase();
    if (!field.startsWith("UD_")) return "Fields start with UD_ (see the UDF list).";
    const value = opt(v["value"]);
    return value === undefined ? { action: "udf_set", ticker, field } : { action: "udf_set", ticker, field, value };
  },
};

export const STAGE_SET: FormSpec = {
  id: "stage_set",
  label: "Move an idea",
  fields: [
    { param: "ticker", label: "Ticker", placeholder: "PETR4" },
    { param: "value", label: "Stage", options: opts(IDEA_STAGES) },
  ],
  build: (v, ctx) => {
    const ticker = (opt(v["ticker"]) ?? ctx.key).toUpperCase();
    if (ticker === "") return "Type a ticker.";
    return { action: "udf_set", ticker, field: "UD_BUYSIDE_EQ_IDEA_STAGE", value: v["value"] ?? "IDEA" };
  },
};

export const UDF_DEFINE: FormSpec = {
  id: "udf_define",
  label: "Define a field",
  fields: [
    { param: "field", label: "Field", placeholder: "UD_MOAT" },
    { param: "label", label: "Label", placeholder: "Moat" },
    { param: "kind", label: "Kind", options: opts(UDF_KINDS) },
    { param: "options", label: "Options", placeholder: "enum: WIDE NARROW NONE" },
    { param: "description", label: "Description", placeholder: "optional" },
  ],
  build: (v) => {
    const field = (opt(v["field"]) ?? "").toUpperCase();
    if (!/^UD_[A-Z0-9_]+$/.test(field)) return "A field is UD_ then letters, digits or _.";
    const label = opt(v["label"]);
    if (label === undefined) return "Give the field a label.";
    const kind = v["kind"] ?? "text";
    const options = (v["options"] ?? "")
      .split(/[\s,;]+/)
      .map((s) => s.trim().toUpperCase())
      .filter((s) => s !== "");
    if (kind === "enum" && options.length === 0) return "An enum field needs its options.";
    const description = opt(v["description"]);
    return { action: "udf_define", def: { field, label, kind, options, ...(description === undefined ? {} : { description }) } };
  },
};

export const UDF_UNDEFINE: FormSpec = {
  id: "udf_undefine",
  label: "Remove a field",
  fields: [{ param: "field", label: "Field", placeholder: "UD_MOAT (values are kept)" }],
  build: (v) => {
    const field = (opt(v["field"]) ?? "").toUpperCase();
    return field === "" ? "Type the field." : { action: "udf_undefine", field };
  },
};

export const JOURNAL_PUT: FormSpec = {
  id: "journal_put",
  label: "Write a note",
  fields: [
    { param: "date", label: "Date", placeholder: "YYYY-MM-DD" },
    { param: "kind", label: "Kind", options: opts(JOURNAL_KINDS) },
    { param: "ticker", label: "Ticker", placeholder: "optional" },
    { param: "title", label: "Title" },
    { param: "tags", label: "Tags", placeholder: "oil, dividends" },
    { param: "id", label: "Id", placeholder: "to edit a note" },
    { param: "body", label: "Body", long: true },
  ],
  build: (v, ctx) => {
    const title = opt(v["title"]);
    if (title === undefined) return "A note needs a title.";
    const ticker = (opt(v["ticker"]) ?? ctx.key.split(/\s/)[0] ?? "").toUpperCase();
    const tags = (v["tags"] ?? "")
      .split(/[,;]+/)
      .map((s) => s.trim())
      .filter((s) => s !== "");
    const id = opt(v["id"]);
    return {
      action: "journal_put",
      doc: { ...(id === undefined ? {} : { id }), date: (v["date"] ?? ctx.today).trim(), kind: v["kind"] ?? "NOTE", ...(ticker === "" ? {} : { ticker }), title, body: v["body"] ?? "", tags },
    };
  },
};

export const JOURNAL_DELETE: FormSpec = {
  id: "journal_delete",
  label: "Delete a note",
  fields: [{ param: "id", label: "Id", placeholder: "the Id column" }],
  build: (v) => {
    const id = opt(v["id"]);
    return id === undefined ? "Type the note's Id." : { action: "journal_delete", id };
  },
};

export const SLEEVE_PUT: FormSpec = {
  id: "sleeve_put",
  label: "Save a sleeve",
  fields: [
    { param: "name", label: "Name", placeholder: "Brazil equity" },
    { param: "target_pct", label: "Target %", placeholder: "60" },
    { param: "band_pct", label: "Band %", placeholder: "5" },
    { param: "method", label: "Weights", options: opts(SLEEVE_METHODS) },
    { param: "members", label: "Members", placeholder: "PETR4:50 ITUB4:50" },
    { param: "asset_class", label: "Class", placeholder: "optional" },
    { param: "id", label: "Id", placeholder: "to edit a sleeve" },
  ],
  build: (v) => {
    const name = opt(v["name"]);
    if (name === undefined) return "A sleeve needs a name.";
    const target = parseNum(v["target_pct"]);
    if (target === undefined) return "A sleeve needs a target %.";
    const members = parseMembers(v["members"] ?? "");
    if (members.length === 0) return "A sleeve needs members.";
    const method = v["method"] ?? "FIXED";
    if (method === "FIXED" && members.some((m) => m.weight_pct === undefined)) return "FIXED weights: give every member a weight (PETR4:50).";
    const band = parseNum(v["band_pct"]);
    const id = opt(v["id"]);
    const cls = opt(v["asset_class"]);
    return {
      action: "sleeve_put",
      doc: { ...(id === undefined ? {} : { id }), name, target_pct: target, ...(band === undefined ? {} : { band_pct: band }), method, members, ...(cls === undefined ? {} : { asset_class: cls }) },
    };
  },
};

export const SLEEVE_DELETE: FormSpec = {
  id: "sleeve_delete",
  label: "Delete a sleeve",
  fields: [{ param: "id", label: "Id", placeholder: "the Id column" }],
  build: (v) => {
    const id = opt(v["id"]);
    return id === undefined ? "Type the sleeve's Id." : { action: "sleeve_delete", id };
  },
};

// ------------------------------------------------------------------ specs

const choice = (param: string, label: string, initial: string, values: readonly [string, string][]): Field => ({
  param,
  label,
  initial,
  options: values.map(([value, l]) => ({ value, label: l })),
});

const field = (param: string, label: string, placeholder: string): Field => ({ param, label, placeholder });

export const SPECS: Readonly<Record<string, PortfolioSpec>> = {
  PORT: {
    board: "port",
    noun: "Portfolio",
    key: "none",
    modes: [
      { id: "port", label: "Positions" },
      { id: "ledger", label: "Ledger" },
    ],
    forms: [LEDGER_ADD, LEDGER_REVERSE, LEDGER_IMPORT],
  },
  ALOC: {
    board: "aloc",
    noun: "Allocation",
    key: "none",
    params: [choice("cash", "Cash", "0", [["0", "Without cash"], ["1", "With cash"]])],
    forms: [SLEEVE_PUT, SLEEVE_DELETE],
  },
  VTGT: {
    board: "vtgt",
    noun: "Volatility target",
    key: "list",
    keyPlaceholder: "empty = ledger, or PETR4 VALE3 ITUB4",
    params: [
      field("target", "Target vol %", "target vol % (15)"),
      choice("model", "Model", "garch", [["garch", "GARCH"], ["ewma", "EWMA"]]),
      choice("method", "Method", "ivol", [["ivol", "Inverse vol"], ["rp", "Risk parity"], ["scale", "Scale current"]]),
      choice("window", "Window", "1y", [["6m", "6M"], ["1y", "1Y"], ["2y", "2Y"]]),
      choice("lot", "Lots", "auto", [["auto", "B3 lots"], ["100", "Lots of 100"], ["1", "Units"], ["frac", "Fractional"]]),
      field("max", "Max weight %", "max weight %"),
      field("lev", "Leverage", "leverage (1)"),
      field("capital", "Capital", "capital (ledger)"),
    ],
  },
  PLAN: {
    board: "plan",
    noun: "Financial plan",
    key: "none",
    params: [
      field("initial", "Initial wealth", "initial (ledger)"),
      field("contrib", "Monthly contribution", "contribution / month"),
      field("cgrowth", "Contribution growth %", "contribution growth %/yr"),
      field("years", "Years to retire", "years to retire (20)"),
      field("horizon", "Horizon (years)", "horizon years"),
      field("income", "Monthly income", "retirement income / month"),
      field("target", "Target wealth", "target wealth"),
      field("ret", "Real return %", "real return % (4)"),
      field("vol", "Volatility %", "vol % (12)"),
      field("infl", "Inflation %", "inflation % (4)"),
      field("paths", "Paths", "paths (2000)"),
      field("seed", "Seed", "seed"),
    ],
  },
  LOOK: { board: "look", noun: "Look-through", key: "list", keyPlaceholder: "empty = ledger, or BOVA11:50 PETR4:30" },
  RMSI: {
    board: "rmsi",
    noun: "Idea pipeline",
    key: "none",
    params: [field("stages", "Stages", "stages, e.g. WIP ACTIVE"), choice("prices", "Prices", "1", [["1", "With prices"], ["0", "Without prices"]])],
    forms: [STAGE_SET, UDF_SET],
  },
  RMST: { board: "rmst", noun: "Research tearsheet", key: "ticker", keyPlaceholder: "PETR4", forms: [UDF_SET, JOURNAL_PUT] },
  UDF: { board: "udf", noun: "Custom fields", key: "list", keyPlaceholder: "PETR4 (empty: the field list)", forms: [UDF_SET, UDF_DEFINE, UDF_UNDEFINE] },
  JRNL: {
    board: "jrnl",
    noun: "Journal",
    key: "list",
    keyPlaceholder: "ticker (optional)",
    params: [choice("kind", "Kind", "", [["", "All kinds"], ...JOURNAL_KINDS.map((k): [string, string] => [k, k])]), field("q", "Search", "search")],
    forms: [JOURNAL_PUT, JOURNAL_DELETE],
  },
};

const TITLES: Readonly<Record<string, string>> = {
  PORT: "Portfolio and ledger",
  ALOC: "Asset allocation",
  VTGT: "Volatility targeting",
  PLAN: "Financial planning (Monte Carlo)",
  LOOK: "Fund look-through",
  RMSI: "Research ideas pipeline",
  RMST: "Research tearsheet",
  UDF: "User-defined fields",
  JRNL: "Investment journal",
};

function bind(code: string): WidgetRegistration["mount"] {
  const spec = SPECS[code];
  if (spec === undefined) throw new Error(`no portfolio spec for ${code}`);
  return (container: HTMLElement, ctx: WidgetMountContext) => mountPortfolioWith(container, ctx, createPortfolioApi(), spec);
}

// End-of-day prices and the user's own records: the badge is `*` (reported by the panel), never STALE.
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = Object.keys(SPECS).map((code) => ({
  codes: [code],
  title: TITLES[code] ?? code,
  supportedAssetClasses: CLASSES[code] ?? [],
  freshnessMode: "eod" as const,
  mount: bind(code),
}));
