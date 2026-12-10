// One board panel for the eleven fund codes of batch L. The panel reads the board's first table, learns the
// answer's other tables from the status metadata, reads those too and draws each one: a one-row `profile`
// as tiles, every other table as a sortable DataTable whose formats follow the column names. Every value is
// host-served (S4); the panel never fetches. No demo fixture: the demo workspace gets an honest statement.
import type { WidgetMountContext } from "../../registry/contracts";
import { Button } from "../../ui/Button";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH } from "../../ui/format";
import { jNum, jStr } from "../charts/data";
import { field, type Mounted } from "../charts/frame";
import { isDemoFrozen } from "../core/data/demo-hub";
import { block } from "../equities/shared";
import type { Row } from "../monitors/data/arrow";
import { createMonitorFrame, createPoller, HOST_DOWN_REST } from "../monitors/shared/panel";
import { fmtOf, fmtValue, headerOf, noteLines, parseParams, readFunds, securityKey, statementOf, tablesOf, toneFor, type BoardSpec } from "./data";

export const FUNDS_POLL_MS = 300_000;
export const FUNDS_REFRESH_MS = 2_000;
const DEMO = { lead: "This board has no demo data.", rest: "It shows live data only. Open it outside the demo workspace." };

const div = (cls: string, text?: string): HTMLElement => {
  const el = document.createElement("div");
  el.className = cls;
  if (text !== undefined) el.textContent = text;
  return el;
};
const spanT = (s: string): HTMLElement => {
  const el = document.createElement("span");
  el.textContent = s;
  return el;
};

const cellText = (row: Row, col: string): string => {
  const v = row[col];
  if (typeof v === "number") return fmtValue(v, fmtOf(col));
  if (typeof v === "string" && v !== "") return v;
  if (typeof v === "boolean") return v ? "Yes" : "No";
  return DASH;
};

/** A one-row table as labelled tiles. */
export function tilesOf(row: Row): HTMLElement {
  const grid = div("cj-tiles fd-tiles");
  for (const col of Object.keys(row)) {
    const t = div("cj-tile");
    const v = row[col];
    const fmt = fmtOf(col);
    const tone = typeof v === "number" ? toneFor(v, fmt) : "neutral";
    t.append(div("cj-tile__label", headerOf(col)), div(`cj-tile__value is-${tone === "up" || tone === "down" ? tone : "neutral"}`, cellText(row, col)));
    grid.append(t);
  }
  return grid;
}

type Table = ReturnType<typeof DataTable<Row>>;

/** A sortable table over every column of the rows. */
export function tableOf(rows: readonly Row[]): Table {
  const names = rows[0] === undefined ? [] : Object.keys(rows[0]);
  const columns: Column<Row>[] = names.map((col) => {
    const numeric = rows.some((r) => typeof r[col] === "number");
    const fmt = fmtOf(col);
    return {
      id: col,
      header: headerOf(col),
      align: numeric ? "right" : "left",
      width: numeric ? "minmax(72px, 1fr)" : col === "name" || col === "address" ? "minmax(160px, 3fr)" : "minmax(80px, 1fr)",
      value: (r) => {
        const v = r[col];
        return typeof v === "number" || typeof v === "string" ? v : null;
      },
      render: (r) => spanT(cellText(r, col)),
      tone: (r) => (typeof r[col] === "number" ? toneFor(r[col], fmt) : "neutral"),
    };
  });
  const keys = new Map(rows.map((r, i) => [r, String(i)]));
  return DataTable<Row>({ columns, rows, rowKey: (r) => keys.get(r) ?? "", size: "xs" });
}

