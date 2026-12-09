// MOST / MOV: market movers (SPEC-0021 §4.6, Amendment A3). Top gainers, losers and most active of a market
// and window, ranked by the host from `mkt.movers`: equities from the TradingView scanner (personal use,
// delayed), commodities from the GLCO front months. Classes without a source say so.
import type { WidgetMountContext } from "../../../registry/contracts";
import { DataTable, type Column } from "../../../ui/DataTable";
import { fmtCompact, fmtNumber, fmtSigned } from "../../../ui/format";
import { Segmented } from "../../../ui/Segmented";
import { Select } from "../../../ui/Select";
import { h } from "../../../ui/types";
import { DATASET_MOVERS, decodeMovers, queryUniverseDataset, type MoverRow, type Movers } from "../data/datasets";
import { withDemoFallback } from "../data/demo";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, PERSONAL_USE_LABEL } from "../shared/panel";
import { classState, moverName, moverRows, moversUnsettled, MOST_CLASSES, MOST_DIRECTIONS, MOST_MARKETS, MOST_N, MOST_WINDOWS, type MostClass, type MostDirection } from "./model";

export const MOST_KEY = "MOST.DEFAULT";
export const MOST_HOST_LEAD = "Movers are unavailable.";
export const MOST_POLL_MS = 60_000;
export const MOST_REFRESH_POLL_MS = 2_000;

const EMPTY: Movers = { market: "", window: "", refreshing: false, classes: [], rows: [] };

const tone = (v: number | null): "neutral" | "up" | "down" => (v === null || v === 0 ? "neutral" : v > 0 ? "up" : "down");
const price = (v: number | null): string => (v === null ? fmtNumber(null) : fmtNumber(v, { dp: Math.abs(v) < 10 ? 3 : 2 }));

