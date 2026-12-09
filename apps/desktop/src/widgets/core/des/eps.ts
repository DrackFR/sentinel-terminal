// DES EPS estimates (SPEC-0008 §4.3): header EPS ESTIMATES + note "(FY ends <Month>)"; columns =
// next quarter (Q<n>) and the next two fiscal years (FY<yy>); rows Date (expected report date
// "Mon YY") and EPS (consensus mean, 2 dp). Static reference data through the kit DataTable.
import { DataTable } from "../../../ui";
import type { Column } from "../../../ui";
import { fmtNumber } from "../../../ui/format";
import { h } from "../../../ui/types";
import type { EpsRow } from "../data/datasets";
import { type Card, card, monthLong, monthShort } from "./common";

export const EPS_TITLE = "EPS ESTIMATES";
export const EPS_ROW_LABELS = ["Date", "EPS"] as const;

interface Line {
  readonly id: string;
  readonly label: string;
  readonly cells: readonly (string | null)[];
}

export interface EpsColumn {
  readonly header: string;
  readonly row: EpsRow;
}

const QUARTER_RE = /^(\d{4})Q([1-4])$/;
const FY_RE = /^FY(\d{4})$/;

/** The next quarter and the next two fiscal years, in that order (missing ones are skipped). */
export function pickEpsColumns(rows: readonly EpsRow[]): EpsColumn[] {
  const byEnd = [...rows].sort((a, b) => a.periodEnd.localeCompare(b.periodEnd));
  const out: EpsColumn[] = [];
  const q = byEnd.find((r) => QUARTER_RE.test(r.period));
  if (q !== undefined) out.push({ header: `Q${QUARTER_RE.exec(q.period)?.[2] ?? ""}`, row: q });
  for (const r of byEnd.filter((x) => FY_RE.test(x.period)).slice(0, 2)) {
    out.push({ header: `FY${(FY_RE.exec(r.period)?.[1] ?? "").slice(2)}`, row: r });
  }
  return out;
}

/** "2027-02-24" -> "Feb 27"; null when missing or unparseable. */
export function reportMonth(iso: string | null): string | null {
  if (iso === null) return null;
  const m = /^(\d{4})-(\d{2})-\d{2}/.exec(iso);
  if (m === null) return null;
  const mon = monthShort(Number(m[2]) - 1);
  return mon === "" ? null : `${mon} ${(m[1] ?? "").slice(2)}`;
}

/** The fiscal-year-end month name, from the profile or else from the FY rows' period end. */
export function fiscalYearEnd(profileMonth: number | null, rows: readonly EpsRow[]): string | null {
  if (profileMonth !== null && profileMonth >= 1 && profileMonth <= 12) return monthLong(profileMonth);
  const fy = rows.find((r) => FY_RE.test(r.period));
  const m = fy === undefined ? null : /^\d{4}-(\d{2})/.exec(fy.periodEnd);
  return m === null || m === undefined ? null : monthLong(Number(m[1])) || null;
}

export interface EpsCard {
  readonly card: Card;
  setRows(rows: readonly EpsRow[], fyEndMonth: number | null): void;
  destroy(): void;
}

export function createEps(): EpsCard {
  const c = card("eps", EPS_TITLE);
  const note = h("span", "des-card__note", "");
  c.head.append(note);
  let table: ReturnType<typeof DataTable<Line>> | null = null;

  return {
    card: c,
    setRows(rows, fyEndMonth) {
      const month = fiscalYearEnd(fyEndMonth, rows);
      note.textContent = `(FY ends ${month ?? "—"})`;
      const cols = pickEpsColumns(rows);
      if (cols.length === 0) {
        c.statement("No estimates.", "The source has no consensus estimates for this security.");
        return;
      }
      const lines: Line[] = [
        { id: "date", label: "Date", cells: cols.map((col) => reportMonth(col.row.reportDate)) },
        { id: "eps", label: "EPS", cells: cols.map((col) => (col.row.epsMean === null ? null : fmtNumber(col.row.epsMean, { dp: 2 }))) },
      ];
      const columns: Column<Line>[] = [
        { id: "label", header: "", width: "minmax(60px, 1fr)", value: (r) => r.label },
        ...cols.map(
          (col, i): Column<Line> => ({
            id: col.row.period,
            header: col.header,
            align: "right",
            value: (r) => r.cells[i] ?? null,
          }),
        ),
      ];
      table?.destroy();
      table = DataTable<Line>({ columns, rows: lines, rowKey: (r) => r.id });
      table.el.classList.add("des-table");
      c.body.replaceChildren(table.el);
    },
    destroy() {
      table?.destroy();
      c.el.remove();
    },
  };
}
