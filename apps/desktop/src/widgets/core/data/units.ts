// Minor currency units (SPEC-0008 §4.4.1, §4.3). Pure. `minorUnit` is case-sensitive:
// `GBP` is pounds, `GBp` is pence.

export interface MinorUnit {
  /** The major currency code. */
  readonly ccy: string;
  /** Multiplier from the quote unit to the major unit (0.01 for pence, 1 otherwise). */
  readonly k: number;
}

export interface MajorPrice {
  /** The price expressed in the major unit. */
  readonly value: number;
  /** The major currency code. */
  readonly ccy: string;
  /** The multiplier that was applied. */
  readonly k: number;
}

const MINOR: Readonly<Record<string, MinorUnit>> = {
  GBp: { ccy: "GBP", k: 0.01 },
  GBX: { ccy: "GBP", k: 0.01 },
  GBPp: { ccy: "GBP", k: 0.01 },
  ZAc: { ccy: "ZAR", k: 0.01 },
  ZAC: { ccy: "ZAR", k: 0.01 },
  ILA: { ccy: "ILS", k: 0.01 },
};

/** The major unit of a quote currency; `null` for a missing (`null`, `undefined`, `''`) code. */
export function minorUnit(ccy: string | null | undefined): MinorUnit | null {
  if (ccy === null || ccy === undefined || ccy === "") return null;
  return Object.prototype.hasOwnProperty.call(MINOR, ccy) ? (MINOR[ccy] ?? null) : { ccy, k: 1 };
}

/**
 * A quote-unit price converted to the major unit (2,345 GBp -> 23.45 GBP). `null` when the
 * currency is unknown or the price is missing (non-finite): missing stays missing.
 * A k of 0.01 is applied as a division by 100 so that 2,345 GBp gives exactly 23.45.
 */
export function toMajorPrice(price: number, ccy: string | null | undefined): MajorPrice | null {
  const unit = minorUnit(ccy);
  if (unit === null || !Number.isFinite(price)) return null;
  const value = unit.k === 1 ? price : price / Math.round(1 / unit.k);
  return { value, ccy: unit.ccy, k: unit.k };
}
