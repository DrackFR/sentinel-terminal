// Fuzzy command / symbol search with semantic keywords and asset-class
// contextual discovery (Noda-style): `AAPL EQ` prioritizes equity-applicable
// commands and hides FX / macro-only ones. The command ranking is the tiered
// SPEC-0020 A1 ranking (folded text, typo and subsequence tiers, recency).
// PersonalBB P-23 (semantics)
import {
  type AssetClass,
  COMMANDS,
  type CommandSpec,
  resolveCommand,
  toAssetClass,
} from "./catalog";
import { commandPosition, parseCommandInput } from "./parser";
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

// --- A1 ranking (P-23) -------------------------------------------------------

/** NFD, strip U+0300–U+036F, lower-case ("Índice" -> "indice"). */
export function fold(s: string): string {
  return s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
}

const SEPARATOR = /[\s\-._/:]/;

/**
 * Letters of q in order inside cand (both folded); null when absent or q is longer than cand.
 * Per letter: +1; +8 at index 0, else +6 after a separator; +5 when adjacent to the previous
 * letter, else -0.5 x min(3, gap). Minus 0.05 x cand.length at the end.
 */
export function subseqScore(q: string, cand: string): number | null {
  if (q.length === 0 || q.length > cand.length) return null;
  let score = 0;
  let from = 0;
  let last = -1;
  for (let i = 0; i < q.length; i += 1) {
    const at = cand.indexOf(q.charAt(i), from);
    if (at < 0) return null;
    score += 1;
    if (at === 0) score += 8;
    else if (SEPARATOR.test(cand.charAt(at - 1))) score += 6;
    if (last >= 0) {
      if (at === last + 1) score += 5;
      else score -= 0.5 * Math.min(3, at - last - 1);
    }
    last = at;
    from = at + 1;
  }
  return score - 0.05 * cand.length;
}

/** Two different words that differ by exactly one insertion, deletion, substitution or adjacent swap. */
export function oneTypo(a: string, b: string): boolean {
  if (a === b) return false;
  const la = a.length;
  const lb = b.length;
  if (Math.abs(la - lb) > 1) return false;
  if (la === lb) {
    const diff: number[] = [];
    for (let i = 0; i < la; i += 1) {
      if (a.charAt(i) !== b.charAt(i)) {
        diff.push(i);
        if (diff.length > 2) return false;
      }
    }
    if (diff.length === 1) return true;
    const [i, j] = diff as [number, number];
    return j === i + 1 && a.charAt(i) === b.charAt(j) && a.charAt(j) === b.charAt(i);
  }
  const [long, short] = la > lb ? [a, b] : [b, a];
  let i = 0;
  while (i < short.length && long.charAt(i) === short.charAt(i)) i += 1;
  return long.slice(i + 1) === short.slice(i);
}

export type MatchTier = "exact" | "prefix" | "alias" | "keyword" | "word" | "title" | "typo" | "letters" | "title-letters";
export interface RankedCommand {
  readonly command: CommandSpec;
  readonly score: number;
  readonly tier: MatchTier;
}
export interface RankOptions {
  /** Default 12. */
  limit?: number;
  /** 0..1, clamped; bonus = 24 x value. */
  recency?: (code: string) => number;
  filter?: (c: CommandSpec) => boolean;
}

interface Folded {
  readonly command: CommandSpec;
  readonly code: string;
  readonly aliases: readonly string[];
  readonly keywords: readonly string[];
  readonly title: string;
  readonly words: readonly string[];
}

function foldCommand(command: CommandSpec): Folded {
  const title = fold(command.title);
  return {
    command,
    code: fold(command.code),
    aliases: command.aliases.map(fold),
    keywords: command.keywords.map(fold),
    title,
    words: title.split(/[^a-z0-9]+/).filter((w) => w !== ""),
  };
}

/** Index keys are folded once at module load. */
const FOLDED: readonly Folded[] = COMMANDS.map(foldCommand);
const foldedCache = new WeakMap<readonly CommandSpec[], readonly Folded[]>([[COMMANDS, FOLDED]]);

function foldedOf(commands: readonly CommandSpec[]): readonly Folded[] {
  let f = foldedCache.get(commands);
  if (f === undefined) {
    f = commands.map(foldCommand);
    foldedCache.set(commands, f);
  }
  return f;
}

