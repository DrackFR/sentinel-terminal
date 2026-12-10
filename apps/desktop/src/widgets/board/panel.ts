// The generic batch K board panel: a toolbar (subject, options, view), the answer's notes as a key/value strip,
// an optional line of one column, and one table. Every value comes from the host (`board.<board>`, S4); missing
// values show "—". Personal-use answers carry the "Personal use" tag; the freshness badge follows the capture time.
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtNumber, fmtPct, fmtSigned } from "../../ui/format";
import { KeyValue } from "../../ui/KeyValue";
import { Segmented } from "../../ui/Segmented";
import { Select } from "../../ui/Select";
import { Sparkline } from "../../ui/Sparkline";
import { TextInput } from "../../ui/TextInput";
import { h, type Tone } from "../../ui/types";
import { liveFreshnessCtx, reasonStatement, toneOfSign } from "../derivs/shared";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST } from "../monitors/shared/panel";
import { decodeBoard, queryBoard, unsettledBoard, type Board, type BoardAnswer, type BoardRow } from "./data";

const REFRESH_MS = 2_000;

export type ColKind = "text" | "num" | "int" | "compact" | "pct" | "signed" | "signedPct" | "date" | "datetime";

export interface ColDef {
  readonly id: string;
  readonly header: string;
  readonly kind?: ColKind;
  readonly dp?: number;
  /** Colour by sign. */
  readonly tone?: boolean;
  readonly width?: string;
  /** Reading text (headlines, stories, brief paragraphs): the prose font role. */
  readonly prose?: boolean;
}

export interface ViewDef {
  readonly id: string;
  readonly label: string;
  /** Host table name. */
  readonly table: string;
  /** Columns shown (default: every column of the table, numbers right-aligned). */
  readonly columns?: readonly ColDef[] | ((a: BoardAnswer) => readonly ColDef[]);
  /** Reshapes the rows (DSET pivot). */
  readonly transform?: (a: BoardAnswer) => { rows: readonly BoardRow[]; columns: readonly ColDef[] };
  /** A line of one column over the rows (history tables). */
  readonly chart?: { readonly y: string; readonly label: string };
}

export interface Choice {
  readonly value: string;
  readonly label: string;
}

export interface ParamDef {
  readonly name: string;
  readonly label: string;
  readonly default: string;
  /** A closed list (Select); absent = free text (committed on Enter). */
  readonly options?: readonly Choice[];
  readonly placeholder?: string;
}

export interface NoteDef {
  readonly key: string;
  readonly label: string;
}

export interface BoardSpec {
  readonly board: Board;
  readonly className: string;
  readonly label: string;
  readonly what: string;
  readonly provider: string;
  /** Intraday quotes (badge by age) or end-of-day / weekly data (`*`). */
  readonly live: boolean;
  readonly everyMs: number;
  readonly key: {
    readonly default: string;
    readonly label: string;
    readonly options?: readonly Choice[];
    readonly placeholder?: string;
    /** The panel's security as a key (OPTA). */
    readonly fromCtx?: (ctx: WidgetMountContext) => string | null;
  };
  readonly params: readonly ParamDef[];
  /** Views of a key (the first is the default). */
  readonly views: (key: string) => readonly ViewDef[];
  readonly notes: readonly NoteDef[];
  readonly detail?: (a: BoardAnswer, rows: readonly BoardRow[]) => string;
  /** A row activation that changes the subject (COT screen → contract history). */
  readonly drill?: (row: BoardRow) => string | null;
  /** A row activation that opens a link in the browser (https only; TRAN filings, GEO headlines). */
  readonly open?: (row: BoardRow) => string | null;
}

/** Text of a cell for a column kind. */
export function cellText(v: number | string | null | undefined, kind: ColKind = "num", dp = 2): string {
  if (typeof v === "string") return v;
  if (v === null || v === undefined) return "—";
  switch (kind) {
    case "int":
      return fmtNumber(v, { dp: 0 });
    case "compact":
      return fmtCompact(v);
    case "pct":
      return fmtPct(v, dp);
    case "signed":
      return fmtSigned(v, dp);
    case "signedPct":
      return `${fmtSigned(v, dp)}%`;
    case "date":
      return new Date(v).toISOString().slice(0, 10);
    case "datetime":
      return `${new Date(v).toISOString().slice(0, 16).replace("T", " ")} UTC`;
    case "text":
      return String(v);
    default:
      return fmtNumber(v, { dp });
  }
}

/** Every column of an answer, texts left, numbers right. */
export function autoColumns(a: BoardAnswer): ColDef[] {
  return a.columns.map((c) => {
    const first = a.rows.find((r) => r[c] !== null)?.[c];
    return { id: c, header: c.replace(/_/g, " "), kind: typeof first === "string" ? "text" : "num" };
  });
}

