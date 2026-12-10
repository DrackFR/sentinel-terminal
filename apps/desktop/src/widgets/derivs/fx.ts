// FX / FXIP / FXG: majors, emerging and BRL crosses with a cross-rate matrix (SPEC-0021 A5), from the host's
// `fx.snapshot`: Yahoo quotes (personal use, delayed) with the BCB PTAX fixing as the keyless fallback for
// USD/BRL, EUR/BRL and EUR/USD (end of day, labelled with its reference date).
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtNumber, fmtSigned } from "../../ui/format";
import { Segmented } from "../../ui/Segmented";
import { h } from "../../ui/types";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, needsPersonalUse, PERSONAL_USE_LABEL } from "../monitors/shared/panel";
import { crossMatrix, decodeFx, DS_FX, FX_DEFAULT, MATRIX_CCYS, queryDataset, type FxRow, type FxSnapshot } from "./data/datasets";
import { reasonStatement, toneOfSign, unsettled } from "./shared";

export const FX_POLL_MS = 60_000;
export const FX_REFRESH_MS = 2_000;
const GROUP_LABEL: Readonly<Record<string, string>> = { major: "Majors", em: "Emerging", brl: "BRL crosses" };

/** Digits for a rate: 2 for big quotes (USDJPY), 4 otherwise, 5 for tiny ones (ARSBRL). */
export function fxDigits(v: number | null): number {
  if (v === null) return 4;
  const a = Math.abs(v);
  return a >= 50 ? 2 : a >= 0.1 ? 4 : 6;
}

export function fxChangePct(r: FxRow): number | null {
  return r.last !== null && r.prevClose !== null && r.prevClose !== 0 ? (r.last / r.prevClose - 1) * 100 : null;
}

/** Where a row's value comes from, in words. */
export function fxSourceLabel(r: FxRow): string {
  if (r.last === null) return reasonStatement(r.reason, "rates")?.lead ?? "—";
  if (r.source === "bcb") return `PTAX ${r.refDate ?? ""}`.trim();
  return r.personalUse ? `${PERSONAL_USE_LABEL}, delayed` : (r.source ?? "—");
}

interface MatrixRow {
  readonly ccy: string;
  readonly cells: readonly (number | null)[];
}

