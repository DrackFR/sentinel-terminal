// Quote-list items (SPEC-0008 §4.5.1 "Items"). Pure: no DOM. Items are canonical FIGIs only (D1).
import type { QuoteListDocV1 } from "../../../../registry/contracts";

export type { QuoteListDocV1 };

export interface QuoteListItem {
  readonly figi: string;
  readonly symbol: string;
}

/** Canonical FIGI (§4.5.1). */
export const FIGI_RE = /^[B-DF-HJ-NP-TV-Z]{2}G[B-DF-HJ-NP-TV-Z0-9]{8}[0-9]$/;
export const MAX_LIST_ITEMS = 500;
export const LIST_FULL_STATEMENT = "This list is full (500 securities).";

export function isFigi(value: unknown): value is string {
  return typeof value === "string" && FIGI_RE.test(value);
}

export interface AddItemResult {
  readonly doc: QuoteListDocV1;
  /** True when the item was appended (false for a duplicate, an invalid FIGI or a full list). */
  readonly added: boolean;
  readonly statement?: string;
}

/** An empty list document. */
export function emptyList(name: string): QuoteListDocV1 {
  return { v: 1, name, items: [], cols: null };
}

/**
 * Appends `item`. A duplicate FIGI is ignored silently (checked first, so a full list still
 * ignores duplicates without a statement); the 501st item is refused with LIST_FULL_STATEMENT;
 * a non-canonical FIGI is refused with "Not found: <symbol or figi>". `doc` is never mutated.
 */
export function addItem(doc: QuoteListDocV1, item: QuoteListItem): AddItemResult {
  if (!isFigi(item.figi)) {
    const label = item.symbol.trim() !== "" ? item.symbol.trim() : item.figi;
    return { doc, added: false, statement: `Not found: ${label}` };
  }
  if (doc.items.some((it) => it.figi === item.figi)) return { doc, added: false };
  if (doc.items.length >= MAX_LIST_ITEMS) return { doc, added: false, statement: LIST_FULL_STATEMENT };
  const symbol = item.symbol.trim() !== "" ? item.symbol.trim() : item.figi;
  return { doc: { ...doc, items: [...doc.items, { figi: item.figi, symbol }] }, added: true };
}

export interface AddItemsResult {
  readonly doc: QuoteListDocV1;
  readonly added: number;
  readonly statement?: string;
}

/** Bulk `addItem` in O(n): same rules; the statement is LIST_FULL_STATEMENT if any item was refused for the cap. */
export function addItems(doc: QuoteListDocV1, items: readonly QuoteListItem[]): AddItemsResult {
  const seen = new Set(doc.items.map((it) => it.figi));
  const next: QuoteListItem[] = [...doc.items];
  let full = false;
  let added = 0;
  for (const item of items) {
    if (!isFigi(item.figi) || seen.has(item.figi)) continue;
    if (next.length >= MAX_LIST_ITEMS) {
      full = true;
      continue;
    }
    seen.add(item.figi);
    next.push({ figi: item.figi, symbol: item.symbol.trim() !== "" ? item.symbol.trim() : item.figi });
    added += 1;
  }
  const out: QuoteListDocV1 = added > 0 ? { ...doc, items: next } : doc;
  return full ? { doc: out, added, statement: LIST_FULL_STATEMENT } : { doc: out, added };
}

/** Removes the item with `figi`; returns `doc` itself when absent. */
export function removeItem(doc: QuoteListDocV1, figi: string): QuoteListDocV1 {
  const idx = doc.items.findIndex((it) => it.figi === figi);
  if (idx < 0) return doc;
  return { ...doc, items: [...doc.items.slice(0, idx), ...doc.items.slice(idx + 1)] };
}

/**
 * Refreshes the display label of `figi` from quote metadata. Returns `doc` itself when the item
 * is absent, the symbol is blank or unchanged (so callers can skip a save by identity).
 */
export function refreshSymbol(doc: QuoteListDocV1, figi: string, symbol: string): QuoteListDocV1 {
  const label = symbol.trim();
  if (label === "") return doc;
  const idx = doc.items.findIndex((it) => it.figi === figi);
  const current = doc.items[idx];
  if (current === undefined || current.symbol === label) return doc;
  const items = doc.items.slice();
  items[idx] = { figi, symbol: label };
  return { ...doc, items };
}
