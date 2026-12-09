// Drawing persistence (SPEC-0008 §4.4 "Persistence"). Pure except for the injected C4 store.
// Namespace `chart.drawings`, key `<FIGI>|<scope>|<mode>`, value DrawingsDocV1, 64 KB per key.
import type { UserStateStore } from "../../../../registry/contracts";
import { getLogger } from "../../../../telemetry/logger";
import type { PriceAdjustmentMode, ScopeClass } from "../core/types";
import { isDrawingKind, isValidPointCount } from "./model";
import type { Drawing, DrawingStyle, DrawingsDocV1, Point } from "./types";

export const DRAWINGS_NS = "chart.drawings";
export const DRAWINGS_MAX_BYTES = 64 * 1024;
export const DRAWINGS_SAVE_DEBOUNCE_MS = 500;
/** Colours are token names (e.g. "series-1"), never colour values. */
export const COLOR_TOKEN_RE = /^[a-z][a-z0-9-]*$/;

const MODES: readonly PriceAdjustmentMode[] = ["Raw", "SplitAdjusted", "TotalReturn"];
const log = getLogger("widgets.core");

export function drawingsKey(figi: string, scope: ScopeClass, mode: PriceAdjustmentMode): string {
  return `${figi}|${scope}|${mode}`;
}

export function emptyDrawingsDoc(figi: string, scope: ScopeClass, mode: PriceAdjustmentMode): DrawingsDocV1 {
  return { v: 1, figi, scope, mode, items: [] };
}

// ---------------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------------

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function readStyle(v: unknown): DrawingStyle | null {
  if (!isRecord(v)) return null;
  const { color, width, dash } = v;
  if (typeof color !== "string" || !COLOR_TOKEN_RE.test(color)) return null;
  if (width !== 1 && width !== 2 && width !== 3) return null;
  if (dash !== "solid" && dash !== "dash" && dash !== "dot") return null;
  return { color, width, dash };
}

function readPoint(v: unknown): Point | null {
  if (!isRecord(v)) return null;
  const { t, p } = v;
  if (typeof t !== "number" || typeof p !== "number" || !Number.isFinite(t) || !Number.isFinite(p)) return null;
  return { t, p };
}

/** Validates one item; returns a clean copy (unknown members dropped) or null when invalid. */
export function readDrawing(v: unknown): Drawing | null {
  if (!isRecord(v)) return null;
  const { id, kind, points, style, text, locked, hidden } = v;
  if (typeof id !== "string" || id.length === 0) return null;
  if (!isDrawingKind(kind)) return null;
  if (!Array.isArray(points) || !isValidPointCount(kind, points.length)) return null;
  const pts: Point[] = [];
  for (const raw of points) {
    const pt = readPoint(raw);
    if (pt === null) return null;
    pts.push(pt);
  }
  const st = readStyle(style);
  if (st === null) return null;
  if (text !== undefined && typeof text !== "string") return null;
  if (locked !== undefined && typeof locked !== "boolean") return null;
  if (hidden !== undefined && typeof hidden !== "boolean") return null;
  const base = { id, kind, points: pts, style: st, locked: locked ?? false, hidden: hidden ?? false };
  return text === undefined ? base : { ...base, text };
}

/** Fixed member order of a stored item. */
function itemJson(d: Drawing): string {
  const out: Record<string, unknown> = {
    id: d.id,
    kind: d.kind,
    points: d.points.map((pt) => ({ t: pt.t, p: pt.p })),
    style: { color: d.style.color, width: d.style.width, dash: d.style.dash },
  };
  if (d.text !== undefined) out["text"] = d.text;
  out["locked"] = d.locked;
  out["hidden"] = d.hidden;
  return JSON.stringify(out);
}

function utf8Length(s: string): number {
  let n = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length) {
      const next = s.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        n += 4;
        i++;
      } else n += 3;
    } else n += 3;
  }
  return n;
}

