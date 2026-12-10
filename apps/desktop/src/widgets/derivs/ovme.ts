// OVME: Black-Scholes-Merton option valuation (SPEC-0021 A5). Price, Greeks and the implied volatility of a
// market price, computed locally (data/bsm.ts). Inputs are prefilled from the host's `opt.chain` (spot,
// strike, expiry, vendor IV, mid) and stay editable; the rate and dividend yield are the user's assumptions.
import type { WidgetMountContext } from "../../registry/contracts";
import { Button } from "../../ui/Button";
import { fmtNumber } from "../../ui/format";
import { KeyValue, type KeyValueRow } from "../../ui/KeyValue";
import { Segmented } from "../../ui/Segmented";
import { TextInput, parseDecimal } from "../../ui/TextInput";
import { h } from "../../ui/types";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST } from "../monitors/shared/panel";
import { bsm, impliedVol, type BsmResult, type OptionKind } from "./data/bsm";
import { decodeChain, DS_OPT_CHAIN, mid, queryDataset, strikeRows, type Chain } from "./data/datasets";
import { daysTo, isoDay, parseOvmeModifier, reasonStatement, symbolOf, unsettled } from "./shared";

export const OVME_POLL_MS = 60_000;
export const OVME_REFRESH_MS = 2_000;
/** Default assumptions, shown as editable inputs (not market data). */
export const DEFAULT_RATE_PCT = 4;
export const DEFAULT_DIV_PCT = 0;

export interface OvmeForm {
  readonly kind: OptionKind;
  readonly spot: number | null;
  readonly strike: number | null;
  readonly days: number | null;
  readonly ratePct: number | null;
  readonly divPct: number | null;
  readonly volPct: number | null;
  readonly marketPrice: number | null;
}

export interface OvmeOutput {
  readonly model: BsmResult | null;
  /** Implied volatility (fraction) of the market price, or null without one or outside the no-arbitrage bounds. */
  readonly iv: number | null;
}

/** Values the form; null pieces leave their outputs empty. */
export function valueOption(f: OvmeForm): OvmeOutput {
  if (f.spot === null || f.strike === null || f.days === null || f.ratePct === null || f.divPct === null) return { model: null, iv: null };
  const base = { kind: f.kind, spot: f.spot, strike: f.strike, t: f.days / 365, r: f.ratePct / 100, q: f.divPct / 100 };
  const model = f.volPct === null ? null : bsm({ ...base, sigma: f.volPct / 100 });
  const iv = f.marketPrice === null ? null : impliedVol(f.marketPrice, base);
  return { model, iv };
}

/** The form prefilled from a chain: the contract named by the modifier, else the ATM call of the expiry. */
export function prefillFromChain(chain: Chain, nowMs: number, pick: { side: OptionKind; strike: number } | null): OvmeForm {
  const spot = chain.underlying.price;
  const rows = strikeRows(chain.contracts);
  let strike = pick?.strike ?? null;
  if (strike === null && spot !== null && rows.length > 0) strike = rows.reduce((b, r) => (Math.abs(r.strike - spot) < Math.abs(b - spot) ? r.strike : b), rows[0]?.strike ?? 0);
  const kind: OptionKind = pick?.side ?? "call";
  const row = rows.find((r) => r.strike === strike);
  const c = row === undefined ? null : kind === "call" ? row.call : row.put;
  const days = chain.expiry === null ? null : Math.max(0, daysTo(chain.expiry, nowMs));
  return {
    kind,
    spot,
    strike,
    days: days === null ? null : Math.round(days * 100) / 100,
    ratePct: DEFAULT_RATE_PCT,
    divPct: DEFAULT_DIV_PCT,
    volPct: c?.iv === null || c?.iv === undefined ? null : Math.round(c.iv * 10_000) / 100,
    marketPrice: mid(c) ?? c?.last ?? null,
  };
}

const EMPTY_FORM: OvmeForm = { kind: "call", spot: null, strike: null, days: null, ratePct: DEFAULT_RATE_PCT, divPct: DEFAULT_DIV_PCT, volPct: null, marketPrice: null };
const FIELDS = [
  { key: "spot", label: "Spot", unit: "" },
  { key: "strike", label: "Strike", unit: "" },
  { key: "days", label: "Days", unit: "d" },
  { key: "volPct", label: "Vol", unit: "%" },
  { key: "ratePct", label: "Rate", unit: "%" },
  { key: "divPct", label: "Div yield", unit: "%" },
  { key: "marketPrice", label: "Market price", unit: "" },
] as const;
type FieldKey = (typeof FIELDS)[number]["key"];