function tierOf(q: string, e: Folded): { tier: MatchTier; score: number } | undefined {
  const n = q.length;
  if (e.code === q) return { tier: "exact", score: 1000 };
  if (e.code.startsWith(q)) return { tier: "prefix", score: 900 - 2 * (e.code.length - n) };
  if (e.aliases.includes(q)) return { tier: "alias", score: 850 };
  const aliasPrefix = e.aliases.filter((a) => a.startsWith(q));
  if (aliasPrefix.length > 0) return { tier: "alias", score: 700 - (Math.min(...aliasPrefix.map((a) => a.length)) - n) };
  if (n >= 2 && e.keywords.includes(q)) return { tier: "keyword", score: 660 };
  if (n >= 3) {
    const kwPrefix = e.keywords.filter((k) => k.startsWith(q));
    if (kwPrefix.length > 0) return { tier: "keyword", score: 640 - (Math.min(...kwPrefix.map((k) => k.length)) - n) };
    const wi = e.words.findIndex((w) => w.startsWith(q));
    if (wi >= 0) return { tier: "word", score: 600 - 4 * wi - 0.1 * e.title.length };
    const ti = e.title.indexOf(q);
    if (ti >= 0) return { tier: "title", score: 500 - 0.5 * ti - 0.1 * e.title.length };
    if (oneTypo(q, e.code) || e.aliases.some((a) => oneTypo(q, a))) return { tier: "typo", score: 400 };
    if (q.charAt(0) === e.code.charAt(0)) {
      const s = subseqScore(q, e.code);
      if (s !== null) return { tier: "letters", score: 300 + Math.min(s, 60) };
    }
  }
  if (n >= 4) {
    const s = subseqScore(q, e.title);
    if (s !== null && s >= 1.4 * n) return { tier: "title-letters", score: 100 + Math.min(s, 60) };
  }
  return undefined;
}

const byScoreThenCode = (a: RankedCommand, b: RankedCommand): number =>
  b.score - a.score || (a.command.code < b.command.code ? -1 : a.command.code > b.command.code ? 1 : 0);

export function rankCommands(query: string, commands: readonly CommandSpec[], opts: RankOptions = {}): RankedCommand[] {
  const q = fold(query).trim();
  if (q === "") return [];
  const out: RankedCommand[] = [];
  for (const e of foldedOf(commands)) {
    if (opts.filter !== undefined && !opts.filter(e.command)) continue;
    const t = tierOf(q, e);
    if (t === undefined) continue;
    const r = opts.recency === undefined ? 0 : Math.min(1, Math.max(0, opts.recency(e.command.code) || 0));
    out.push({ command: e.command, tier: t.tier, score: t.score + 24 * r });
  }
  out.sort(byScoreThenCode);
  const limit = opts.limit ?? 12;
  return out.length > limit ? out.slice(0, limit) : out;
}

const RECENT_MAX = 8;

/** Recency of each command code from the recent lines (newest first, max 8): weight 1 - i/8. */
export function recencyFromLines(lines: readonly string[]): (code: string) => number {
  const weights = new Map<string, number>();
  lines.slice(0, RECENT_MAX).forEach((line, i) => {
    const parsed = parseCommandInput(line);
    if (!parsed.ok || (parsed.value.kind !== "security" && parsed.value.kind !== "global")) return;
    const code = parsed.value.command.code;
    if (!weights.has(code)) weights.set(code, 1 - i / RECENT_MAX);
  });
  return (code) => weights.get(code) ?? 0;
}

function recentSymbols(lines: readonly string[]): Set<string> {
  const out = new Set<string>();
  for (const line of lines.slice(0, RECENT_MAX)) {
    const parsed = parseCommandInput(line);
    if (parsed.ok && parsed.value.kind === "security") out.add(fold(parsed.value.symbol));
  }
  return out;
}

