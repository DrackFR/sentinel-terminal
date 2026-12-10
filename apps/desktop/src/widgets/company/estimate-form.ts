// EST (batch O, PersonalBB `estimates.py`): the entry form for the user's own estimates. Rows go to the host's
// `user.state` namespace `estimates` under `<TICKER>/<id>` and are append-only: a revision is a new row naming
// the row it `supersedes`, a removal is a tombstone row (`deleted: true`). The host reads them for EST
// (surprise against the filed result) and MODL (consensus); the panel never computes either.
import { getLogger } from "../../telemetry/logger";
import { ESTIMATES_NS, type CompanyApi, type CompanyCell } from "./api";
import type { PanelAddon, PanelHooks } from "./panel";

const log = getLogger("widgets.company");

/** Metric keys and labels the host accepts (`estimates.rs` METRICS). */
export const METRICS: readonly { key: string; label: string }[] = [
  { key: "revenue", label: "Net revenue" },
  { key: "ebitda", label: "EBITDA" },
  { key: "ebit", label: "EBIT" },
  { key: "net_income", label: "Net income" },
  { key: "eps", label: "EPS" },
  { key: "dps", label: "DPS" },
  { key: "capex", label: "Capex" },
  { key: "net_debt", label: "Net debt" },
];

export interface EstimateRow {
  metric: string;
  period: string;
  value: number;
  currency: string;
  source: string;
  note?: string;
  as_of: string;
  supersedes?: string;
  deleted?: boolean;
}

/** `2026` or `2026Q1`–`2026Q4` (upper-cased). */
export function periodOf(text: string): string | null {
  const p = text.trim().toUpperCase();
  return /^\d{4}(Q[1-4])?$/.test(p) ? p : null;
}

/** A value typed with `.` or `,` decimals and optional thousands spaces. */
export function valueOf(text: string): number | null {
  const t = text.trim().replace(/\s/g, "");
  if (t === "") return null;
  const norm = t.includes(",") && !t.includes(".") ? t.replace(",", ".") : t.replace(/,/g, "");
  const v = Number(norm);
  return Number.isFinite(v) ? v : null;
}

/** A new row key `<TICKER>/<ms>-<rand>`. */
export function newKey(ticker: string, nowMs: number, rand: () => number = Math.random): string {
  return `${ticker}/${nowMs.toString(36)}-${Math.floor(rand() * 1e8).toString(36)}`;
}

function today(nowMs: number): string {
  return new Date(nowMs).toISOString().slice(0, 10);
}

function input(placeholder: string, label: string, size = 8): HTMLInputElement {
  const e = document.createElement("input");
  e.className = "co-input co-input--field";
  e.placeholder = placeholder;
  e.title = label;
  e.setAttribute("aria-label", label);
  e.size = size;
  e.spellcheck = false;
  e.addEventListener("keydown", (ev) => ev.stopPropagation());
  return e;
}

function button(label: string): HTMLButtonElement {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "co-button";
  b.textContent = label;
  return b;
}

/** The EST form: Save (new or revision of the picked row), Delete (tombstone of the picked row), New. */
export function estimateForm(api: CompanyApi, hooks: PanelHooks, now: () => number = Date.now): PanelAddon {
  const root = document.createElement("div");
  root.className = "co-form";
  const metric = document.createElement("select");
  metric.className = "co-select";
  metric.title = "Metric";
  for (const m of METRICS) {
    const o = document.createElement("option");
    o.value = m.key;
    o.textContent = m.label;
    metric.append(o);
  }
  const period = input("2026 or 2026Q1", "Period", 7);
  const value = input("value", "Value", 10);
  const currency = input("BRL", "Currency", 4);
  currency.value = "BRL";
  const source = input("source (own, a house…)", "Source", 14);
  source.value = "own";
  const note = input("note", "Note", 14);
  const save = button("Save");
  const del = button("Delete");
  const fresh = button("New");
  const status = document.createElement("span");
  status.className = "co-form__status";
  root.append(metric, period, value, currency, source, note, save, del, fresh, status);

  let picked: { key: string; row: Record<string, CompanyCell> } | null = null;
  const sync = (): void => {
    del.disabled = picked === null;
    save.textContent = picked === null ? "Save" : "Save revision";
  };
  sync();
  const say = (text: string): void => {
    status.textContent = text;
  };

  const write = async (row: EstimateRow, ticker: string): Promise<boolean> => {
    if (api.statePut === undefined) {
      say("Estimates need the data host.");
      return false;
    }
    try {
      await api.statePut(ESTIMATES_NS, newKey(ticker, now()), row);
      return true;
    } catch (e) {
      log.warn("estimate write failed", { error: String(e) });
      say("The data host refused the estimate.");
      return false;
    }
  };

  save.addEventListener("click", () => {
    const ticker = hooks.ticker();
    const p = periodOf(period.value);
    const v = valueOf(value.value);
    if (ticker === "") return say("Type a ticker first.");
    if (p === null) return say("Period: 2026 or 2026Q1.");
    if (v === null) return say("Value: a number.");
    const row: EstimateRow = {
      metric: metric.value,
      period: p,
      value: v,
      currency: currency.value.trim().toUpperCase() || "BRL",
      source: source.value.trim() || "own",
      as_of: today(now()),
      ...(note.value.trim() === "" ? {} : { note: note.value.trim() }),
      ...(picked === null ? {} : { supersedes: picked.key }),
    };
    void write(row, ticker).then((ok) => {
      if (!ok) return;
      say(picked === null ? "Saved." : "Revision saved.");
      picked = null;
      sync();
      hooks.reload();
    });
  });

  del.addEventListener("click", () => {
    const ticker = hooks.ticker();
    if (picked === null || ticker === "") return;
    const r = picked.row;
    const m = METRICS.find((x) => x.label === r["metric"] || x.key === r["metric"]);
    const v = typeof r["value"] === "number" ? r["value"] : null;
    const p = typeof r["period"] === "string" ? periodOf(r["period"]) : null;
    if (m === undefined || v === null || p === null) return say("That row cannot be removed.");
    const row: EstimateRow = {
      metric: m.key,
      period: p,
      value: v,
      currency: typeof r["currency"] === "string" ? r["currency"] : "BRL",
      source: typeof r["source"] === "string" ? r["source"] : "own",
      as_of: today(now()),
      supersedes: picked.key,
      deleted: true,
    };
    void write(row, ticker).then((ok) => {
      if (!ok) return;
      say("Removed.");
      picked = null;
      sync();
      hooks.reload();
    });
  });

  fresh.addEventListener("click", () => {
    picked = null;
    period.value = "";
    value.value = "";
    note.value = "";
    say("");
    sync();
  });

  return {
    el: root,
    select: (table, row) => {
      if (table !== "estimates" || typeof row["key"] !== "string") return;
      picked = { key: row["key"], row };
      const m = METRICS.find((x) => x.label === row["metric"] || x.key === row["metric"]);
      if (m !== undefined) metric.value = m.key;
      period.value = typeof row["period"] === "string" ? row["period"] : "";
      value.value = typeof row["value"] === "number" ? String(row["value"]) : "";
      if (typeof row["currency"] === "string") currency.value = row["currency"];
      if (typeof row["source"] === "string") source.value = row["source"];
      note.value = typeof row["note"] === "string" ? row["note"] : "";
      say(`Editing ${String(row["metric"])} ${period.value}.`);
      sync();
    },
    destroy: () => root.remove(),
  };
}
