// BAS — Broker activity summary, B3 (SPEC-0021 §4.9, Amendment A8). Four views:
// * Security / Market / Broker: per-broker buy/sell activity. It needs licensed B3 data (buyer/seller agent
//   codes) that no free source carries: on the real host these views show the entitlement statement (the host's
//   `brokers` table is frozen and always empty); on the mock hub (demo mode) they run on the pack's DEMO fixture,
//   badged "Demo data", with fictional brokers.
// * Investor flow: B3's own investor-type flow (BDI bulletin, official, keyless, about two sessions behind) from
//   the host's `board.bas` (S4): month-to-date buy/sell/net per investor type and the running net per cut-off.
import type { WidgetMountContext } from "../../../registry/contracts";
import { DataTable, type Column } from "../../../ui/DataTable";
import { Checkbox } from "../../../ui/Checkbox";
import { fmtCompact, fmtNumber, fmtSigned } from "../../../ui/format";
import { Segmented } from "../../../ui/Segmented";
import { Select } from "../../../ui/Select";
import { h } from "../../../ui/types";
import { decodeBoard, queryBoard, unsettledBoard, type BoardAnswer, type BoardRow } from "../../board/data";
import { hostSymbol, reasonStatement, toneOfSign } from "../../derivs/shared";
import { isUnsupportedRejection } from "../data/demo";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST } from "../shared/panel";
import {
  BAS_DEMO_BROKERS,
  BAS_STEPS,
  demoBroker,
  demoMarket,
  demoSecurity,
  grossOf,
  INVESTOR_LABEL,
  netOf,
  topByGross,
  TOP_N,
  type BrokerRow,
  type BrokerSecurityRow,
  type MarketRow,
  type SecurityActivity,
} from "./model";

export const BAS_POLL_MS = 10 * 60_000;
const REFRESH_MS = 2_000;
const SVG = "http://www.w3.org/2000/svg";

export type BasView = "security" | "market" | "broker" | "flow";
export const BAS_VIEWS: readonly { id: BasView; label: string }[] = [
  { id: "security", label: "Security view" },
  { id: "market", label: "Market view" },
  { id: "broker", label: "Broker view" },
  { id: "flow", label: "Investor flow" },
];

/** Security-view columns (the prototype's set: checkbox, Broker, Gross vol, Net vol). */
export const SECURITY_COLUMNS = ["", "Broker", "Gross vol", "Net vol"] as const;
export const SELECTED_GROUP = `SELECTED tracking top ${TOP_N}`;
export const OTHERS_GROUP = "OTHERS";

export const LICENSED_STATEMENT = {
  lead: "Broker activity needs licensed B3 data.",
  rest: "Per-broker buy/sell codes come only with licensed B3 market data; connect a BYOK B3 provider in KEYS. The Investor flow tab shows B3's own investor-type flow.",
};
export const NOT_B3_STATEMENT = { lead: "Broker activity covers B3 only.", rest: "Choose a B3-listed security." };

/** A multi-line chart (one polyline per series, `--series-n` colours) with a zero baseline. */
export function linesSvg(series: readonly { label: string; points: readonly (number | null)[] }[], label: string): SVGSVGElement {
  const W = 480;
  const H = 160;
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("class", "bas-chart__svg");
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", label);
  const values = series.flatMap((s) => s.points.filter((p): p is number => p !== null));
  const len = Math.max(0, ...series.map((s) => s.points.length));
  if (values.length === 0 || len < 2) return svg;
  const lo = Math.min(0, ...values);
  const hi = Math.max(0, ...values);
  const span = hi - lo || 1;
  const y = (v: number): number => H - ((v - lo) / span) * H;
  const base = document.createElementNS(SVG, "line");
  base.setAttribute("x1", "0");
  base.setAttribute("x2", String(W));
  base.setAttribute("y1", y(0).toFixed(1));
  base.setAttribute("y2", y(0).toFixed(1));
  base.setAttribute("class", "bas-chart__zero");
  svg.append(base);
  series.forEach((s, i) => {
    const pts = s.points
      .map((p, t) => (p === null ? null : `${((t / (len - 1)) * W).toFixed(1)},${y(p).toFixed(1)}`))
      .filter((p): p is string => p !== null)
      .join(" ");
    const line = document.createElementNS(SVG, "polyline");
    line.setAttribute("points", pts);
    line.setAttribute("class", "bas-chart__line");
    line.setAttribute("data-series", String(i + 1));
    line.style.stroke = `var(--series-${(i % 6) + 1})`;
    svg.append(line);
  });
  return svg;
}