function toColumn(c: ColDef): Column<BoardRow> {
  const kind = c.kind ?? "num";
  const text = kind === "text";
  return {
    id: c.id,
    header: c.header,
    align: text ? "left" : "right",
    width: c.width ?? (text ? "minmax(80px, 1.4fr)" : "minmax(60px, 0.8fr)"),
    value: (r) => r[c.id] ?? null,
    render: (r) => h("span", "", cellText(r[c.id], kind, c.dp ?? 2)),
    ...(c.prose === true ? { className: "ui-table__td--prose" } : {}),
    ...(c.tone === true ? { tone: (r: BoardRow): Tone => toneOfSign(typeof r[c.id] === "number" ? (r[c.id] as number) : null) } : {}),
  };
}

export function mountBoard(spec: BoardSpec) {
  return function mount(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
    const hub = ctx.dataHub;
    const frame = createMonitorFrame(container, spec.live ? liveFreshnessCtx(ctx) : ctx, { className: `brd ${spec.className}`, label: spec.label });
    let key = spec.key.fromCtx?.(ctx) ?? spec.key.default;
    const params: Record<string, string> = {};
    for (const p of spec.params) params[p.name] = p.default;
    let viewId = spec.views(key)[0]?.id ?? "";
    let snap: BoardAnswer | null = null;
    let hostError: string | null = null;
    let unmounted = false;
    let seq = 0;

    const notesEl = h("div", "brd-notes");
    const chartEl = h("div", "brd-chart");
    const host = h("div", "mon-table");
    frame.content.append(notesEl, chartEl, host);
    let table: ReturnType<typeof DataTable<BoardRow>> | null = null;
    let tableSig = "";
    let notesKv: ReturnType<typeof KeyValue> | null = null;
    let spark: ReturnType<typeof Sparkline> | null = null;
    const keyed = new Map<BoardRow, string>();
    const destroyers: (() => void)[] = [];

    const view = (): ViewDef | undefined => spec.views(key).find((v) => v.id === viewId) ?? spec.views(key)[0];

    // ------------------------------------------------------------------ toolbar
    const left: HTMLElement[] = [];
    if (spec.key.options !== undefined) {
      const sel = Select<string>({
        options: spec.key.options.map((o) => ({ value: o.value, label: o.label })),
        value: key,
        label: spec.key.label,
        onChange: (v) => {
          sel.update({ value: v });
          setKey(v);
        },
      });
      left.push(sel.el);
      destroyers.push(() => sel.destroy());
    } else {
      const input = TextInput({
        value: key === "*" ? "" : key,
        placeholder: spec.key.placeholder ?? spec.key.label,
        size: "sm",
        label: spec.key.label,
        onCommit: (v) => setKey(v.trim().toUpperCase() === "" ? spec.key.default : v.trim().toUpperCase()),
      });
      left.push(input.el);
      destroyers.push(() => input.destroy());
    }
    for (const p of spec.params) {
      if (p.options !== undefined) {
        const sel = Select<string>({
          options: p.options.map((o) => ({ value: o.value, label: o.label })),
          value: params[p.name] ?? p.default,
          label: p.label,
          onChange: (v) => {
            sel.update({ value: v });
            params[p.name] = v;
            refetch();
          },
        });
        left.push(sel.el);
        destroyers.push(() => sel.destroy());
      } else {
        const input = TextInput({
          value: params[p.name] ?? "",
          placeholder: p.placeholder ?? p.label,
          size: "sm",
          label: p.label,
          onCommit: (v) => {
            params[p.name] = v.trim();
            refetch();
          },
        });
        left.push(input.el);
        destroyers.push(() => input.destroy());
      }
    }
    const viewHost = h("span", "brd-views");
    let seg: ReturnType<typeof Segmented> | null = null;
    function renderViews(): void {
      const views = spec.views(key);
      seg?.destroy();
      seg = null;
      viewHost.replaceChildren();
      if (views.length < 2) return;
      seg = Segmented({
        items: views.map((v) => ({ id: v.id, label: v.label })),
        activeId: view()?.id ?? "",
        size: "sm",
        onSelect: (id) => {
          viewId = id;
          seg?.update({ activeId: id });
          refetch();
        },
      });
      viewHost.append(seg.el);
    }
    renderViews();
    frame.setToolbar(left, [viewHost]);

    function setKey(next: string): void {
      if (next === key) return;
      key = next;
      if (!spec.views(key).some((v) => v.id === viewId)) viewId = spec.views(key)[0]?.id ?? "";
      renderViews();
      refetch();
    }

    // ------------------------------------------------------------------ render
    function render(): void {
      if (unmounted) return;
      const v = view();
      const a = snap;
      let rows: readonly BoardRow[] = a?.rows ?? [];
      let cols: readonly ColDef[] = [];
      if (a !== null && v !== undefined) {
        if (v.transform !== undefined) {
          const t = v.transform(a);
          rows = t.rows;
          cols = t.columns;
        } else if (typeof v.columns === "function") cols = v.columns(a);
        else cols = v.columns ?? autoColumns(a);
        cols = cols.filter((c) => a.columns.length === 0 || v.transform !== undefined || a.columns.includes(c.id));
      }
      const sig = cols.map((c) => `${c.id}:${c.header}:${c.kind ?? ""}`).join("|");
      if (table === null || sig !== tableSig) {
        table?.destroy();
        table = DataTable<BoardRow>({
          columns: cols.map(toColumn),
          rows: [],
          rowKey: (r) => keyed.get(r) ?? "",
          size: "xs",
          ...(spec.drill !== undefined || spec.open !== undefined
            ? {
                onActivate: (k: string) => {
                  const row = [...keyed.entries()].find(([, rk]) => rk === k)?.[0];
                  if (row === undefined) return;
                  const url = spec.open?.(row) ?? null;
                  if (url !== null && url.startsWith("https://")) {
                    ctx.openExternalUrl?.(url);
                    return;
                  }
                  const next = spec.drill?.(row) ?? null;
                  if (next !== null) setKey(next);
                },
              }
            : {}),
        });
        tableSig = sig;
        host.replaceChildren(table.el);
      }
      keyed.clear();
      rows.forEach((r, i) => keyed.set(r, String(i)));
      table.update({ rows });

      // Notes.
      const kv = spec.notes
        .filter((n) => a?.notes[n.key] !== undefined && a.notes[n.key] !== "")
        .map((n) => ({ key: n.label, value: a?.notes[n.key] ?? "—" }));
      notesKv?.destroy();
      notesKv = null;
      notesEl.replaceChildren();
      if (kv.length > 0) {
        notesKv = KeyValue({ groups: [{ rows: kv }], dense: true });
        notesEl.append(notesKv.el);
      }
      // Chart.
      spark?.destroy();
      spark = null;
      chartEl.replaceChildren();
      if (v?.chart !== undefined && rows.length > 1) {
        const y = v.chart.y;
        const values = rows.map((r) => r[y]).filter((x): x is number => typeof x === "number");
        if (values.length > 1) {
          spark = Sparkline({ values, width: 520, height: 64, tone: "accent", area: true });
          chartEl.append(h("span", "brd-chart__label", v.chart.label), spark.el);
        }
      }

      if (a === null) frame.showEmpty(hostError !== null ? { lead: `${spec.label} is unavailable.`, rest: HOST_DOWN_REST } : { lead: `Loading ${spec.what}…`, rest: "" });
      else if (rows.length === 0 && a.state !== "live") frame.showEmpty(reasonStatement(a.reason, spec.what) ?? { lead: `Loading ${spec.what}…`, rest: "" });
      else if (rows.length === 0 && kv.length === 0)
        frame.showEmpty({ lead: `No ${spec.what} here.`, rest: a.notes["why"] ?? "The source answered with an empty table." });
      else frame.showEmpty(null);
      const shown = a !== null && (rows.length > 0 || kv.length > 0);
      frame.setProvenance({
        demo: false,
        personalUse: a?.personalUse === true && shown,
        knownAtMs: shown && a?.state === "live" ? a.knownAtMs : null,
        refreshing: a?.refreshing === true,
        provider: a?.source ?? spec.provider,
        ...(a?.personalUse === false && a.state === "live" ? { extraTags: [a.source ?? spec.provider] } : {}),
      });
      frame.setDetail(a === null ? "" : (spec.detail?.(a, rows) ?? `${rows.length} rows · ${a.source ?? spec.provider}`));
    }

    const poller = createPoller(
      async () => {
        const mine = ++seq;
        try {
          const buf = await queryBoard(hub, spec.board, key, view()?.table ?? null, params, Date.now());
          if (unmounted || mine !== seq) return false;
          snap = decodeBoard(buf);
          hostError = null;
        } catch (err) {
          if (mine === seq) hostError = hostCode(err);
          throw err;
        } finally {
          if (mine === seq) render();
        }
        return snap !== null && unsettledBoard(snap);
      },
      { everyMs: spec.everyMs, refreshMs: REFRESH_MS, name: spec.className },
    );
    function refetch(): void {
      snap = null;
      render();
      poller.now();
    }
    render();
    poller.now();
    return {
      setVisible: (vis) => poller.setVisible(vis),
      unmount() {
        if (unmounted) return;
        unmounted = true;
        poller.stop();
        seg?.destroy();
        for (const d of destroyers) d();
        notesKv?.destroy();
        spark?.destroy();
        table?.destroy();
        frame.destroy();
      },
    };
  };
}
