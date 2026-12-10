// DES Snapshot rail (SPEC-0008 §4.3): title SNAPSHOT; groups and rows in the exact spec order;
// the Identifiers group is collapsed by default and carries the non-independence badge when the
// LEI has no reported parent. Every value has a provenance tooltip; missing values render "—".
import { Button, Chip, KeyValue, Statement } from "../../../ui";
import { h } from "../../../ui/types";
import type { Shortcut, Tips } from "./common";
import { type Cell, MISSING } from "./derive";

export interface SnapshotRowDef {
  readonly id: string;
  readonly label: string;
}

export interface SnapshotGroupDef {
  readonly id: string;
  readonly title: string;
  readonly rows: readonly SnapshotRowDef[];
  /** Collapsed by default. */
  readonly collapsed?: true;
  /** Hidden for non-equity asset classes. */
  readonly equityOnly?: true;
  /** The function the group header links to (v2: an amber function chip in the header band). */
  readonly fn?: string;
}

const r = (id: string, label: string): SnapshotRowDef => ({ id, label });

export const RAIL_TITLE = "SNAPSHOT";

/** The Snapshot rail: group titles and row labels in the exact §4.3 order. */
export const SNAPSHOT_GROUPS: readonly SnapshotGroupDef[] = [
  { id: "market", title: "Market info", rows: [r("exchange", "Exchange"), r("currency", "Currency"), r("float", "Float")] },
  { id: "company", title: "Company stats", equityOnly: true, fn: "HDS", rows: [r("employees", "Employees"), r("insiders", "Insiders"), r("institutions", "Institutions")] },
  {
    id: "valuation",
    title: "Valuation ratios",
    rows: [r("p_sales", "P/Sales"), r("p_book", "P/Book"), r("ev_ebitda", "EV/EBITDA"), r("ev_r", "EV/R"), r("ev", "EV"), r("trl_pe", "Trl P/E"), r("fwd_pe", "Fwd P/E")],
  },
  {
    id: "dividend",
    title: "Dividend & yield",
    fn: "DVD",
    rows: [r("trl_yld", "Trl Yld"), r("fwd_yld", "Fwd Yld"), r("yld_5y", "5Y Avg Yld"), r("payout", "Payout R"), r("ex_div", "Ex Div Date"), r("div_date", "Div Date")],
  },
  { id: "risk", title: "Risk & sentiment", fn: "BETA", rows: [r("beta", "Beta"), r("short", "Short"), r("short_r", "Short R")] },
  {
    id: "identifiers",
    title: "Identifiers",
    collapsed: true,
    rows: [r("figi", "FIGI"), r("isin", "ISIN"), r("lei", "LEI"), r("cik_cnpj", "CIK/CNPJ"), r("opendata", "OpenData ID"), r("mic", "MIC")],
  },
];

export const NO_PARENT_BADGE = "No reported parent (not proof of independence)";

export interface Rail {
  readonly el: HTMLElement;
  set(id: string, cell: Cell): void;
  /** The LEI non-independence badge (shown when the LEI has no reported parent). */
  setNoParentBadge(on: boolean): void;
  /** Equity-only groups collapse for other asset classes. */
  setEquity(equity: boolean): void;
  /** Rail-level statement when `ref.snapshot` failed (rows keep "—"). */
  setSnapshotError(on: boolean): void;
  toggleIdentifiers(): void;
  readonly identifiersOpen: boolean;
  /** label,value rows in rail order (CSV export); missing values are "". */
  rows(): { label: string; value: string }[];
  destroy(): void;
}