export function mountBoard(container: HTMLElement, ctx: WidgetMountContext, spec: BoardSpec): Mounted {
  const frame = createMonitorFrame(container, ctx, { className: `cj fd fd-${spec.board}`, label: spec.title });
  const view = div("cj-view");
  frame.content.append(view);
  const seeded = (ctx.modifier ?? "").trim() || (spec.fromSecurity ? securityKey(ctx.symbolDisplay) : null) || spec.key;
  let key = seeded.toUpperCase() === "*" ? "*" : seeded;
  let extra: Record<string, string> = {};
  const picks: Record<string, string> = {};
  let tables: Table[] = [];
  let unmounted = false;

  const keyField = field(spec.keyLabel, key, spec.keyHint, (v) => {
    key = v.trim() === "" ? spec.key : v.trim();
    poller.now();
  });
  const paramField = field("Filters", "", "name=value …", (v) => {
    extra = parseParams(v);
    poller.now();
  });
  const groups = spec.controls.map((c) => {
    picks[c.param] = "";
    const buttons = c.items.map((it) =>
      Button({
        label: it.label,
        variant: "ghost",
        size: "sm",
        pressed: it.id === "",
        onClick: () => {
          picks[c.param] = it.id;
          buttons.forEach((b, i) => b.update({ pressed: c.items[i]?.id === it.id }));
          poller.now();
        },
      }),
    );
    return buttons;
  });
  frame.setToolbar([keyField.el, ...groups.flat().map((b) => b.el), paramField.el]);

  const params = (): Record<string, string> => {
    const p: Record<string, string> = { ...extra };
    for (const [k, v] of Object.entries(picks)) if (v !== "") p[k] = v;
    return p;
  };

  const poller = createPoller(
    async () => {
      const wantKey = key;
      const p = params();
      const now = Date.now();
      let first;
      let rest;
      try {
        first = await readFunds(ctx.dataHub, spec.board, wantKey, p, null, now);
        const names = tablesOf(first.status).slice(1);
        rest = await Promise.all(names.map((t) => readFunds(ctx.dataHub, spec.board, wantKey, p, t, now)));
      } catch {
        if (unmounted) return false;
        frame.showEmpty({ lead: `${spec.title} is unavailable.`, rest: HOST_DOWN_REST });
        throw new Error("funds read failed");
      }
      if (unmounted || wantKey !== key) return false;
      const st = first.status;
      const refreshing = st["refreshing"] === true;
      const all = [first, ...rest];
      const names = tablesOf(st);
      if (all.every((d) => d.rows.length === 0)) {
        const s = statementOf(st, spec, wantKey);
        frame.showEmpty(s ?? { lead: `Reading ${spec.title.toLowerCase()}…`, rest: "The data host is fetching the source." });
        frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing });
        return s === null || refreshing;
      }
      tables.forEach((t) => t.destroy());
      tables = [];
      view.replaceChildren();
      all.forEach((d, i) => {
        const name = names[i] ?? jStr(d.status["table"]) ?? "";
        if (d.rows.length === 0) return;
        const title = spec.titles[name] ?? headerOf(name);
        if (name === "profile" && d.rows[0] !== undefined) {
          view.append(block(title, tilesOf(d.rows[0])));
          return;
        }
        const t = tableOf(d.rows);
        tables.push(t);
        view.append(block(`${title} (${d.rows.length})`, t.el));
      });
      const notes = noteLines(st);
      if (notes.length > 0) view.append(div("cj-note fd-notes", notes.join(" · ")));
      view.append(div("cj-note", spec.blurb));
      frame.showEmpty(null);
      frame.setDetail(`${wantKey} · ${jStr(st["source"]) ?? "host"}`);
      frame.setProvenance({ demo: false, personalUse: all.some((d) => d.personalUse), knownAtMs: jNum(st["known_at_ms"]), refreshing });
      return refreshing;
    },
    { everyMs: FUNDS_POLL_MS, refreshMs: FUNDS_REFRESH_MS, name: spec.code },
  );
  if (isDemoFrozen()) frame.showEmpty(DEMO);
  else {
    frame.showEmpty({ lead: `Loading ${spec.title.toLowerCase()}…`, rest: "" });
    poller.now();
  }
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      unmounted = true;
      poller.stop();
      tables.forEach((t) => t.destroy());
      keyField.destroy();
      paramField.destroy();
      groups.flat().forEach((b) => b.destroy());
      frame.destroy();
    },
  };
}