export function mountOvme(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  const frame = createMonitorFrame(container, ctx, { className: "drv-ovme", label: "Option valuation" });
  const pick = parseOvmeModifier(ctx.modifier);
  const symbol = symbolOf(ctx, "SPY");
  let chain: Chain | null = null;
  let hostError: string | null = null;
  let form: OvmeForm = { ...EMPTY_FORM, ...(pick !== null ? { kind: pick.side, strike: pick.strike } : {}) };
  let dirty = false;
  let unmounted = false;
  let seq = 0;

  const kindSeg = Segmented({
    items: [
      { id: "call", label: "Call" },
      { id: "put", label: "Put" },
    ],
    activeId: form.kind,
    size: "sm",
    onSelect: (id) => {
      form = { ...form, kind: id === "put" ? "put" : "call" };
      dirty = true;
      compute();
    },
  });
  const reset = Button({ label: "Reset from chain", variant: "ghost", size: "sm", onClick: () => {
    dirty = false;
    if (chain !== null) prefill(chain);
  } });
  frame.setToolbar([h("span", "drv-ovme__sym", symbol), kindSeg.el], [reset.el]);

  const inputs = new Map<FieldKey, ReturnType<typeof TextInput>>();
  const formEl = h("div", "drv-ovme__form");
  for (const f of FIELDS) {
    const input = TextInput({
      value: "",
      kind: "number",
      size: "sm",
      label: f.label,
      ...(f.unit !== "" ? { unit: f.unit } : {}),
      onInput: (v) => {
        const n = parseDecimal(v);
        form = { ...form, [f.key]: n === undefined ? null : n };
        dirty = true;
        compute();
      },
    });
    inputs.set(f.key, input);
    const cell = h("label", "drv-ovme__field");
    cell.append(h("span", "drv-ovme__label", f.label), input.el);
    formEl.append(cell);
  }
  const out = KeyValue({ groups: [], dense: true });
  frame.content.append(formEl, out.el);

  function syncInputs(): void {
    kindSeg.update({ activeId: form.kind });
    for (const f of FIELDS) {
      const v = form[f.key];
      inputs.get(f.key)?.update({ value: v === null ? "" : String(v) });
    }
  }

  function prefill(c: Chain): void {
    form = prefillFromChain(c, Date.now(), pick === null ? null : { side: form.kind, strike: form.strike ?? pick.strike });
    syncInputs();
    compute();
  }

  function compute(): void {
    const { model, iv } = valueOption(form);
    const n = (v: number | null | undefined, dp: number): string => fmtNumber(v ?? null, { dp });
    const modelRows: KeyValueRow[] = [
      { key: "Price", value: n(model?.price, 4) },
      { key: "Delta", value: n(model?.delta, 4) },
      { key: "Gamma", value: n(model?.gamma, 5) },
      { key: "Vega (per vol pt)", value: n(model?.vega, 4) },
      { key: "Theta (per day)", value: n(model?.theta, 4) },
      { key: "Rho (per 1%)", value: n(model?.rho, 4) },
    ];
    const diff = model !== null && form.marketPrice !== null ? model.price - form.marketPrice : null;
    const marketRows: KeyValueRow[] = [
      { key: "Market price", value: n(form.marketPrice, 4) },
      { key: "Implied vol", value: iv === null ? n(null, 2) : `${n(iv * 100, 2)}%` },
      { key: "Model − market", value: n(diff, 4), tone: diff === null || diff === 0 ? "neutral" : diff > 0 ? "up" : "down" },
    ];
    out.update({ groups: [{ title: `Black-Scholes-Merton · ${form.kind}`, rows: modelRows }, { title: "Market", rows: marketRows }] });
  }

  function render(): void {
    if (unmounted) return;
    const c = chain;
    const hasChain = c !== null && c.contracts.length > 0;
    // The calculator works without a chain: show a statement only while nothing is known at all.
    if (c === null && hostError !== null && form.spot === null) frame.showEmpty({ lead: "The option chain is unavailable.", rest: `${HOST_DOWN_REST} Inputs can still be typed once it answers.` });
    else frame.showEmpty(null);
    frame.setProvenance({ demo: false, personalUse: c?.personalUse === true, knownAtMs: hasChain ? (c?.knownAtMs ?? null) : null, refreshing: c?.refreshing === true, ...(c?.source === "brapi" ? { provider: "brapi", extraTags: ["B3 · brapi Pro · end of day *"] } : {}) });
    if (c !== null && !hasChain) frame.setDetail(reasonStatement(c.reason, "option chains")?.lead ?? "No contracts for this expiry; type the inputs.");
    else if (c !== null) frame.setDetail(`${c.underlying.name ?? c.symbol} · expiry ${c.expiry === null ? "—" : isoDay(c.expiry)} · rate and dividend yield are assumptions`);
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      try {
        const buf = await queryDataset(hub, DS_OPT_CHAIN, symbol, Date.now(), pick === null ? {} : { expiry: String(pick.expiry) });
        if (unmounted || mine !== seq) return false;
        chain = decodeChain(buf);
        hostError = null;
        if (!dirty && chain.contracts.length > 0) prefill(chain);
      } catch (err) {
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
      return chain !== null && unsettled(chain.state, chain.reason, chain.refreshing);
    },
    { everyMs: OVME_POLL_MS, refreshMs: OVME_REFRESH_MS, name: "OVME" },
  );

  syncInputs();
  compute();
  render();
  poller.now();
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      for (const i of inputs.values()) i.destroy();
      kindSeg.destroy();
      reset.destroy();
      out.destroy();
      frame.destroy();
    },
  };
}