// ---------------------------------------------------------------------------------------------
// Serialize / parse
// ---------------------------------------------------------------------------------------------

export interface SerializeResult {
  /** The stored JSON (UTF-8 size <= 64 KB). */
  readonly json: string;
  /** Items written. */
  readonly saved: number;
  /** Oldest items rejected by the 64 KB cap (their ids, oldest first). */
  readonly rejectedIds: readonly string[];
  /** Invalid items dropped (bad colour token, kind, point count or coordinate). */
  readonly invalid: number;
  /** Statement for the user when something was not saved, else null. */
  readonly statement: string | null;
}

export function capStatement(rejected: number): string {
  const what = rejected === 1 ? "The oldest drawing was" : `The ${rejected} oldest drawings were`;
  return `Drawings exceed 64 KB for this security. ${what} not saved.`;
}

/**
 * Serializes a document. Invalid items are dropped; when the result exceeds 64 KB (UTF-8),
 * the oldest items (front of `items`) are rejected until it fits, and a statement is returned.
 */
export function serializeDrawings(doc: DrawingsDocV1): SerializeResult {
  const head = `{"v":1,"figi":${JSON.stringify(doc.figi)},"scope":${JSON.stringify(doc.scope)},"mode":${JSON.stringify(doc.mode)},"items":[`;
  const tail = "]}";
  const parts: string[] = [];
  const ids: string[] = [];
  let invalid = 0;
  for (const d of doc.items) {
    const clean = readDrawing(d);
    if (clean === null) {
      invalid++;
      continue;
    }
    parts.push(itemJson(clean));
    ids.push(clean.id);
  }
  const sizes = parts.map(utf8Length);
  let total = utf8Length(head) + utf8Length(tail) + sizes.reduce((a, b) => a + b, 0) + Math.max(0, parts.length - 1);
  let start = 0;
  while (total > DRAWINGS_MAX_BYTES && start < parts.length) {
    total -= (sizes[start] as number) + (parts.length - start > 1 ? 1 : 0);
    start++;
  }
  const rejectedIds = ids.slice(0, start);
  const json = head + parts.slice(start).join(",") + tail;
  let statement: string | null = null;
  if (rejectedIds.length > 0) statement = capStatement(rejectedIds.length);
  else if (invalid > 0) statement = invalidStatement(invalid);
  return { json, saved: parts.length - start, rejectedIds, invalid, statement };
}

function invalidStatement(n: number): string {
  return n === 1 ? "1 invalid drawing was dropped." : `${n} invalid drawings were dropped.`;
}

export interface ParseExpect {
  readonly figi: string;
  readonly scope: ScopeClass;
  readonly mode: PriceAdjustmentMode;
}

export interface ParseResult {
  /** The document, or null when the JSON or its header is invalid (or does not match `expect`). */
  readonly doc: DrawingsDocV1 | null;
  /** Items dropped as invalid (bad colour token, kind, point count, coordinate, duplicate id). */
  readonly dropped: number;
  readonly statement: string | null;
}

export function parseDrawings(json: string, expect?: ParseExpect): ParseResult {
  let raw: unknown;
  try {
    raw = JSON.parse(json);
  } catch {
    return { doc: null, dropped: 0, statement: "Saved drawings could not be read." };
  }
  if (!isRecord(raw) || raw["v"] !== 1) {
    return { doc: null, dropped: 0, statement: "Saved drawings could not be read." };
  }
  const { figi, scope, mode, items } = raw;
  if (
    typeof figi !== "string" ||
    (scope !== "D" && scope !== "I") ||
    typeof mode !== "string" ||
    !(MODES as readonly string[]).includes(mode) ||
    !Array.isArray(items)
  ) {
    return { doc: null, dropped: 0, statement: "Saved drawings could not be read." };
  }
  if (expect !== undefined && (expect.figi !== figi || expect.scope !== scope || expect.mode !== mode)) {
    return { doc: null, dropped: 0, statement: "Saved drawings belong to another security or scope." };
  }
  const out: Drawing[] = [];
  const seen = new Set<string>();
  let dropped = 0;
  for (const it of items) {
    const d = readDrawing(it);
    if (d === null || seen.has(d.id)) {
      dropped++;
      continue;
    }
    seen.add(d.id);
    out.push(d);
  }
  return {
    doc: { v: 1, figi, scope, mode: mode as PriceAdjustmentMode, items: out },
    dropped,
    statement: dropped > 0 ? invalidStatement(dropped) : null,
  };
}

