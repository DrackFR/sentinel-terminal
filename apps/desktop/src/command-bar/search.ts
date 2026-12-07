// Fuzzy command / symbol search with semantic keywords and asset-class
// contextual discovery (Noda-style): `AAPL EQ` prioritizes equity-applicable
// commands and hides FX / macro-only ones.
import {
  type AssetClass,
  COMMANDS,
  type CommandSpec,
  resolveCommand,
  toAssetClass,
} from "./catalog";
import { commandPosition } from "./parser";
import { MOCK_SYMBOLS, type MockSymbol } from "./symbols";

export type Suggestion =
  | { kind: "command"; command: CommandSpec; score: number; matchedOn: "code" | "alias" | "keyword" | "title" | "context" }
  | { kind: "symbol"; symbol: MockSymbol; score: number };

export interface SearchContext {
  /** Typed symbol (first token) when the user is composing `<SYMBOL> ...`. */
  symbol?: string;
  assetClass?: AssetClass;
  /** Text typed for the command segment. */
  commandQuery: string;
  /** True while the user is still typing the first token. */
  firstToken: boolean;
  segment: Segment;
}

interface Indexed {
  command: CommandSpec;
  code: string;
  aliases: string[];
  keywords: string[];
  title: string;
  titleWords: string[];
}

const INDEX: Indexed[] = COMMANDS.map((command) => ({
  command,
  code: command.code.toLowerCase(),
  aliases: command.aliases.map((a) => a.toLowerCase()),
  keywords: command.keywords.map((k) => k.toLowerCase()),
  title: command.title.toLowerCase(),
  titleWords: command.title.toLowerCase().split(/\s+/),
}));

const SYMBOL_INDEX = MOCK_SYMBOLS.map((s) => ({ s, sym: s.symbol.toLowerCase(), name: s.name.toLowerCase() }));

/** Score of `query` against `text` (0 = no match, 1000 = exact). */
export function fuzzyScore(query: string, text: string): number {
  if (query === text) {
    return 1000;
  }
  if (text.startsWith(query)) {
    return 800 - Math.min(text.length - query.length, 100);
  }
  const at = text.indexOf(query);
  if (at >= 0) {
    return (text.charAt(at - 1) === " " ? 600 : 500) - Math.min(at, 100);
  }
  // Subsequence match: chars appear in order; penalize gaps.
  let ti = 0;
  let gaps = 0;
  let last = -1;
  for (let qi = 0; qi < query.length; qi += 1) {
    const found = text.indexOf(query.charAt(qi), ti);
    if (found < 0) {
      return 0;
    }
    if (last >= 0) {
      gaps += found - last - 1;
    }
    last = found;
    ti = found + 1;
  }
  return Math.max(1, 300 - gaps * 10 - (text.length - query.length));
}

function scoreCommand(q: string, e: Indexed): { score: number; on: "code" | "alias" | "keyword" | "title" } {
  let best = fuzzyScore(q, e.code);
  let on: "code" | "alias" | "keyword" | "title" = "code";
  for (const alias of e.aliases) {
    const s = fuzzyScore(q, alias) * 0.95;
    if (s > best) {
      best = s;
      on = "alias";
    }
  }
  for (const kw of e.keywords) {
    // Keywords only count as whole-word or prefix hits to keep noise low.
    const s = (kw === q ? 1000 : kw.startsWith(q) ? 800 - (kw.length - q.length) : 0) * 0.7;
    if (s > best) {
      best = s;
      on = "keyword";
    }
  }
  if (q.length >= 2) {
    const s = fuzzyScore(q, e.title) * 0.6;
    if (s > best) {
      best = s;
      on = "title";
    }
  }
  return { score: best, on };
}

/** Grammar segment the cursor is in; catalog completion only applies to `command`. */
export type Segment = "command" | "modifier" | "freeform";

/**
 * Derives the search context from raw input text. The segment comes from the
 * parser's own command position (`commandPosition`), so completion can never
 * re-read a token the parser already committed (spec 4.2).
 */
