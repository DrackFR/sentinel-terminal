// GLCO model (SPEC-0021 §4.5, A3): pure rows and columns for the three modes. Changes are computed from the
// host's reference closes; a missing base is "—", never 0. Spreads need the futures curve (licensed, BYOK):
// their columns are always "—" until a curve source is served.
import { fmtNumber, fmtPct, fmtSigned } from "../../../ui/format";
import type { IndexSnapshotRow } from "../data/datasets";
import { GLCO_CONTRACTS, type GlcoContract, type GlcoGroup } from "../data/universes/glco";
import { ratioChange } from "../shared/format";

export type GlcoMode = "performance" | "averages" | "spreads";

export const GLCO_MODES: readonly { readonly id: GlcoMode; readonly label: string }[] = [
  { id: "performance", label: "Performance" },
  { id: "averages", label: "Averages" },
  { id: "spreads", label: "Spreads" },
];

export interface GlcoRow {
  readonly contract: GlcoContract;
  readonly group: GlcoGroup;
  readonly snap: IndexSnapshotRow | undefined;
  readonly last: number | null;
  readonly net: number | null;
  /** Percent changes (2.5 = +2.5 %). */
  readonly chgPct: number | null;
  readonly wkPct: number | null;
  readonly moPct: number | null;
  readonly ytdPct: number | null;
  readonly ma50: number | null;
  readonly ma200: number | null;
  readonly vsMa50Pct: number | null;
  readonly vsMa200Pct: number | null;
}

const pct = (last: number | null, base: number | null | undefined): number | null => {
  const r = ratioChange(last, base ?? null);
  return r === null ? null : r * 100;
};

/** One row per contract in display order; rows the host has not served keep nulls. */
export function glcoRows(byId: ReadonlyMap<string, IndexSnapshotRow>): GlcoRow[] {
  return GLCO_CONTRACTS.map((contract) => {
    const snap = byId.get(contract.id);
    const last = snap?.last ?? null;
    const prev = snap?.prevClose ?? null;
    return {
      contract,
      group: contract.group,
      snap,
      last,
      net: last !== null && prev !== null ? last - prev : null,
      chgPct: pct(last, prev),
      wkPct: pct(last, snap?.close5d),
      moPct: pct(last, snap?.close1m),
      ytdPct: pct(last, snap?.ytdBase),
      ma50: snap?.ma50 ?? null,
      ma200: snap?.ma200 ?? null,
      vsMa50Pct: pct(last, snap?.ma50),
      vsMa200Pct: pct(last, snap?.ma200),
    };
  });
}

/** Price precision: 3 dp under 10, else 2. */
export function fmtPrice(v: number | null): string {
  if (v === null) return fmtNumber(null);
  return fmtNumber(v, { dp: Math.abs(v) < 10 ? 3 : 2 });
}

export type Tone = "neutral" | "up" | "down";
export const toneOfPct = (v: number | null): Tone => (v === null || v === 0 ? "neutral" : v > 0 ? "up" : "down");

export interface GlcoColumn {
  readonly id: string;
  readonly header: string;
  readonly align: "left" | "right";
  readonly width: string;
  readonly value: (r: GlcoRow) => string | number | null;
  readonly text: (r: GlcoRow) => string;
  readonly tone?: (r: GlcoRow) => Tone;
}

const signedPct = (v: number | null): string => (v === null ? fmtPct(null) : `${fmtSigned(v, 2)}%`);

const base: readonly GlcoColumn[] = [
  { id: "name", header: "Name", align: "left", width: "minmax(110px, 1.6fr)", value: (r) => r.contract.name, text: (r) => r.contract.name },
  { id: "root", header: "Tkr", align: "left", width: "48px", value: (r) => r.contract.root, text: (r) => r.contract.root },
  { id: "venue", header: "Venue", align: "left", width: "46px", value: (r) => r.contract.venue, text: (r) => r.contract.venue },
  { id: "unit", header: "Unit", align: "left", width: "62px", value: (r) => r.contract.unit, text: (r) => r.contract.unit },
  { id: "last", header: "Last", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.last, text: (r) => fmtPrice(r.last) },
];

const pctCol = (id: string, header: string, f: (r: GlcoRow) => number | null): GlcoColumn => ({
  id,
  header,
  align: "right",
  width: "minmax(62px, 1fr)",
  value: f,
  text: (r) => signedPct(f(r)),
  tone: (r) => toneOfPct(f(r)),
});

const priceCol = (id: string, header: string, f: (r: GlcoRow) => number | null): GlcoColumn => ({
  id,
  header,
  align: "right",
  width: "minmax(70px, 1fr)",
  value: f,
  text: (r) => fmtPrice(f(r)),
});

const dashCol = (id: string, header: string): GlcoColumn => ({ id, header, align: "right", width: "minmax(80px, 1fr)", value: () => null, text: () => fmtNumber(null) });

export function glcoColumns(mode: GlcoMode): GlcoColumn[] {
  switch (mode) {
    case "performance":
      return [
        ...base,
        { id: "net", header: "Net", align: "right", width: "minmax(62px, 1fr)", value: (r) => r.net, text: (r) => (r.net === null ? fmtNumber(null) : fmtSigned(r.net, r.last !== null && Math.abs(r.last) < 10 ? 3 : 2)), tone: (r) => toneOfPct(r.net) },
        pctCol("chg", "%Chg", (r) => r.chgPct),
        pctCol("wk", "5D %", (r) => r.wkPct),
        pctCol("mo", "1M %", (r) => r.moPct),
        pctCol("ytd", "YTD %", (r) => r.ytdPct),
      ];
    case "averages":
      return [...base, priceCol("ma50", "50D avg", (r) => r.ma50), pctCol("vs50", "vs 50D", (r) => r.vsMa50Pct), priceCol("ma200", "200D avg", (r) => r.ma200), pctCol("vs200", "vs 200D", (r) => r.vsMa200Pct)];
    case "spreads":
      return [...base, dashCol("m1m2", "M1–M2"), dashCol("m1m2pct", "M1–M2 %"), dashCol("curve", "Curve")];
  }
}

/** The source line under the table: which rows came from where. */
export function glcoSourceText(rows: readonly GlcoRow[]): string {
  const served = rows.filter((r) => r.last !== null);
  const personal = served.filter((r) => r.snap?.personalUse === true).length;
  const fred = served.filter((r) => r.snap?.state === "eod" && r.snap.personalUse !== true).length;
  const bits: string[] = [];
  if (personal > 0) bits.push(`${personal} front months (personal use, delayed)`);
  if (fred > 0) bits.push(`${fred} FRED spot closes (end of day)`);
  const missing = rows.length - served.length;
  if (missing > 0) bits.push(`${missing} without a source`);
  return bits.join(" · ");
}