// ---------------------------------------------------------------------------------------------
// Debounced saver over C4
// ---------------------------------------------------------------------------------------------

export interface DrawingSaverOptions {
  /** Default 500 ms after the last change. */
  readonly debounceMs?: number;
  /** Receives user-facing statements (64 KB cap, invalid items dropped on load). */
  readonly onStatement?: (statement: string, rejectedIds: readonly string[]) => void;
}

export interface DrawingSaver {
  /** Records a change; the document is written 500 ms after the last change. */
  schedule(doc: DrawingsDocV1): void;
  /** Writes every pending document now (unmount, scope or security change). */
  flush(): Promise<void>;
  /** Loads a scope's set: the pending unsaved document when one exists, else the stored one,
   * else an empty document. Never rejects. */
  load(figi: string, scope: ScopeClass, mode: PriceAdjustmentMode): Promise<DrawingsDocV1>;
  /** True while a write is pending. */
  pending(): boolean;
  /** Drops pending writes and stops the timer. */
  cancel(): void;
}

/** An empty document deletes the key; otherwise the serialized JSON is put. */
export function createDrawingSaver(store: UserStateStore, opts: DrawingSaverOptions = {}): DrawingSaver {
  const delay = opts.debounceMs ?? DRAWINGS_SAVE_DEBOUNCE_MS;
  const queued = new Map<string, DrawingsDocV1>();
  let timer: ReturnType<typeof setTimeout> | null = null;

  const stopTimer = (): void => {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  };

  const write = async (key: string, doc: DrawingsDocV1): Promise<void> => {
    try {
      if (doc.items.length === 0) {
        await store.delete(DRAWINGS_NS, key);
        return;
      }
      const res = serializeDrawings(doc);
      if (res.statement !== null) opts.onStatement?.(res.statement, res.rejectedIds);
      await store.put(DRAWINGS_NS, key, res.json);
    } catch {
      log.warn("drawings save failed", { key });
    }
  };

  const flush = async (): Promise<void> => {
    stopTimer();
    if (queued.size === 0) return;
    const batch = [...queued.entries()];
    queued.clear();
    await Promise.all(batch.map(([key, doc]) => write(key, doc)));
  };

  return {
    schedule(doc: DrawingsDocV1): void {
      queued.set(drawingsKey(doc.figi, doc.scope, doc.mode), doc);
      stopTimer();
      timer = setTimeout(() => {
        timer = null;
        void flush();
      }, delay);
    },
    flush,
    async load(figi: string, scope: ScopeClass, mode: PriceAdjustmentMode): Promise<DrawingsDocV1> {
      const key = drawingsKey(figi, scope, mode);
      const pendingDoc = queued.get(key);
      if (pendingDoc !== undefined) return pendingDoc;
      let json: string | undefined;
      try {
        json = await store.get(DRAWINGS_NS, key);
      } catch {
        log.warn("drawings load failed", { key });
        return emptyDrawingsDoc(figi, scope, mode);
      }
      if (json === undefined) return emptyDrawingsDoc(figi, scope, mode);
      const res = parseDrawings(json, { figi, scope, mode });
      if (res.statement !== null) opts.onStatement?.(res.statement, []);
      return res.doc ?? emptyDrawingsDoc(figi, scope, mode);
    },
    pending: () => queued.size > 0,
    cancel(): void {
      stopTimer();
      queued.clear();
    },
  };
}