export function analyzeInput(input: string): SearchContext {
  const trimmedStart = input.replace(/^[ \t\n\f\r]+/, "");
  if (/^[?/.]/.test(trimmedStart)) {
    // Copilot text and `.CMD` arguments are free-form: never complete from the catalog.
    return { commandQuery: "", firstToken: false, segment: "freeform" };
  }
  const endsWithSpace = /[ \t\n\f\r]$/.test(trimmedStart);
  const tokens = trimmedStart.split(/[ \t\n\f\r]+/).filter((t) => t !== "");
  if (tokens.length === 0) {
    return { commandQuery: "", firstToken: true, segment: "command" };
  }
  const first = tokens[0] as string;
  const pos = commandPosition(tokens);
  // Parser precedence: once the parser has committed a command (a resolved code or alias
  // with anything after it), the rest of the line is its modifier. No catalog completion:
  // `BTC PERP ` is the committed HYPE alias, `BTC PERP hyp` is HYPE with modifier HYP,
  // `MOST ` / `GIP5 ` are committed too (Tech Lead ruling, correction round 3).
  if (pos.index >= 0 && (pos.index < tokens.length - 1 || endsWithSpace)) {
    const ctx: SearchContext = { commandQuery: "", firstToken: false, segment: "modifier" };
    if (pos.index > 0) {
      ctx.symbol = first.toUpperCase();
    }
    return ctx;
  }
  if (tokens.length === 1 && !endsWithSpace) {
    return { commandQuery: first.toLowerCase(), firstToken: true, segment: "command" };
  }
  const rest = tokens.slice(1);
  const typing = endsWithSpace ? "" : (rest[rest.length - 1] ?? "").toLowerCase();
  const committed = endsWithSpace ? rest : rest.slice(0, -1);
  if (pos.unrecognizedIndex >= 1 && committed.slice(pos.unrecognizedIndex - 1).some((t) => resolveCommand(t) !== undefined)) {
    // The parser stops at an earlier bad token, yet a command was already typed after it:
    // never append a second command.
    return { commandQuery: "", firstToken: false, segment: "modifier", symbol: first.toUpperCase() };
  }
  // The command is still being typed (or not typed yet). Class context follows the parser:
  // a class token is a class once a command follows it, which the completion supplies.
  let assetClass: AssetClass | undefined = pos.assetClass;
  const lastCommitted = committed[committed.length - 1];
  if (assetClass === undefined && pos.index < 0 && lastCommitted !== undefined) {
    assetClass = toAssetClass(lastCommitted);
  }
  let commandQuery = typing;
  // A trailing pure class token (e.g. `AAPL EQ`) is context, not a command query.
  const trailingClass = typing === "" ? undefined : toAssetClass(typing);
  if (trailingClass !== undefined && resolveCommand(typing) === undefined) {
    assetClass = trailingClass;
    commandQuery = "";
  }
  const ctx: SearchContext = { commandQuery, firstToken: false, segment: "command", symbol: first.toUpperCase() };
  if (assetClass !== undefined) {
    ctx.assetClass = assetClass;
  }
  return ctx;
}

function applicable(cmd: CommandSpec, ctx: SearchContext): boolean {
  if (ctx.symbol === undefined) {
    return true;
  }
  if (cmd.scope === "global") {
    return false;
  }
  return ctx.assetClass === undefined || cmd.assetClasses.includes(ctx.assetClass);
}

/**
 * Ranked suggestions for the current input. Hot path: runs on every keystroke
 * over 82 commands + 1,000 mock symbols (budget p95 < 8 ms).
 */
export function suggest(input: string, limit = 12): Suggestion[] {
  const ctx = analyzeInput(input);
  const q = ctx.commandQuery;
  const out: Suggestion[] = [];

  if (ctx.segment !== "command") {
    return out;
  }

  for (const e of INDEX) {
    if (!applicable(e.command, ctx)) {
      continue;
    }
    if (q === "") {
      if (ctx.symbol !== undefined) {
        // Contextual discovery: narrower (more specific) widgets rank first.
        const specificity = 1000 - e.command.assetClasses.length * 50 - e.command.domainIndex;
        out.push({ kind: "command", command: e.command, score: specificity, matchedOn: "context" });
      }
      continue;
    }
    const { score, on } = scoreCommand(q, e);
    if (score > 0) {
      // Tie-break toward asset-class specific commands when a class is set.
      const bonus = ctx.assetClass !== undefined ? 20 - e.command.assetClasses.length : 0;
      out.push({ kind: "command", command: e.command, score: score + bonus, matchedOn: on });
    }
  }

  if (ctx.firstToken && q !== "") {
    for (const entry of SYMBOL_INDEX) {
      const s = Math.max(fuzzyScore(q, entry.sym), q.length >= 3 ? fuzzyScore(q, entry.name) * 0.5 : 0);
      if (s > 0) {
        // Commands and symbols share one ranking; exact command codes beat fuzzy symbols.
        out.push({ kind: "symbol", symbol: entry.s, score: s * 0.9 });
      }
    }
  }

  out.sort((a, b) => b.score - a.score);
  return out.length > limit ? out.slice(0, limit) : out;
}