export function mountMost(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = withDemoFallback(ctx.dataHub);
  const frame = createMonitorFrame(container, ctx, { className: "mon-most", label: "Market movers" });
  const modifier = (ctx.modifier ?? "").toUpperCase();
  let market = MOST_MARKETS.some((m) => m.id === modifier) ? modifier : "US";
  let window = "1D";
  let cls: MostClass = "equity";
  let direction: MostDirection = "gainers";
  let movers = EMPTY;
  let loaded = false;
  let demo = false;
  let hostError: string | null = null;
  let unmounted = false;
  let seq = 0;

  const marketSelect = Select<string>({
    options: MOST_MARKETS.map((m) => ({ value: m.id, label: m.label })),
    value: market,
    label: "Market",
    onChange: (v) => {
      market = v;
      refetch();
    },
  });
  const windowSeg = Segmented({
    items: MOST_WINDOWS.map((w) => ({ id: w, label: w })),
    activeId: window,
    size: "sm",
    onSelect: (id) => {
      window = id;
      refetch();
    },
  });
  const classSeg = Segmented({
    items: MOST_CLASSES.map((c) => ({ id: c.id, label: c.label })),
    activeId: cls,
    size: "sm",
    onSelect: (id) => {
      cls = id as MostClass;
      render();
    },
  });
  const dirSeg = Segmented({
    items: MOST_DIRECTIONS.map((d) => ({ id: d.id, label: d.label })),
    activeId: direction,
    size: "sm",
    onSelect: (id) => {
      direction = id as MostDirection;
      render();
    },
  });
  frame.setToolbar([marketSelect.el, windowSeg.el, classSeg.el, dirSeg.el]);

  const columns = (): Column<MoverRow>[] => {
    const text = (f: (r: MoverRow) => string) => (r: MoverRow) => h("span", "", f(r));
    const cols: Column<MoverRow>[] = [
      { id: "rank", header: "#", align: "right", width: "30px", value: (r) => r.rank },
      { id: "symbol", header: "Symbol", align: "left", width: "minmax(64px, 0.8fr)", value: (r) => r.symbol },
      { id: "name", header: "Name", align: "left", width: "minmax(110px, 2fr)", value: (r) => moverName(r) },
      { id: "last", header: "Last", align: "right", width: "minmax(64px, 1fr)", value: (r) => r.last, render: text((r) => price(r.last)) },
      { id: "net", header: "Net", align: "right", width: "minmax(58px, 1fr)", value: (r) => r.net, render: text((r) => (r.net === null ? fmtNumber(null) : fmtSigned(r.net, 2))), tone: (r) => tone(r.net) },
      { id: "chg", header: `${window} %`, align: "right", width: "minmax(58px, 1fr)", value: (r) => r.chgPct, render: text((r) => `${fmtSigned(r.chgPct, 2)}%`), tone: (r) => tone(r.chgPct) },
    ];
    if (cls === "equity") {
      cols.push(
        { id: "vol", header: "Volume", align: "right", width: "minmax(58px, 1fr)", value: (r) => r.volume, render: text((r) => fmtCompact(r.volume)) },
        { id: "tv", header: "Value $", align: "right", width: "minmax(58px, 1fr)", value: (r) => r.tradedValue, render: text((r) => fmtCompact(r.tradedValue)) },
        { id: "mcap", header: "Mkt cap $", align: "right", width: "minmax(58px, 1fr)", value: (r) => r.mcapUsd, render: text((r) => fmtCompact(r.mcapUsd)) },
        { id: "sector", header: "Sector", align: "left", width: "minmax(90px, 1.2fr)", value: (r) => r.sector },
      );
    }
    return cols;
  };

  const tableHost = h("div", "mon-table");
  frame.content.append(tableHost);
  const table = DataTable<MoverRow>({
    columns: columns(),
    rows: [],
    rowKey: (r) => `${r.direction}:${r.instrument}`,
    groupBy: (r) => MOST_DIRECTIONS.find((d) => d.id === r.direction)?.label ?? r.direction,
    size: "xs",
    onSelect: (key) => {
      const r = moverRows(movers, cls, direction).find((x) => `${x.direction}:${x.instrument}` === key);
      frame.setDetail(r === undefined ? "" : [moverName(r), r.symbol, r.currency ?? "", r.sector ?? ""].filter((b) => b !== "").join(" · "));
    },
  });
  tableHost.append(table.el);

  function render(): void {
    if (unmounted) return;
    marketSelect.update({ value: market });
    windowSeg.update({ activeId: window });
    classSeg.update({ activeId: cls });
    dirSeg.update({ activeId: direction });
    const rows = moverRows(movers, cls, direction);
    table.update({ columns: columns(), rows });
    if (!loaded) frame.showEmpty(hostError !== null ? { lead: MOST_HOST_LEAD, rest: HOST_DOWN_REST } : null);
    else frame.showEmpty(classState(movers, cls, direction, rows));
    const c = movers.classes.find((x) => x.assetClass === cls);
    frame.setProvenance({
      demo,
      personalUse: c?.personalUse === true,
      knownAtMs: c?.knownAtMs ?? null,
      refreshing: movers.refreshing,
      ...(c?.source ? { provider: c.source } : {}),
    });
    if (c !== undefined && c.universeSize > 0 && !demo) frame.setDetail(`${c.universeSize.toLocaleString("en-US")} ${cls === "equity" ? "liquid listings" : "contracts"} ranked${c.personalUse ? ` · ${PERSONAL_USE_LABEL}, delayed` : ""}`);
    else frame.setDetail(demo ? "Demo data" : "");
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      try {
        const buf = await queryUniverseDataset(hub, DATASET_MOVERS, MOST_KEY, Date.now(), { market, window, n: String(MOST_N) });
        if (unmounted || mine !== seq) return false;
        movers = decodeMovers(buf);
        demo = hub.isDemoBuffer(buf);
        hostError = null;
        loaded = true;
      } catch (err) {
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
      return moversUnsettled(movers);
    },
    { everyMs: MOST_POLL_MS, refreshMs: MOST_REFRESH_POLL_MS, name: "MOST" },
  );

  function refetch(): void {
    movers = EMPTY;
    loaded = false;
    render();
    poller.now();
  }

  render();
  poller.now();

  return {
    setVisible(next) {
      poller.setVisible(next);
    },
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      table.destroy();
      for (const c of [marketSelect, windowSeg, classSeg, dirSeg]) c.destroy();
      frame.destroy();
    },
  };
}