function legend(labels: readonly string[]): HTMLElement {
  const el = h("div", "bas-legend");
  labels.forEach((l, i) => {
    const item = h("span", "bas-legend__item");
    const sw = h("span", "bas-swatch");
    sw.style.background = `var(--series-${(i % 6) + 1})`;
    item.append(sw, h("span", "", l));
    el.append(item);
  });
  return el;
}

/** The panel's B3 security (`PETR4`), `*` without one. */
export function basKey(ctx: WidgetMountContext): string {
  const s = hostSymbol(ctx.symbolDisplay);
  return s === null ? "*" : s.endsWith(".SA") ? s.slice(0, -3) : s;
}

export function mountBas(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  const frame = createMonitorFrame(container, ctx, { className: "mon-bas", label: "Broker activity summary" });
  const key = basKey(ctx);
  const demoSecurityCode = key === "*" ? "WDOZ6" : key;
  let view: BasView = "security";
  // The live host has no broker data, so its first answer opens on the real Investor flow unless the user chose.
  let picked = false;
  let metric: "net" | "gross" = "net";
  let auto = true;
  let selected: string[] = [];
  let broker = BAS_DEMO_BROKERS[0] ?? "";
  let demo = false;
  let answer: BoardAnswer | null = null;
  let daily: BoardAnswer | null = null;
  let hostError: string | null = null;
  let activity: SecurityActivity | null = null;
  let unmounted = false;
  let seq = 0;

  const tabs = Segmented({
    items: BAS_VIEWS.map((v) => ({ id: v.id, label: v.label })),
    activeId: view,
    size: "sm",
    onSelect: (id) => {
      view = id as BasView;
      picked = true;
      render();
    },
  });
  const chartSel = Select<"net" | "gross">({
    options: [
      { value: "net", label: "Net volume" },
      { value: "gross", label: "Gross volume" },
    ],
    value: metric,
    label: "Chart",
    onChange: (v) => {
      metric = v;
      render();
    },
  });
  const autoBox = Checkbox({
    checked: auto,
    label: `Auto-select top ${TOP_N}`,
    onChange: (v) => {
      auto = v;
      if (auto && activity !== null) selected = topByGross(activity.rows);
      render();
    },
  });
  const brokerSel = Select<string>({
    options: BAS_DEMO_BROKERS.map((b) => ({ value: b, label: b })),
    value: broker,
    label: "Broker",
    onChange: (v) => {
      broker = v;
      render();
    },
  });
  frame.setToolbar([tabs.el, chartSel.el, autoBox.el, brokerSel.el], [h("span", "drv-venue", `Brazil (B3)${key !== "*" ? ` · ${key}` : ""}`)]);

  // ---- tables
  const colorOf = (b: string): number => selected.indexOf(b);
  const secCols: Column<BrokerRow>[] = [
    {
      id: "sel",
      header: SECURITY_COLUMNS[0],
      align: "center",
      width: "22px",
      value: (r) => (colorOf(r.broker) >= 0 ? 1 : 0),
      render: (r) => {
        const sw = h("span", colorOf(r.broker) >= 0 ? "bas-swatch" : "bas-swatch bas-swatch--off");
        const i = colorOf(r.broker);
        if (i >= 0) sw.style.background = `var(--series-${(i % 6) + 1})`;
        return sw;
      },
    },
    { id: "broker", header: SECURITY_COLUMNS[1], align: "left", width: "minmax(110px, 2fr)", value: (r) => r.broker },
    { id: "gross", header: SECURITY_COLUMNS[2], align: "right", width: "minmax(70px, 1fr)", value: (r) => grossOf(r), render: (r) => h("span", "", fmtCompact(grossOf(r))) },
    { id: "net", header: SECURITY_COLUMNS[3], align: "right", width: "minmax(70px, 1fr)", value: (r) => netOf(r), render: (r) => h("span", "", fmtSigned(netOf(r), 0)), tone: (r) => toneOfSign(netOf(r)) },
  ];
  const secTable = DataTable<BrokerRow>({
    columns: secCols,
    rows: [],
    rowKey: (r) => r.broker,
    size: "xs",
    groupBy: (r) => (selected.includes(r.broker) ? SELECTED_GROUP : OTHERS_GROUP),
    onSelect: (b) => {
      auto = false;
      autoBox.update({ checked: false });
      selected = selected.includes(b) ? selected.filter((x) => x !== b) : selected.length < TOP_N ? [...selected, b] : selected;
      render();
    },
  });
  const mktTable = DataTable<MarketRow>({
    columns: [
      { id: "broker", header: "Broker", align: "left", width: "minmax(110px, 2fr)", value: (r) => r.broker },
      { id: "gross", header: "Gross value (BRL)", align: "right", value: (r) => r.grossValue, render: (r) => h("span", "", fmtCompact(r.grossValue)) },
      { id: "net", header: "Net value (BRL)", align: "right", value: (r) => r.netValue, render: (r) => h("span", "", fmtCompact(r.netValue)), tone: (r) => toneOfSign(r.netValue) },
      { id: "secs", header: "Securities", align: "right", value: (r) => r.securities },
      { id: "top", header: "Top security", align: "left", value: (r) => r.topSecurity },
    ],
    rows: [],
    rowKey: (r) => r.broker,
    size: "xs",
  });
  const brkTable = DataTable<BrokerSecurityRow>({
    columns: [
      { id: "sec", header: "Security", align: "left", value: (r) => r.security },
      { id: "gross", header: "Gross vol", align: "right", value: (r) => r.gross, render: (r) => h("span", "", fmtCompact(r.gross)) },
      { id: "net", header: "Net vol", align: "right", value: (r) => r.net, render: (r) => h("span", "", fmtSigned(r.net, 0)), tone: (r) => toneOfSign(r.net) },
      { id: "netv", header: "Net value", align: "right", value: (r) => r.netValue, render: (r) => h("span", "", fmtCompact(r.netValue)), tone: (r) => toneOfSign(r.netValue) },
      { id: "avg", header: "Avg price", align: "right", value: (r) => r.avgPrice, render: (r) => h("span", "", fmtNumber(r.avgPrice, { dp: 2 })) },
    ],
    rows: [],
    rowKey: (r) => r.security,
    size: "xs",
  });
  const invTable = DataTable<BoardRow>({
    columns: [
      { id: "investor", header: "Investor", align: "left", width: "minmax(120px, 2fr)", value: (r) => INVESTOR_LABEL[String(r["investor"])] ?? String(r["investor"] ?? "") },
      ...(["buy", "sell", "net"] as const).map(
        (k): Column<BoardRow> => ({
          id: k,
          header: `${k === "buy" ? "Buy" : k === "sell" ? "Sell" : "Net"} (BRL)`,
          align: "right",
          value: (r) => (typeof r[k] === "number" ? (r[k] as number) : null),
          render: (r) => h("span", "", typeof r[k] === "number" ? (k === "net" ? fmtSigned(r[k] as number, 0) : fmtCompact(r[k] as number)) : "—"),
          ...(k === "net" ? { tone: (r: BoardRow) => toneOfSign(typeof r["net"] === "number" ? r["net"] : null) } : {}),
        }),
      ),
      { id: "share", header: "Share %", align: "right", value: (r) => (typeof r["share"] === "number" ? r["share"] : null), render: (r) => h("span", "", typeof r["share"] === "number" ? fmtNumber(r["share"], { dp: 1 }) : "—") },
    ],
    rows: [],
    rowKey: (r) => String(r["investor"] ?? ""),
    size: "xs",
  });

  const left = h("div", "mon-table bas-left");
  const chartHead = h("div", "bas-chart__head");
  const chartBody = h("div", "bas-chart");
  const right = h("div", "bas-right");
  right.append(chartHead, chartBody);
  const split = h("div", "bas-split");
  split.append(left, right);
  frame.content.append(split);

  function renderSecurity(): void {
    const a = activity;
    if (a === null) return;
    if (auto) selected = topByGross(a.rows);
    const rows = [...a.rows].sort((x, y) => {
      const sx = selected.indexOf(x.broker);
      const sy = selected.indexOf(y.broker);
      if (sx >= 0 || sy >= 0) return (sx < 0 ? 99 : sx) - (sy < 0 ? 99 : sy);
      return grossOf(y) - grossOf(x);
    });
    secTable.update({ rows });
    left.replaceChildren(secTable.el);
    const unit = a.security.startsWith("WDO") || a.security.startsWith("WIN") ? "CONTRACTS" : "SHARES";
    chartHead.textContent = `CUMULATIVE ${metric === "net" ? "NET" : "GROSS"} VOLUME · ${unit} · ${a.security}`;
    const series = selected.map((b) => {
      const pts = a.series.get(b) ?? [];
      if (metric === "net") return { label: b, points: pts };
      // Gross: the running sum of absolute steps (a demo proxy of turnover through the session).
      let run = 0;
      return { label: b, points: pts.map((p, t) => (run += Math.abs(p - (t > 0 ? (pts[t - 1] ?? 0) : 0)))) };
    });
    chartBody.replaceChildren(linesSvg(series, chartHead.textContent), legend(selected));
  }

  function renderFlow(): void {
    const rows = answer?.rows ?? [];
    invTable.update({ rows });
    left.replaceChildren(invTable.el);
    const d = daily?.rows ?? [];
    const keys = Object.keys(INVESTOR_LABEL).filter((k) => d.some((r) => typeof r[`${k}_cum`] === "number"));
    chartHead.textContent = `RUNNING NET FLOW BY INVESTOR TYPE · BRL${answer?.notes["cutoff"] !== undefined ? ` · to ${answer.notes["cutoff"]}` : ""}`;
    chartBody.replaceChildren(
      linesSvg(
        keys.map((k) => ({ label: INVESTOR_LABEL[k] ?? k, points: d.map((r) => (typeof r[`${k}_cum`] === "number" ? (r[`${k}_cum`] as number) : null)) })),
        chartHead.textContent,
      ),
      legend(keys.map((k) => INVESTOR_LABEL[k] ?? k)),
    );
  }

  function render(): void {
    if (unmounted) return;
    tabs.update({ activeId: view });
    chartSel.update({ value: metric });
    brokerSel.el.hidden = view !== "broker";
    chartSel.el.hidden = view !== "security";
    autoBox.el.hidden = view !== "security";
    const notB3 = answer?.notes["why"]?.startsWith("NOT_B3") === true;
    const brokerView = view !== "flow";
    let showing = false;
    if (answer === null && !demo) {
      frame.showEmpty(hostError !== null ? { lead: "Broker activity is unavailable.", rest: HOST_DOWN_REST } : { lead: "Loading broker activity…", rest: "" });
    } else if (notB3) {
      frame.showEmpty(NOT_B3_STATEMENT);
    } else if (brokerView && !demo) {
      // The host's broker tables are always empty: licensed data only.
      frame.showEmpty(LICENSED_STATEMENT);
    } else if (!brokerView && !demo && (answer?.rows.length ?? 0) === 0) {
      frame.showEmpty(reasonStatement(answer?.reason ?? null, "B3 investor flow") ?? { lead: "Loading B3 investor flow…", rest: "" });
    } else {
      frame.showEmpty(null);
      showing = true;
      if (view === "security") {
        activity ??= demoSecurity(demoSecurityCode);
        renderSecurity();
      } else if (view === "market") {
        mktTable.update({ rows: demoMarket() });
        left.replaceChildren(mktTable.el);
        chartHead.textContent = "";
        chartBody.replaceChildren();
      } else if (view === "broker") {
        brkTable.update({ rows: demoBroker(broker) });
        left.replaceChildren(brkTable.el);
        chartHead.textContent = "";
        chartBody.replaceChildren();
      } else if (demo) {
        // No demo investor-flow fixture: the flow tab is real data only.
        frame.showEmpty({ lead: "Investor flow needs the Sentinel host.", rest: "Demo mode has no B3 bulletin; the real host serves B3's own investor-type flow." });
        showing = false;
      } else {
        renderFlow();
      }
    }
    frame.setProvenance({
      demo: demo && brokerView && showing,
      personalUse: false,
      knownAtMs: !demo && view === "flow" && showing ? (answer?.knownAtMs ?? null) : null,
      refreshing: answer?.refreshing === true,
      provider: "B3",
      ...(view === "flow" && !demo ? { extraTags: ["B3 bulletin · about two sessions behind *"] } : {}),
    });
    frame.setDetail(
      demo && brokerView
        ? `Fictional brokers · ${view === "security" ? `${demoSecurityCode} · ${BAS_STEPS} intraday steps · net = buy − sell` : view === "market" ? "all demo securities" : broker}`
        : view === "flow" && answer !== null
          ? `B3 investor participation (BDI)${answer.notes["scope"] !== undefined ? " · market-wide, not per security" : ""}${answer.notes["bulletin"] !== undefined ? ` · bulletin ${answer.notes["bulletin"]}` : ""}`
          : "",
    );
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      try {
        const now = Date.now();
        const buf = await queryBoard(hub, "bas", key, "investors", {}, now);
        if (unmounted || mine !== seq) return false;
        if (buf.byteLength === 0) {
          // The mock hub (demo mode): broker views on the badged fixture.
          demo = true;
          return false;
        }
        answer = decodeBoard(buf);
        if (!picked) view = "flow";
        if (answer.tables.includes("daily")) {
          const d = await queryBoard(hub, "bas", key, "daily", {}, now);
          if (unmounted || mine !== seq) return false;
          daily = d.byteLength === 0 ? null : decodeBoard(d);
        }
        hostError = null;
        return unsettledBoard(answer);
      } catch (err) {
        if (isUnsupportedRejection(err)) {
          demo = true;
          return false;
        }
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
    },
    { everyMs: BAS_POLL_MS, refreshMs: REFRESH_MS, name: "BAS" },
  );

  render();
  poller.now();
  return {
    setVisible(v) {
      poller.setVisible(v);
    },
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      secTable.destroy();
      mktTable.destroy();
      brkTable.destroy();
      invTable.destroy();
      tabs.destroy();
      chartSel.destroy();
      autoBox.destroy();
      brokerSel.destroy();
      frame.destroy();
    },
  };
}
