// Paste rules for the add-security input (SPEC-0008 §4.5.1 "Paste"). Pure: no DOM.
import type { ResolveIdentityFn } from "../../../../registry/contracts";
import { isFigi, type QuoteListItem } from "./items";

export type { ResolveIdentityFn };

export const MAX_PASTE_TOKENS = 500;
/** A token after upper-casing; anything else (e.g. `<SCRIPT>`) is dropped. */
export const TOKEN_RE = /^[A-Z0-9^][A-Z0-9^=.&_-]{0,31}$/;
export const HEADER_WORDS: ReadonlySet<string> = new Set(["TICKER", "SYMBOL", "NAME", "FIGI"]);
const SPLIT_RE = /[\s,;"]+/;
/** Identity lookups in flight at once while resolving a paste. */
const RESOLVE_CONCURRENCY = 8;
/**
 * Exchange tokens a ticker may be followed by (`PETR4 B3`, `AAPL US`): the exchanges the v0.1 host
 * routes (SPEC-0026 §0.5.4). The pair becomes one `TICKER EXCHANGE` token, resolved with that exchange.
 */
export const EXCHANGE_TOKENS: ReadonlySet<string> = new Set(["B3", "BZ", "BVMF", "US", "XNYS", "XNAS", "ARCX"]);

/**
 * Splits on whitespace, `,`, `;`, `"` and newlines; upper-cases; drops the header words and
 * tokens failing TOKEN_RE; joins a ticker and the exchange token right after it (`PETR4 B3`);
 * dedupes keeping first occurrence; keeps at most 500 accepted tokens.
 */
export function tokenize(text: string): string[] {
  const words: string[] = [];
  for (const raw of String(text).split(SPLIT_RE)) {
    if (raw === "") continue;
    const token = raw.toUpperCase();
    if (HEADER_WORDS.has(token) || !TOKEN_RE.test(token)) continue;
    const prev = words[words.length - 1];
    if (EXCHANGE_TOKENS.has(token) && prev !== undefined && !prev.includes(" ") && !EXCHANGE_TOKENS.has(prev) && !isFigi(prev)) {
      words[words.length - 1] = `${prev} ${token}`;
    } else words.push(token);
  }
  const out: string[] = [];
  const seen = new Set<string>();
  for (const token of words) {
    if (seen.has(token)) continue;
    seen.add(token);
    out.push(token);
    if (out.length >= MAX_PASTE_TOKENS) break;
  }
  return out;
}

export interface PasteResolution {
  /** Resolved items in token order, deduplicated by FIGI. */
  readonly items: QuoteListItem[];
  /** Tokens that could not be resolved, in token order. */
  readonly notFound: string[];
  /** "Not found: X, Y" when `notFound` is non-empty, else null. */
  readonly statement: string | null;
}

export function notFoundStatement(tokens: readonly string[]): string | null {
  return tokens.length > 0 ? `Not found: ${tokens.join(", ")}` : null;
}

/**
 * FIGI tokens become items directly (symbol = the FIGI until quote metadata refreshes it). Other
 * tokens go through `resolve({ symbol })`; a rejection, `undefined` or a non-canonical FIGI counts
 * as not found. Without `resolve`, every non-FIGI token is not found.
 */
export async function resolvePaste(tokens: readonly string[], resolve?: ResolveIdentityFn): Promise<PasteResolution> {
  const slots: (QuoteListItem | null)[] = new Array<QuoteListItem | null>(tokens.length).fill(null);
  const pending: number[] = [];
  tokens.forEach((token, i) => {
    if (isFigi(token)) slots[i] = { figi: token, symbol: token };
    else if (resolve !== undefined) pending.push(i);
  });

  if (resolve !== undefined && pending.length > 0) {
    let next = 0;
    const worker = async (): Promise<void> => {
      while (next < pending.length) {
        const i = pending[next] as number;
        next += 1;
        const token = tokens[i] as string;
        // `TICKER EXCHANGE` (tokenize) is resolved with its exchange; a bare ticker without one.
        const [symbol = token, exchange] = token.split(" ");
        try {
          const id = await resolve(exchange === undefined ? { symbol } : { symbol, exchange });
          if (id !== undefined && isFigi(id.figi)) {
            const label = typeof id.symbolDisplay === "string" && id.symbolDisplay.trim() !== "" ? id.symbolDisplay.trim() : token;
            slots[i] = { figi: id.figi, symbol: label };
          }
        } catch {
          // An identity failure is reported as "Not found" for that token.
        }
      }
    };
    await Promise.all(Array.from({ length: Math.min(RESOLVE_CONCURRENCY, pending.length) }, () => worker()));
  }

  const items: QuoteListItem[] = [];
  const notFound: string[] = [];
  const seen = new Set<string>();
  tokens.forEach((token, i) => {
    const item = slots[i];
    if (item === null || item === undefined) {
      notFound.push(token);
    } else if (!seen.has(item.figi)) {
      seen.add(item.figi);
      items.push(item);
    }
  });
  return { items, notFound, statement: notFoundStatement(notFound) };
}