export function mountFx(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  const frame = createMonitorFrame(container, ctx, { className: "drv-fx", label: "Foreign exchange" });
  let view: "pairs" | "matrix" = (ctx.invokedCode ?? "").toUpperCase() === "FXG" ? "matrix" : "pairs";
  let snap: FxSnapshot | null = null;
  let hostError: string | null = null;
  let unmounted = false;
  let seq = 0;

  const viewSeg = Segmented({
    items: [
      { id: "pairs", label: "Pairs" },
      { id: "matrix", label: "Cross matrix" },
    ],
    activeId: view,
    size: "sm",
    onSelect: (id) => {
      view = id === "matrix" ? "matrix" : "pairs";
      render();
    },
  });
  frame.setToolbar([viewSeg.el]);

  const text = (f: (r: FxRow) => string) => (r: FxRow) => h("span", "", f(r));
  const rate = (pick: (r: FxRow) => number | null) => text((r) => fmtNumber(pick(r), { dp: fxDigits(r.last) }));
  const pairCols: Column<FxRow>[] = [
    { id: "pair", header: "Pair", align: "left", width: "minmax(70px, 1fr)", value: (r) => `${r.base}/${r.quote}` },
    { id: "last", header: "Last", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.last, render: rate((r) => r.last) },
    { id: "chg", header: "Chg %", align: "right", width: "minmax(56px, 0.8fr)", value: (r) => fxChangePct(r), render: text((r) => fmtSigned(fxChangePct(r), 2)), tone: (r) => toneOfSign(fxChangePct(r)) },
    { id: "lo", header: "Day low", align: "right", width: "minmax(66px, 1fr)", value: (r) => r.dayLow, render: rate((r) => r.dayLow) },
    { id: "hi", header: "Day high", align: "right", width: "minmax(66px, 1fr)", value: (r) => r.dayHigh, render: rate((r) => r.dayHigh) },
    { id: "ylo", header: "52w low", align: "right", width: "minmax(66px, 1fr)", value: (r) => r.yearLow, render: rate((r) => r.yearLow) },
    { id: "yhi", header: "52w high", align: "right", width: "minmax(66px, 1fr)", value: (r) => r.yearHigh, render: rate((r) => r.yearHigh) },
    { id: "src", header: "Source", align: "left", width: "minmax(110px, 1.4fr)", value: (r) => fxSourceLabel(r) },
  ];
  const pairsHost = h("div", "mon-table");
  const pairs = DataTable<FxRow>({ columns: pairCols, rows: [], rowKey: (r) => r.pair, groupBy: (r) => GROUP_LABEL[r.group] ?? r.group, size: "xs" });
  pairsHost.append(pairs.el);

  const matrixCols: Column<MatrixRow>[] = [
    { id: "ccy", header: "1 unit of", align: "left", width: "minmax(56px, 0.8fr)", value: (r) => r.ccy, render: (r) => h("strong", "", r.ccy) },
    ...MATRIX_CCYS.map((c, i): Column<MatrixRow> => ({
      id: c,
      header: c,
      align: "right",
      width: "minmax(58px, 1fr)",
      value: (r) => r.cells[i] ?? null,
      render: (r) => h("span", r.ccy === c ? "drv-diag" : "", r.ccy === c ? "—" : fmtNumber(r.cells[i] ?? null, { dp: fxDigits(r.cells[i] ?? null) })),
    })),
  ];
  const matrixHost = h("div", "mon-table");
  const matrix = DataTable<MatrixRow>({ columns: matrixCols, rows: [], rowKey: (r) => r.ccy, size: "xs" });
  matrixHost.append(matrix.el);
  frame.content.append(pairsHost, matrixHost);

  function render(): void {
    if (unmounted) return;
    viewSeg.update({ activeId: view });
    const rows = snap?.rows ?? [];
    pairs.update({ rows });
    const m = crossMatrix(rows);
    matrix.update({ rows: MATRIX_CCYS.map((ccy, i) => ({ ccy, cells: m[i] ?? [] })) });
    pairsHost.hidden = view !== "pairs";
    matrixHost.hidden = view !== "matrix";
    const valued = rows.filter((r) => r.last !== null);
    if (snap === null) frame.showEmpty(hostError !== null ? { lead: "FX rates are unavailable.", rest: HOST_DOWN_REST } : { lead: "Loading FX rates…", rest: "" });
    else if (rows.length > 0 && valued.length === 0 && !unsettled("", null, snap.refreshing)) frame.showEmpty(reasonStatement(rows[0]?.reason ?? "NO_SOURCE", "FX rates"));
    else frame.showEmpty(null);
    const personal = valued.some((r) => r.personalUse);
    const known = valued.reduce<number | null>((a, r) => (r.knownAtMs === null ? a : Math.max(a ?? 0, r.knownAtMs)), null);
    const ptax = valued.filter((r) => r.source === "bcb");
    frame.setProvenance({
      demo: false,
      personalUse: personal,
      knownAtMs: known,
      refreshing: snap?.refreshing === true,
      ...(personal ? {} : { provider: "BCB PTAX" }),
      ...(ptax.length > 0 ? { extraTags: [`PTAX ${ptax[0]?.refDate ?? ""} · end of day *`] } : {}),
    });
    frame.setDetail(
      view === "matrix"
        ? "Units of the column currency per one unit of the row currency, crossed through USD"
        : `${valued.length} of ${rows.length} pairs priced${rows.some((r) => needsPersonalUse(r.reason)) ? " · personal-use quotes off: PTAX fixings only" : ""}`,
    );
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      try {
        const buf = await queryDataset(hub, DS_FX, FX_DEFAULT, Date.now());
        if (unmounted || mine !== seq) return false;
        snap = decodeFx(buf);
        hostError = null;
      } catch (err) {
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
      return snap !== null && (snap.refreshing || snap.rows.some((r) => unsettled(r.state, r.reason, false)));
    },
    { everyMs: FX_POLL_MS, refreshMs: FX_REFRESH_MS, name: "FX" },
  );

  render();
  poller.now();
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      pairs.destroy();
      matrix.destroy();
      viewSeg.destroy();
      frame.destroy();
    },
  };
}
