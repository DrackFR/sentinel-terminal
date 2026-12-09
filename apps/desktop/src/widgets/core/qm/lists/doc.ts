// Quote-list documents over C4 (SPEC-0008 §4.5.1 "Document"). Pure: no DOM; the caller passes the
// UserStateStore (C4, or its localStorage fallback of §4.1). Shared with GRID / Watchlist (Q9).
import type { QuoteListDocV1, UserStateStore } from "../../../../registry/contracts";
import { getLogger } from "../../../../telemetry/logger";
import { cleanColumnKeys } from "./columns";
import { emptyList, FIGI_RE, MAX_LIST_ITEMS, type QuoteListItem } from "./items";
import { freeName, normalizeName, type NameResult } from "./names";

export const LISTS_NS = "qm.lists";
export const ORDER_KEY = "__order";
export const DEFAULT_LIST_NAME = "MAIN";

const log = getLogger("widgets.core");

/** Validates a stored value; null when it is not a QuoteListDocV1 (bad items/cols are cleaned). */
export function parseListDoc(json: string | undefined, expectedName?: string): QuoteListDocV1 | null {
  if (json === undefined) return null;
  let data: unknown;
  try {
    data = JSON.parse(json);
  } catch {
    return null;
  }
  if (data === null || typeof data !== "object" || Array.isArray(data)) return null;
  const o = data as Record<string, unknown>;
  if (o["v"] !== 1 || typeof o["name"] !== "string") return null;
  const name = expectedName ?? o["name"];
  const items: QuoteListItem[] = [];
  const seen = new Set<string>();
  if (Array.isArray(o["items"])) {
    for (const el of o["items"] as unknown[]) {
      if (el === null || typeof el !== "object") continue;
      const it = el as { figi?: unknown; symbol?: unknown };
      if (typeof it.figi !== "string" || !FIGI_RE.test(it.figi) || seen.has(it.figi)) continue;
      if (items.length >= MAX_LIST_ITEMS) break;
      seen.add(it.figi);
      items.push({ figi: it.figi, symbol: typeof it.symbol === "string" && it.symbol !== "" ? it.symbol : it.figi });
    }
  }
  return { v: 1, name, items, cols: cleanColumnKeys(o["cols"]) };
}

export function serializeListDoc(doc: QuoteListDocV1): string {
  return JSON.stringify({ v: 1, name: doc.name, items: doc.items.map((i) => ({ figi: i.figi, symbol: i.symbol })), cols: doc.cols });
}

export interface ListsStoreOptions {
  /** Seeded on first use instead of an empty `MAIN` (demo mode: the demo list). */
  readonly seed?: QuoteListDocV1;
}

export type RenameResult = { readonly ok: true; readonly name: string } | { readonly ok: false; readonly statement: string };

export interface ListsStore {
  /**
   * List names in display order. When `__order` is absent, unreadable or empty it is rebuilt from
   * the lists that exist (`MAIN`, the seed list's name); only when none exists is `MAIN` (or the seed
   * list) written. An existing readable list is never overwritten.
   */
  names(): Promise<string[]>;
  /** The first list in display order, read without writing anything (null when none exists). */
  peek(): Promise<QuoteListDocV1 | null>;
  /** The stored list, or null when absent or unreadable. */
  load(name: string): Promise<QuoteListDocV1 | null>;
  /** Writes `doc` under `doc.name` and appends the name to `__order` when new. */
  save(doc: QuoteListDocV1): Promise<void>;
  /** Creates an empty list under the first free name for `raw` (name rules + `_n`). */
  create(raw: string): Promise<{ readonly ok: true; readonly doc: QuoteListDocV1 } | { readonly ok: false; readonly statement: string }>;
  /** Renames `from` to the first free name for `raw`, keeping its place in the order. */
  rename(from: string, raw: string): Promise<RenameResult>;
  /** Deletes the list; the last list deleted re-seeds an empty `MAIN` (unless a readable `MAIN` exists). */
  delete(name: string): Promise<void>;
  /** Persists a display order (unknown names dropped, missing names appended). */
  reorder(names: readonly string[]): Promise<string[]>;
}

