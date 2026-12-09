// Quote-list export and import (SPEC-0008 §4.5.1 "Export and import"). Pure: no DOM.
import type { QuoteListDocV1 } from "../../../../registry/contracts";
import { cleanColumnKeys } from "./columns";
import { FIGI_RE, MAX_LIST_ITEMS, type QuoteListItem } from "./items";
import { freeName, normalizeName } from "./names";
import { TOKEN_RE, tokenize } from "./paste";

export const EXPORT_KIND = "sentinel-quote-list";
export const MAX_IMPORT_LISTS = 100;
export const IMPORT_LIST_NAME = "IMPORT";
export const MALFORMED_JSON_STATEMENT = "Nothing imported: the JSON is malformed.";
export const UNRECOGNIZED_JSON_STATEMENT = "Nothing imported: this JSON is not a quote list.";
export const TOO_MANY_LISTS_STATEMENT = `Only the first ${MAX_IMPORT_LISTS} lists were imported.`;

export interface QuoteListExportV1 {
  readonly kind: typeof EXPORT_KIND;
  readonly v: 1;
  readonly at: string;
  readonly lists: readonly { readonly name: string; readonly items: readonly QuoteListItem[]; readonly cols: readonly string[] | null }[];
}

/** `{ kind, v: 1, at, lists: [{ name, items, cols }] }` as 2-space JSON; `at` is ISO UTC. */
export function exportJson(lists: readonly QuoteListDocV1[], at: Date): string {
  const doc: QuoteListExportV1 = {
    kind: EXPORT_KIND,
    v: 1,
    at: at.toISOString(),
    lists: lists.map((l) => ({
      name: l.name,
      items: l.items.map((it) => ({ figi: it.figi, symbol: it.symbol })),
      cols: l.cols === null ? null : [...l.cols],
    })),
  };
  return JSON.stringify(doc, null, 2);
}

/**
 * `QM @<NAME> <SYM1> <SYM2> …`, plus `\n# <col keys>` when `cols` is not null. An item whose
 * symbol is not a valid paste token is written as its FIGI so the text re-imports.
 */
export function exportText(list: QuoteListDocV1): string {
  const syms = list.items.map((it) => (TOKEN_RE.test(it.symbol.toUpperCase()) ? it.symbol : it.figi));
  const head = [`QM @${list.name}`, ...syms].join(" ");
  return list.cols === null ? head : `${head}\n# ${list.cols.join(" ")}`;
}

/** One imported list: `items` are canonical and ready; `tokens` still go through `resolvePaste`. */
export interface ImportedList {
  readonly name: string;
  readonly items: QuoteListItem[];
  readonly tokens: string[];
  readonly cols: string[] | null;
}

export interface ImportResult {
  readonly lists: ImportedList[];
  readonly statement?: string;
}

interface RawList {
  readonly name: unknown;
  readonly items: QuoteListItem[];
  readonly tokens: string[];
  readonly cols: string[] | null;
}

/** Longest display label kept for a FIGI item on JSON import. */
export const MAX_LABEL_LENGTH = 64;
// C0/C1 control characters (and DEL): a label carrying one is replaced by the FIGI.
const CONTROL_RE = /[\u0000-\u001f\u007f-\u009f]/;

/**
 * The display label of a JSON-imported FIGI item: any non-empty label of at most 64 characters
 * without control characters (e.g. "BRK B", "BTC/USD"), so an export re-imports unchanged
 * (§4.5.1 round trip); otherwise the FIGI. Labels are display text only, never resolved.
 */
export function importLabel(raw: string, figi: string): string {
  const label = raw.trim();
  return label !== "" && label.length <= MAX_LABEL_LENGTH && !CONTROL_RE.test(label) ? label : figi;
}

/** Splits raw JSON list items into canonical items and paste tokens (paste rules; ≤ 500 together). */
function cleanRawItems(raw: unknown): { items: QuoteListItem[]; tokens: string[] } {
  const items: QuoteListItem[] = [];
  const figis = new Set<string>();
  const loose: string[] = [];
  if (Array.isArray(raw)) {
    for (const el of raw) {
      if (typeof el === "string") {
        loose.push(el);
      } else if (el !== null && typeof el === "object") {
        const o = el as { figi?: unknown; symbol?: unknown };
        const figi = typeof o.figi === "string" ? o.figi.trim().toUpperCase() : "";
        const sym = typeof o.symbol === "string" ? o.symbol.trim() : "";
        if (FIGI_RE.test(figi)) {
          if (!figis.has(figi) && items.length < MAX_LIST_ITEMS) {
            figis.add(figi);
            items.push({ figi, symbol: importLabel(sym, figi) });
          }
        } else if (sym !== "") {
          loose.push(sym);
        }
      }
    }
  }
  const room = MAX_LIST_ITEMS - items.length;
  const tokens = room > 0 ? tokenize(loose.join("\n")).filter((t) => !figis.has(t)).slice(0, room) : [];
  return { items, tokens };
}