/** The single corrected command line for a failed line, or undefined. Pure; never logs. */
export function didYouMean(line: string): { line: string; code: string } | undefined {
  const trimmed = line.trim();
  if (trimmed === "" || /^[?/.]/.test(trimmed) || parseCommandInput(line).ok) return undefined;
  const tokens = trimmed.split(/\s+/);
  let idx = 0;
  if (tokens.length > 1) {
    idx = tokens.findIndex((t, i) => i >= 1 && toAssetClass(t) === undefined && resolveCommand(t) === undefined);
    if (idx < 0) return undefined;
  }
  const t = fold(tokens[idx] as string);
  if (t.length < 3) return undefined;
  const hits = new Set<CommandSpec>();
  for (const e of FOLDED) {
    const names = [e.code, ...e.aliases].filter((n) => n.length >= 3);
    if (names.some((n) => oneTypo(t, n))) hits.add(e.command);
  }
  if (hits.size !== 1) return undefined;
  const cmd = [...hits][0] as CommandSpec;
  const fixed = tokens.map((tok, i) => (i === idx ? cmd.code : tok)).join(" ");
  return parseCommandInput(fixed).ok ? { line: fixed, code: cmd.code } : undefined;
}

const MATCHED_ON: Readonly<Record<MatchTier, "code" | "alias" | "keyword" | "title">> = {
  exact: "code",
  prefix: "code",
  alias: "alias",
  keyword: "keyword",
  word: "title",
  title: "title",
  typo: "code",
  letters: "code",
  "title-letters": "title",
};

interface SymbolKey {
  readonly s: MockSymbol;
  readonly sym: string;
  readonly words: readonly string[];
}
const SYMBOL_INDEX: readonly SymbolKey[] = MOCK_SYMBOLS.map((s) => ({
  s,
  sym: fold(s.symbol),
  words: fold(s.name).split(/[^a-z0-9]+/).filter((w) => w !== ""),
}));

function symbolScore(q: string, e: SymbolKey, recent: ReadonlySet<string>): number {
  if (e.sym === q) return 950;
  if (e.sym.startsWith(q)) return 870 - Math.min(e.sym.length - q.length, 50) + (recent.has(e.sym) ? 24 : 0);
  if (q.length >= 3) {
    const wi = e.words.findIndex((w) => w.startsWith(q));
    if (wi >= 0) return 450 - 4 * wi;
  }
  return 0;
}

const suggestionKey = (s: Suggestion): string => (s.kind === "command" ? s.command.code : s.symbol.symbol);

/**
 * Ranked suggestions for the current input. Hot path: runs on every keystroke
 * over 216 commands + 1,000 mock symbols (budget p95 < 8 ms).
 */
export function suggest(input: string, limit = 12, opts: { recentLines?: readonly string[] } = {}): Suggestion[] {
  const ctx = analyzeInput(input);
  const out: Suggestion[] = [];

  if (ctx.segment !== "command") {
    return out;
  }
  const q = fold(ctx.commandQuery).trim();

  if (q === "") {
    if (ctx.symbol !== undefined) {
      for (const e of FOLDED) {
        if (!applicable(e.command, ctx)) continue;
        // Contextual discovery: narrower (more specific) widgets rank first.
        const specificity = 1000 - e.command.assetClasses.length * 50 - e.command.domainIndex;
        out.push({ kind: "command", command: e.command, score: specificity, matchedOn: "context" });
      }
    }
  } else {
    const lines = opts.recentLines ?? [];
    const ranked = rankCommands(q, COMMANDS, {
      limit: COMMANDS.length,
      filter: (c) => applicable(c, ctx),
      ...(lines.length > 0 ? { recency: recencyFromLines(lines) } : {}),
    });
    for (const r of ranked) {
      // Tie-break toward asset-class specific commands when a class is set.
      const bonus = ctx.assetClass !== undefined ? 20 - r.command.assetClasses.length : 0;
      out.push({ kind: "command", command: r.command, score: r.score + bonus, matchedOn: MATCHED_ON[r.tier] });
    }
    if (ctx.firstToken) {
      const recent = lines.length > 0 ? recentSymbols(lines) : new Set<string>();
      for (const e of SYMBOL_INDEX) {
        const s = symbolScore(q, e, recent);
        if (s > 0) out.push({ kind: "symbol", symbol: e.s, score: s });
      }
    }
  }

  // Score desc; commands before symbols on equal score; then code-point order.
  out.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    if (a.kind !== b.kind) return a.kind === "command" ? -1 : 1;
    const ka = suggestionKey(a);
    const kb = suggestionKey(b);
    return ka < kb ? -1 : ka > kb ? 1 : 0;
  });
  return out.length > limit ? out.slice(0, limit) : out;
}