/** A ListsStore over C4 namespace `qm.lists`. */
export function createListsStore(store: UserStateStore, options: ListsStoreOptions = {}): ListsStore {
  const readOrder = async (): Promise<string[] | null> => {
    const raw = await store.get(LISTS_NS, ORDER_KEY);
    if (raw === undefined) return null;
    try {
      const data: unknown = JSON.parse(raw);
      if (!Array.isArray(data)) return null;
      const out: string[] = [];
      for (const n of data) if (typeof n === "string" && n !== ORDER_KEY && !out.includes(n)) out.push(n);
      return out;
    } catch {
      log.warn("qm.lists order unreadable", { key: ORDER_KEY });
      return null;
    }
  };
  const writeOrder = (names: readonly string[]): Promise<void> => store.put(LISTS_NS, ORDER_KEY, JSON.stringify(names));

  const exists = async (name: string): Promise<boolean> => parseListDoc(await store.get(LISTS_NS, name), name) !== null;

  /**
   * The display order: `__order` when readable and non-empty (`stored`), else the lists that exist
   * among the names this store can know without a key listing (`MAIN`, the seed list's name).
   */
  const current = async (): Promise<{ names: string[]; stored: boolean }> => {
    const order = await readOrder();
    if (order !== null && order.length > 0) return { names: order, stored: true };
    const found: string[] = [];
    for (const n of new Set([DEFAULT_LIST_NAME, ...(options.seed !== undefined ? [options.seed.name] : [])])) {
      if (await exists(n)) found.push(n);
    }
    if (found.length > 0) log.warn("qm.lists order rebuilt", { key: ORDER_KEY });
    return { names: found, stored: false };
  };

  const seed = async (): Promise<string[]> => {
    const doc = options.seed ?? emptyList(DEFAULT_LIST_NAME);
    await store.put(LISTS_NS, doc.name, serializeListDoc(doc));
    await writeOrder([doc.name]);
    return [doc.name];
  };

  const names = async (): Promise<string[]> => {
    const c = await current();
    if (c.stored) return c.names;
    if (c.names.length === 0) return seed();
    await writeOrder(c.names);
    return c.names;
  };

  const save = async (doc: QuoteListDocV1): Promise<void> => {
    await store.put(LISTS_NS, doc.name, serializeListDoc(doc));
    const c = await current();
    if (!c.stored || !c.names.includes(doc.name)) await writeOrder(c.names.includes(doc.name) ? c.names : [...c.names, doc.name]);
  };

  const pickName = async (raw: string, except?: string): Promise<NameResult | { ok: false; statement: string }> => {
    const n = normalizeName(raw);
    if (!n.ok) return n;
    const taken = new Set(await names());
    if (except !== undefined) taken.delete(except);
    const name = freeName(n.name, taken);
    return name === null ? { ok: false, statement: "No free name left for this list." } : { ok: true, name };
  };

  return {
    names,
    async peek() {
      const first = (await current()).names[0];
      return first === undefined ? null : parseListDoc(await store.get(LISTS_NS, first), first);
    },
    async load(name) {
      return parseListDoc(await store.get(LISTS_NS, name), name);
    },
    save,
    async create(raw) {
      const picked = await pickName(raw);
      if (!picked.ok) return picked;
      const doc = emptyList(picked.name);
      await save(doc);
      return { ok: true, doc };
    },
    async rename(from, raw) {
      const picked = await pickName(raw, from);
      if (!picked.ok) return picked;
      if (picked.name === from) return { ok: true, name: from };
      const doc = parseListDoc(await store.get(LISTS_NS, from), picked.name) ?? emptyList(picked.name);
      await store.put(LISTS_NS, picked.name, serializeListDoc(doc));
      const order = await names();
      await writeOrder(order.includes(from) ? order.map((n) => (n === from ? picked.name : n)) : [...order, picked.name]);
      await store.delete(LISTS_NS, from);
      return { ok: true, name: picked.name };
    },
    async delete(name) {
      const before = (await current()).names;
      await store.delete(LISTS_NS, name);
      const order = before.filter((n) => n !== name);
      if (order.length === 0) {
        if (!(await exists(DEFAULT_LIST_NAME))) await store.put(LISTS_NS, DEFAULT_LIST_NAME, serializeListDoc(emptyList(DEFAULT_LIST_NAME)));
        await writeOrder([DEFAULT_LIST_NAME]);
      } else {
        await writeOrder(order);
      }
    },
    async reorder(next) {
      const current = await names();
      const out = next.filter((n, i) => current.includes(n) && next.indexOf(n) === i);
      for (const n of current) if (!out.includes(n)) out.push(n);
      await writeOrder(out);
      return out;
    },
  };
}
