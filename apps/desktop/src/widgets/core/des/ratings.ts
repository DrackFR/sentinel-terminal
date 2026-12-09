// DES analyst ratings (SPEC-0008 §4.3): header ANALYST RATINGS; columns Firm | Analyst | Rating |
// Target ("$prev → $new", token fill when raised / cut) | Date (MM/DD/YY HH:MM, exchange time);
// the 5 most recent rows; centered "Show all" (C3: opens ANR).
import type { WidgetMountContext } from "../../../registry/contracts";
import { Button, DataTable, attachTooltip } from "../../../ui";
import type { Column } from "../../../ui";
import { h } from "../../../ui/types";
import type { RatingRow } from "../data/datasets";
import { type Card, LINKED_FUNCTIONS_TOOLTIP, card, functionTarget } from "./common";
import { MISSING, fmtPlain } from "./derive";

export const RATINGS_TITLE = "ANALYST RATINGS";
export const RATINGS_COLUMNS = ["Firm", "Analyst", "Rating", "Target", "Date"] as const;
export const RATINGS_MAX_ROWS = 5;
export const SHOW_ALL = "Show all";

const PREFIX: Readonly<Record<string, string>> = { USD: "$", BRL: "R$", EUR: "€", GBP: "£" };

/** A target price in its currency: "$250", "R$ 41.50", "2,600 GBp"; "—" when missing. */
export function fmtTarget(v: number | null, ccy: string | null): string {
  if (v === null || !Number.isFinite(v)) return MISSING;
  const n = Number.isInteger(v) ? fmtPlain(v) : v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  if (ccy === null || ccy === "") return n;
  const p = PREFIX[ccy];
  if (p === undefined) return `${n} ${ccy}`;
  return p.length > 1 ? `${p} ${n}` : `${p}${n}`;
}

/** "raised" / "cut" / null (unchanged, initiation or missing). */
export function targetChange(r: RatingRow): "raised" | "cut" | null {
  if (r.targetPrev === null || r.targetNew === null) return null;
  return r.targetNew > r.targetPrev ? "raised" : r.targetNew < r.targetPrev ? "cut" : null;
}

/** The most recent `n` actions, newest first. */
export function recentRatings(rows: readonly RatingRow[], n = RATINGS_MAX_ROWS): RatingRow[] {
  return [...rows].sort((a, b) => Date.parse(b.actionTsUtc) - Date.parse(a.actionTsUtc)).slice(0, n);
}

/** The action instant (epoch ms) for sorting; null when unparseable. */
export function actionTime(r: RatingRow): number | null {
  const t = Date.parse(r.actionTsUtc);
  return Number.isFinite(t) ? t : null;
}

function dateFormatter(tz: string): Intl.DateTimeFormat {
  const o: Intl.DateTimeFormatOptions = { month: "2-digit", day: "2-digit", year: "2-digit", hour: "2-digit", minute: "2-digit", hourCycle: "h23" };
  try {
    return new Intl.DateTimeFormat("en-US", { ...o, timeZone: tz });
  } catch {
    return new Intl.DateTimeFormat("en-US", { ...o, timeZone: "UTC" });
  }
}

/** "MM/DD/YY HH:MM" in the given IANA zone; "—" when unparseable. */
export function fmtActionDate(iso: string, tz: string): string {
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return MISSING;
  const parts = dateFormatter(tz).formatToParts(t);
  const get = (k: Intl.DateTimeFormatPartTypes): string => parts.find((p) => p.type === k)?.value ?? "";
  return `${get("month")}/${get("day")}/${get("year")} ${get("hour")}:${get("minute")}`;
}

export interface RatingsCard {
  readonly card: Card;
  setRows(rows: readonly RatingRow[], tz: string): void;
  destroy(): void;
}

export function createRatings(ctx: WidgetMountContext): RatingsCard {
  const c = card("ratings", RATINGS_TITLE);
  let table: ReturnType<typeof DataTable<RatingRow>> | null = null;
  const open = ctx.openFunction;
  const showAll = Button({
    label: SHOW_ALL,
    variant: "ghost",
    size: "sm",
    onClick: () => open?.call(ctx, "ANR", functionTarget(ctx)),
  });
  showAll.el.dataset["code"] = "ANR";
  if (open === undefined) {
    // Not the native `disabled` attribute: a disabled button never receives the hover that shows the tooltip.
    showAll.el.classList.add("is-disabled");
    showAll.el.setAttribute("aria-disabled", "true");
  }
  const offTip = open === undefined ? attachTooltip(showAll.el, LINKED_FUNCTIONS_TOOLTIP) : (): void => undefined;
  const foot = h("div", "des-showall");
  foot.append(showAll.el);

  const columns = (tz: string): Column<RatingRow>[] => [
    { id: "firm", header: "Firm", width: "minmax(0, 1.4fr)", value: (r) => r.firm },
    { id: "analyst", header: "Analyst", width: "minmax(0, 1fr)", value: (r) => r.analyst },
    { id: "rating", header: "Rating", width: "minmax(0, 1fr)", value: (r) => r.rating },
    {
      id: "target",
      header: "Target",
      width: "minmax(0, 1.2fr)",
      value: (r) => r.targetNew,
      render: (r) => {
        const ch = targetChange(r);
        const span = h("span", `des-tgt${ch === "raised" ? " is-up" : ch === "cut" ? " is-down" : ""}`, `${fmtTarget(r.targetPrev, r.currency)} → ${fmtTarget(r.targetNew, r.currency)}`);
        return span;
      },
    },
    {
      id: "date",
      header: "Date",
      align: "right",
      width: "minmax(0, 1fr)",
      // Sorts chronologically on the instant; the exchange-time text is drawn by `render`.
      value: (r) => actionTime(r),
      render: (r) => h("span", "", fmtActionDate(r.actionTsUtc, tz)),
    },
  ];

  return {
    card: c,
    setRows(rows, tz) {
      const recent = recentRatings(rows);
      if (recent.length === 0) {
        c.statement("No analyst actions.", "The source reports no recent rating changes for this security.");
        c.body.append(foot);
        return;
      }
      table?.destroy();
      table = DataTable<RatingRow>({ columns: columns(tz), rows: recent, rowKey: (r) => `${r.firm}|${r.actionTsUtc}` });
      table.el.classList.add("des-table");
      c.body.replaceChildren(table.el, foot);
    },
    destroy() {
      table?.destroy();
      offTip();
      showAll.destroy();
      c.el.remove();
    },
  };
}
