// Command-bar grammar: <SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER],
// `.CMD` (SQuant), `?` / `/` (AI Copilot). Port of parse_command_input in
// crates/sentinel-core/src/commands.rs so both sides accept the same inputs
// (512-byte UTF-8 cap, ASCII tokenization, ASCII upper-casing).
import { type AssetClass, type CommandSpec, asciiUpper, resolveCommand, toAssetClass } from "./catalog";

export const MAX_INPUT_LEN = 512;
const MAX_TOKENS = 8;

export type ParsedCommand =
  | {
      kind: "security";
      symbol: string;
      exchange?: string;
      assetClass?: AssetClass;
      command: CommandSpec;
      /** Command token exactly as typed (ASCII upper-cased), alias preserved (e.g. GIP5). */
      invokedCode: string;
      modifier?: string;
    }
  | { kind: "global"; command: CommandSpec; invokedCode: string; modifier?: string }
  | { kind: "dot"; name: string; args: string[] }
  | { kind: "copilot"; prefix: "?" | "/"; query: string };

/** Stable, content-free error kinds (safe to log; the message may echo user text). */
export type ParseErrorCode =
  | "empty"
  | "too_long"
  | "too_many_tokens"
  | "invalid_symbol"
  | "requires_symbol"
  | "no_symbol_allowed"
  | "asset_class_mismatch"
  | "too_many_modifiers"
  | "unrecognized_token"
  | "missing_command"
  | "empty_copilot"
  | "invalid_dot";

export type ParseResult = { ok: true; value: ParsedCommand } | { ok: false; error: string; code: ParseErrorCode };

const fail = (code: ParseErrorCode, error: string): ParseResult => ({ ok: false, error, code });

const ASCII_WS = /[ \t\n\f\r]+/;
const utf8Length = (text: string): number => new TextEncoder().encode(text).length;
const asciiTokens = (text: string): string[] => text.split(ASCII_WS).filter((t) => t !== "");

function validSymbol(tok: string): boolean {
  return tok.length <= 24 && /^[A-Za-z0-9^][A-Za-z0-9._\-^=&]*$/.test(tok);
}

function validExchange(tok: string): boolean {
  return tok.length > 0 && tok.length <= 6 && /^[A-Za-z0-9]+$/.test(tok);
}

/** At most one modifier after the command; returns `null` when there are too many. */
function modifierAfter(tokens: readonly string[], idx: number): string | undefined | null {
  const rest = tokens.slice(idx + 1);
  if (rest.length === 0) {
    return undefined;
  }
  if (rest.length === 1) {
    return asciiUpper(rest[0] as string);
  }
  return null;
}

function copilot(prefix: "?" | "/", rest: string): ParseResult {
  const query = rest.trim();
  return query === "" ? fail("empty_copilot", "empty copilot query") : { ok: true, value: { kind: "copilot", prefix, query } };
}

/** How the security grammar places tokens after the symbol (`tokens[0]`). */
interface SecurityScan {
  /** Index of the token taken as the command, or -1 when the scan found none. */
  commandIndex: number;
  /** Index of the first token the grammar cannot place before a command, or -1. */
  unrecognizedIndex: number;
  exchange: string | undefined;
  assetClass: AssetClass | undefined;
}

/**
 * Single source of the security-grammar precedence: a class token is a class only
 * when a command follows it (`BTC PERP HYPE`); otherwise a token that resolves is
 * the command (`BTC PERP` is the HYPE alias). Shared with completion (search.ts).
 */
function scanSecurity(tokens: readonly string[]): SecurityScan {
  let exchange: string | undefined;
  let assetClass: AssetClass | undefined;
  const n = tokens.length;
  let i = 1;
  while (i < n) {
    const tok = tokens[i] as string;
    if (assetClass === undefined) {
      const ac = toAssetClass(tok);
      const next = tokens[i + 1];
      if (ac !== undefined && next !== undefined && resolveCommand(next) !== undefined) {
        assetClass = ac;
        i += 1;
        continue;
      }
    }
    if (resolveCommand(tok) !== undefined) {
      return { commandIndex: i, unrecognizedIndex: -1, exchange, assetClass };
    }
    if (exchange === undefined && assetClass === undefined && validExchange(tok)) {
      exchange = asciiUpper(tok);
      i += 1;
      continue;
    }
    return { commandIndex: -1, unrecognizedIndex: i, exchange, assetClass };
  }
  return { commandIndex: -1, unrecognizedIndex: -1, exchange, assetClass };
}

