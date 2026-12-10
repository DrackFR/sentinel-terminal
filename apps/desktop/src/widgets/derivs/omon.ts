// OMON / VOMON: option chain by expiry (SPEC-0021 A5). Calls and puts side by side around the strike, from
// the host's `opt.chain` (Yahoo options, personal use, delayed). B3 underlyings (`.SA`) come from brapi Pro (batch K): end-of-day chains, host Black–Scholes IVs.
import type { WidgetMountContext } from "../../registry/contracts";
import { Button } from "../../ui/Button";
import { DataTable, TABLE_ROW_PX_XS, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtNumber, fmtSigned } from "../../ui/format";
import { Select } from "../../ui/Select";
import { TextInput } from "../../ui/TextInput";
import { h } from "../../ui/types";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST } from "../monitors/shared/panel";
import { decodeChain, DS_OPT_CHAIN, mid, queryDataset, strikeRows, type Chain, type Contract, type StrikeRow } from "./data/datasets";
import { daysTo, hostSymbol, isoDay, ovmeModifier, pctOf, reasonStatement, symbolOf, toneOfSign, unsettled } from "./shared";

export const OMON_POLL_MS = 60_000;
export const OMON_REFRESH_MS = 2_000;
export const OMON_HOST_LEAD = "The option chain is unavailable.";
const NEAREST = "nearest";

const px = (v: number | null): string => fmtNumber(v, { dp: 2 });
const ivText = (v: number | null): string => (v === null ? fmtNumber(null) : `${fmtNumber(pctOf(v), { dp: 1 })}%`);

