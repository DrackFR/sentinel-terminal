// Drawing document types (SPEC-0008 §4.4, §4.4.2). Points are (UTC epoch s, price); pixels are never stored.
import type { PriceAdjustmentMode, ScopeClass } from "../core/types";

export type DrawingKind =
  | "trend"
  | "ray"
  | "extended"
  | "hline"
  | "hray"
  | "vline"
  | "channel"
  | "fib-retracement"
  | "fib-extension"
  | "rect"
  | "ellipse"
  | "triangle"
  | "path"
  | "text"
  | "price-note"
  | "measure";

export interface Point {
  readonly t: number;
  readonly p: number;
}

/** Colours are stored as token names (e.g. "series-1", "accent"), never as colour values. */
export interface DrawingStyle {
  readonly color: string;
  readonly width: 1 | 2 | 3;
  readonly dash: "solid" | "dash" | "dot";
}

export interface Drawing {
  readonly id: string;
  readonly kind: DrawingKind;
  readonly points: readonly Point[];
  readonly style: DrawingStyle;
  readonly text?: string;
  readonly locked: boolean;
  readonly hidden: boolean;
}

/** Persisted value under C4 namespace `chart.drawings`, key `<FIGI>|<scope>|<mode>`. */
export interface DrawingsDocV1 {
  readonly v: 1;
  readonly figi: string;
  readonly scope: ScopeClass;
  readonly mode: PriceAdjustmentMode;
  readonly items: readonly Drawing[];
}