/** Where `parseCommandInput` places the command among ASCII tokens (no `.`/`?`/`/` lead). */
export interface CommandPosition {
  /** Token index the parser takes as the command, or -1 when it has none (yet). */
  index: number;
  /** Asset class the parser assigns (set only when a command follows the class token). */
  assetClass?: AssetClass;
  /** Index of the first token the parser rejects before reaching a command, or -1. */
  unrecognizedIndex: number;
}

/**
 * The parser's command position for `tokens`, computed by the same code paths as
 * `parseCommandInput`, so completion can never disagree with the parse (spec 4.2).
 */
export function commandPosition(tokens: readonly string[]): CommandPosition {
  const first = tokens[0];
  if (first === undefined) {
    return { index: -1, unrecognizedIndex: -1 };
  }
  const firstCmd = resolveCommand(first);
  if (firstCmd !== undefined && (firstCmd.scope !== "security" || tokens.length === 1)) {
    return { index: 0, unrecognizedIndex: -1 };
  }
  const scan = scanSecurity(tokens);
  const pos: CommandPosition = { index: scan.commandIndex, unrecognizedIndex: scan.unrecognizedIndex };
  if (scan.assetClass !== undefined) {
    pos.assetClass = scan.assetClass;
  }
  return pos;
}

function dotCommand(rest: string): ParseResult {
  if (/^\s/.test(rest)) {
    return fail("invalid_dot", "dot-command name must follow `.` directly");
  }
  const parts = asciiTokens(rest);
  const name = parts[0] ?? "";
  if (name === "" || name.length > 48 || !/^[A-Za-z0-9_]+$/.test(name)) {
    return fail("invalid_dot", `invalid dot-command name \`${name}\``);
  }
  return { ok: true, value: { kind: "dot", name: asciiUpper(name), args: parts.slice(1) } };
}

export function parseCommandInput(raw: string): ParseResult {
  const input = raw.trim();
  if (input === "") {
    return fail("empty", "empty input");
  }
  if (utf8Length(input) > MAX_INPUT_LEN) {
    return fail("too_long", `input longer than ${MAX_INPUT_LEN} bytes`);
  }
  const lead = input.charAt(0);
  if (lead === "?" || lead === "/") {
    return copilot(lead, input.slice(1));
  }
  if (lead === ".") {
    return dotCommand(input.slice(1));
  }

  const tokens = asciiTokens(input);
  if (tokens.length > MAX_TOKENS) {
    return fail("too_many_tokens", `more than ${MAX_TOKENS} tokens`);
  }
  const first = tokens[0] as string;
  const n = tokens.length;

  const firstCmd = resolveCommand(first);
  if (firstCmd !== undefined) {
    if (firstCmd.scope === "global" || firstCmd.scope === "either") {
      const modifier = modifierAfter(tokens, 0);
      if (modifier === null) {
        return fail("too_many_modifiers", "at most one modifier is allowed after the command");
      }
      const value: Extract<ParsedCommand, { kind: "global" }> = { kind: "global", command: firstCmd, invokedCode: asciiUpper(first) };
      if (modifier !== undefined) {
        value.modifier = modifier;
      }
      return { ok: true, value };
    }
    if (n === 1) {
      return fail("requires_symbol", `command ${firstCmd.code} requires a symbol: \`<SYMBOL> ${firstCmd.code}\``);
    }
  }

  if (!validSymbol(first)) {
    return fail("invalid_symbol", `invalid symbol \`${first}\``);
  }
  const { commandIndex, unrecognizedIndex, exchange, assetClass } = scanSecurity(tokens);
  const tok = tokens[commandIndex];
  const command = tok === undefined ? undefined : resolveCommand(tok);
  if (tok === undefined || command === undefined) {
    const bad = tokens[unrecognizedIndex];
    return bad !== undefined
      ? fail("unrecognized_token", `unrecognized token \`${bad}\``)
      : fail("missing_command", `missing command after \`${first}\``);
  }
  if (command.scope === "global") {
    return fail("no_symbol_allowed", `command ${command.code} does not take a symbol`);
  }
  if (assetClass !== undefined && command.assetClasses.length > 0 && !command.assetClasses.includes(assetClass)) {
    return fail("asset_class_mismatch", `command ${command.code} does not apply to asset class ${assetClass}`);
  }
  const modifier = modifierAfter(tokens, commandIndex);
  if (modifier === null) {
    return fail("too_many_modifiers", "at most one modifier is allowed after the command");
  }
  const value: Extract<ParsedCommand, { kind: "security" }> = {
    kind: "security",
    symbol: asciiUpper(first),
    command,
    invokedCode: asciiUpper(tok),
  };
  if (exchange !== undefined) {
    value.exchange = exchange;
  }
  if (assetClass !== undefined) {
    value.assetClass = assetClass;
  }
  if (modifier !== undefined) {
    value.modifier = modifier;
  }
  return { ok: true, value };
}