export function mountOmon(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  const frame = createMonitorFrame(container, ctx, { className: "drv-omon", label: "Option monitor" });
  let symbol = symbolOf(ctx, "SPY");
  let expiry: string = NEAREST;
  let chain: Chain | null = null;
  let hostError: string | null = null;
  let selected: number | null = null;
  let centered = false;
  let unmounted = false;
  let seq = 0;

  const symbolInput = TextInput({
    value: symbol,
    size: "sm",
    label: "Underlying",
    onCommit: (v) => {
      const s = hostSymbol(v);
      if (s === null || s === symbol) return;
      symbol = s;
      expiry = NEAREST;
      refetch();
    },
  });
  const expirySelect = Select<string>({ options: [{ value: NEAREST, label: "Nearest expiry" }], value: NEAREST, label: "Expiry", onChange: (v) => {
    expiry = v;
    refetch();
  } });
  const ovme = Button({ label: "OVME", variant: "ghost", size: "sm", title: "Value the selected contract", onClick: () => openOvme("call") });
  frame.setToolbar([symbolInput.el, expirySelect.el], [ovme.el]);

  function openOvme(side: "call" | "put"): void {
    const e = chain?.expiry ?? null;
    const k = selected ?? atmStrike();
    if (ctx.openFunction === undefined || e === null || k === null) return;
    ctx.openFunction("OVME", { symbolDisplay: symbol, modifier: ovmeModifier(side, k, e) });
  }

  function atmStrike(): number | null {
    const spot = chain?.underlying.price ?? null;
    const rows = strikeRows(chain?.contracts ?? []);
    if (spot === null || rows.length === 0) return null;
    return rows.reduce((best, r) => (Math.abs(r.strike - spot) < Math.abs(best - spot) ? r.strike : best), rows[0]?.strike ?? 0);
  }

  const side = (pick: (r: StrikeRow) => Contract | null, tag: string): Column<StrikeRow>[] => {
    const text = (f: (c: Contract | null) => string) => (r: StrikeRow) => h("span", "", f(pick(r)));
    return [
      { id: `${tag}-bid`, header: "Bid", align: "right", width: "minmax(48px, 1fr)", value: (r) => pick(r)?.bid ?? null, render: text((c) => px(c?.bid ?? null)) },
      { id: `${tag}-ask`, header: "Ask", align: "right", width: "minmax(48px, 1fr)", value: (r) => pick(r)?.ask ?? null, render: text((c) => px(c?.ask ?? null)) },
      { id: `${tag}-last`, header: "Last", align: "right", width: "minmax(48px, 1fr)", value: (r) => pick(r)?.last ?? null, render: text((c) => px(c?.last ?? null)), tone: (r) => toneOfSign(pick(r)?.change ?? null) },
      { id: `${tag}-iv`, header: "IV", align: "right", width: "minmax(46px, 1fr)", value: (r) => pick(r)?.iv ?? null, render: text((c) => ivText(c?.iv ?? null)) },
      { id: `${tag}-vol`, header: "Vol", align: "right", width: "minmax(44px, 1fr)", value: (r) => pick(r)?.volume ?? null, render: text((c) => fmtCompact(c?.volume ?? null)) },
      { id: `${tag}-oi`, header: "OI", align: "right", width: "minmax(44px, 1fr)", value: (r) => pick(r)?.openInterest ?? null, render: text((c) => fmtCompact(c?.openInterest ?? null)) },
    ];
  };
  const columns: Column<StrikeRow>[] = [
    ...side((r) => r.call, "c"),
    { id: "strike", header: "Strike", align: "center", width: "minmax(60px, 1fr)", value: (r) => r.strike, render: (r) => h("strong", "drv-strike", fmtNumber(r.strike, { dp: r.strike % 1 === 0 ? 0 : 2 })) },
    ...side((r) => r.put, "p"),
  ];

  const tableHost = h("div", "mon-table");
  frame.content.append(tableHost);
  const table = DataTable<StrikeRow>({
    columns,
    rows: [],
    rowKey: (r) => String(r.strike),
    size: "xs",
    onSelect: (key) => {
      selected = Number(key);
      describe();
    },
    onActivate: (key) => {
      selected = Number(key);
      openOvme((chain?.underlying.price ?? 0) > selected ? "put" : "call");
    },
  });
  tableHost.append(table.el);

  /**
   * Scrolls the at-the-money strike to the middle of the table once per loaded chain. The panel may not be laid
   * out yet (mount, maximize), so it retries for a moment until the table body can scroll.
   */
  function centerAtm(rows: readonly StrikeRow[], tries = 20): void {
    const k = atmStrike();
    const body = table.el.querySelector<HTMLElement>(".ui-table__body");
    const idx = rows.findIndex((r) => r.strike === k);
    if (body === null || idx < 0 || unmounted) return;
    if (body.clientHeight === 0 || body.scrollHeight <= body.clientHeight) {
      if (tries > 0) setTimeout(() => centerAtm(rows, tries - 1), 150);
      return;
    }
    body.scrollTop = Math.max(0, idx * TABLE_ROW_PX_XS - body.clientHeight / 2);
  }

  function describe(): void {
    const row = strikeRows(chain?.contracts ?? []).find((r) => r.strike === selected);
    if (row === undefined) return;
    const bit = (c: Contract | null, name: string): string => (c === null ? `${name} —` : `${c.contract} mid ${px(mid(c))}${c.itm === true ? " ITM" : ""}`);
    frame.setDetail(`${bit(row.call, "call")} · ${bit(row.put, "put")} · Enter opens OVME`);
  }

  function render(): void {
    if (unmounted) return;
    const c = chain;
    symbolInput.update({ value: symbol, size: "sm", label: "Underlying" });
    const opts = [{ value: NEAREST, label: "Nearest expiry" }, ...(c?.expiries ?? []).map((e) => ({ value: String(e), label: `${isoDay(e)} (${Math.max(0, Math.round(daysTo(e, Date.now())))}d)` }))];
    expirySelect.update({ options: opts, value: expiry === NEAREST || opts.some((o) => o.value === expiry) ? expiry : NEAREST, label: "Expiry" });
    const rows = strikeRows(c?.contracts ?? []);
    table.update({ rows });
    if (c === null) frame.showEmpty(hostError !== null ? { lead: OMON_HOST_LEAD, rest: HOST_DOWN_REST } : { lead: "Loading the option chain…", rest: "" });
    else if (rows.length === 0) frame.showEmpty(reasonStatement(c.reason, "option chains") ?? (c.state === "pending" ? { lead: "Loading the option chain…", rest: "" } : { lead: "No contracts for this expiry.", rest: "" }));
    else frame.showEmpty(null);
    if (!centered && rows.length > 0) {
      centered = true;
      centerAtm(rows);
    }
    frame.setProvenance({ demo: false, personalUse: c?.personalUse === true, knownAtMs: rows.length > 0 ? (c?.knownAtMs ?? null) : null, refreshing: c?.refreshing === true, ...(c?.source === "brapi" ? { provider: "brapi", extraTags: ["B3 · brapi Pro · end of day *"] } : {}) });
    if (c !== null && rows.length > 0 && selected === null) {
      const u = c.underlying;
      const chg = u.price !== null && u.prevClose !== null ? u.price - u.prevClose : null;
      frame.setDetail(
        [u.name ?? c.symbol, `${px(u.price)} ${u.currency ?? ""}`.trim(), chg === null ? "" : fmtSigned(chg, 2), c.expiry === null ? "" : `expiry ${isoDay(c.expiry)}`, `${c.contracts.length} contracts`]
          .filter((b) => b !== "")
          .join(" · "),
      );
    }
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      try {
        const params: Record<string, string> = expiry === NEAREST ? {} : { expiry };
        const buf = await queryDataset(hub, DS_OPT_CHAIN, symbol, Date.now(), params);
        if (unmounted || mine !== seq) return false;
        chain = decodeChain(buf);
        hostError = null;
      } catch (err) {
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
      return chain !== null && unsettled(chain.state, chain.reason, chain.refreshing);
    },
    { everyMs: OMON_POLL_MS, refreshMs: OMON_REFRESH_MS, name: "OMON" },
  );

  function refetch(): void {
    chain = null;
    selected = null;
    centered = false;
    frame.setDetail("");
    render();
    poller.now();
  }

  render();
  poller.now();
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      table.destroy();
      for (const c of [symbolInput, expirySelect, ovme]) c.destroy();
      frame.destroy();
    },
  };
}