function rawFromObject(o: Record<string, unknown>): RawList {
  const { items, tokens } = cleanRawItems(o["items"]);
  return { name: o["name"], items, tokens, cols: cleanColumnKeys(o["cols"]) };
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

/** The JSON forms: the export file, a bare array of strings, or a single list object. */
function parseJsonForm(text: string): { raws: RawList[] } | { statement: string } {
  let data: unknown;
  try {
    data = JSON.parse(text);
  } catch {
    return { statement: MALFORMED_JSON_STATEMENT };
  }
  if (Array.isArray(data)) {
    const strings = data.filter((el): el is string => typeof el === "string");
    if (strings.length !== data.length) return { statement: UNRECOGNIZED_JSON_STATEMENT };
    return { raws: [{ name: IMPORT_LIST_NAME, items: [], tokens: tokenize(strings.join("\n")), cols: null }] };
  }
  if (!isRecord(data)) return { statement: UNRECOGNIZED_JSON_STATEMENT };
  if (data["kind"] === EXPORT_KIND) {
    if (data["v"] !== 1 || !Array.isArray(data["lists"])) return { statement: UNRECOGNIZED_JSON_STATEMENT };
    return { raws: (data["lists"] as unknown[]).filter(isRecord).map(rawFromObject) };
  }
  if ("items" in data && Array.isArray(data["items"])) return { raws: [rawFromObject(data)] };
  return { statement: UNRECOGNIZED_JSON_STATEMENT };
}

const QM_LINE_RE = /^\s*QM\s+@(\S*)(.*)$/i;
const COLS_LINE_RE = /^\s*#(.*)$/;

/**
 * The text form: each `QM @NAME …` line starts a list; each following `#` line sets the columns of
 * the list above it (the last one wins); other non-empty lines continue the current list's
 * tokens; lines before the first `QM @` line are ignored. Returns null when no `QM @` line exists.
 */
function parseTextForm(text: string): RawList[] | null {
  const lines = text.split(/\r\n|\r|\n/);
  if (!lines.some((l) => QM_LINE_RE.test(l))) return null;
  const out: { name: string; parts: string[]; cols: string[] | null }[] = [];
  for (const line of lines) {
    const qm = QM_LINE_RE.exec(line);
    const cur = out[out.length - 1];
    if (qm !== null) {
      out.push({ name: qm[1] ?? "", parts: [qm[2] ?? ""], cols: null });
    } else if (cur === undefined) {
      continue;
    } else {
      const c = COLS_LINE_RE.exec(line);
      if (c !== null) cur.cols = cleanColumnKeys((c[1] ?? "").toLowerCase().split(/[\s,;]+/).filter((k) => k !== ""));
      else cur.parts.push(line);
    }
  }
  return out.map((l) => ({ name: l.name, items: [], tokens: tokenize(l.parts.join("\n")), cols: l.cols }));
}

/**
 * Parses an import paste. Forms, in order: JSON (text starting with `{` or `[`), `QM @NAME` lines,
 * else a loose token list named IMPORT. Cleaning: names follow the name rules (an invalid name
 * becomes IMPORT) and collide into `_n` against `existingNames` and earlier imported lists; items
 * follow the paste rules; unknown column keys are dropped; at most 100 lists are taken. Malformed
 * JSON and blank text import nothing (malformed JSON with a statement).
 */
export function parseImport(text: string, existingNames: ReadonlySet<string>): ImportResult {
  const trimmed = String(text).trim();
  if (trimmed === "") return { lists: [] };

  let raws: RawList[];
  if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
    const parsed = parseJsonForm(trimmed);
    if ("statement" in parsed) return { lists: [], statement: parsed.statement };
    raws = parsed.raws;
  } else {
    const fromText = parseTextForm(trimmed);
    if (fromText !== null) raws = fromText;
    else {
      const tokens = tokenize(trimmed);
      raws = tokens.length > 0 ? [{ name: IMPORT_LIST_NAME, items: [], tokens, cols: null }] : [];
    }
  }

  const cut = raws.length > MAX_IMPORT_LISTS;
  const taken = new Set(existingNames);
  const lists: ImportedList[] = [];
  for (const raw of raws.slice(0, MAX_IMPORT_LISTS)) {
    const n = typeof raw.name === "string" ? normalizeName(raw.name) : null;
    const base = n !== null && n.ok ? n.name : IMPORT_LIST_NAME;
    const name = freeName(base, taken);
    if (name === null) continue;
    taken.add(name);
    lists.push({ name, items: raw.items, tokens: raw.tokens, cols: raw.cols });
  }
  return cut ? { lists, statement: TOO_MANY_LISTS_STATEMENT } : { lists };
}