export function createRail(tips: Tips, shortcut?: (code: string) => Shortcut): Rail {
  const el = h("aside", "des-rail");
  el.dataset["region"] = "rail";
  const head = h("div", "des-rail__h");
  head.append(h("span", "des-rail__title", RAIL_TITLE));
  const errorHost = h("div", "des-rail__err");
  errorHost.hidden = true;
  el.append(head, errorHost);

  const values = new Map<string, HTMLElement>();
  const labels = new Map<string, string>();
  const parts: { destroy(): void }[] = [];
  const groups = new Map<string, HTMLElement>();
  let idsOpen = false;
  let idsBody: HTMLElement | null = null;
  let idsToggle: ReturnType<typeof Button> | null = null;
  const badge = Chip({ text: NO_PARENT_BADGE, kind: "tag", tone: "warn" });
  badge.el.classList.add("des-badge");
  badge.el.hidden = true;
  parts.push(badge);

  for (const g of SNAPSHOT_GROUPS) {
    const sec = h("section", "des-grp");
    sec.dataset["group"] = g.id;
    const rows = g.rows.map((row) => {
      const v = h("span", "des-v is-missing", MISSING);
      v.dataset["row"] = row.id;
      values.set(row.id, v);
      labels.set(row.id, row.label);
      return { key: row.label, value: v };
    });
    if (g.collapsed === true) {
      const t = Button({ label: g.title, icon: "chevron-right", variant: "ghost", size: "sm", onClick: () => setIds(!idsOpen) });
      t.el.classList.add("des-grp__toggle", "ui-kv__title");
      t.el.setAttribute("aria-expanded", "false");
      idsToggle = t;
      parts.push(t);
      const body = h("div", "des-grp__b");
      body.hidden = true;
      const kv = KeyValue({ groups: [{ rows }], className: "des-kv" });
      parts.push(kv);
      body.append(kv.el, badge.el);
      idsBody = body;
      sec.append(t.el, body);
    } else {
      const kv = KeyValue({ groups: [{ title: g.title, rows }], className: "des-kv" });
      parts.push(kv);
      sec.append(kv.el);
      if (g.fn !== undefined && shortcut !== undefined) {
        // Drawn over the right end of the group's header band; the caller owns (and destroys) the chip.
        const fn = h("span", "des-grp__fn");
        fn.append(shortcut(g.fn).el);
        sec.append(fn);
      }
    }
    groups.set(g.id, sec);
    el.append(sec);
  }

  function setIds(open: boolean): void {
    idsOpen = open;
    if (idsBody !== null) idsBody.hidden = !open;
    idsToggle?.update({ icon: open ? "chevron-down" : "chevron-right" });
    // Button.update rewrites className: restore the rail classes.
    idsToggle?.el.classList.add("des-grp__toggle", "ui-kv__title");
    idsToggle?.el.setAttribute("aria-expanded", String(open));
  }

  let errorSt: { destroy(): void } | null = null;

  return {
    el,
    get identifiersOpen() {
      return idsOpen;
    },
    set(id, cell) {
      const v = values.get(id);
      if (v === undefined) return;
      if (v.textContent !== cell.text) v.textContent = cell.text;
      v.classList.toggle("is-missing", cell.missing);
      tips.set(v, cell.tooltip);
    },
    setNoParentBadge(on) {
      badge.el.hidden = !on;
    },
    setEquity(equity) {
      for (const g of SNAPSHOT_GROUPS) {
        if (g.equityOnly === true) {
          const sec = groups.get(g.id);
          if (sec !== undefined) sec.hidden = !equity;
        }
      }
    },
    setSnapshotError(on) {
      errorHost.hidden = !on;
      if (on && errorSt === null) {
        const st = Statement({ lead: "Snapshot unavailable.", rest: "Reference values could not be loaded.", size: "sm" });
        errorSt = st;
        errorHost.append(st.el);
      }
    },
    toggleIdentifiers() {
      setIds(!idsOpen);
    },
    rows() {
      const out: { label: string; value: string }[] = [];
      for (const g of SNAPSHOT_GROUPS) {
        for (const row of g.rows) {
          const v = values.get(row.id);
          const missing = v === undefined || v.classList.contains("is-missing");
          out.push({ label: labels.get(row.id) ?? row.label, value: missing ? "" : (v.textContent ?? "") });
        }
      }
      return out;
    },
    destroy() {
      errorSt?.destroy();
      for (const p of parts.splice(0)) p.destroy();
      el.remove();
    },
  };
}
