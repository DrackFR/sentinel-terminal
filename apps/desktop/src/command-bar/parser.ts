// Command-bar grammar: <SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER],
// `.CMD` (BQuant), `?` / `/` (AI Copilot). Port of parse_command_input in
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
  let exchange: string | undefined;
  let assetClass: AssetClass | undefined;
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
    const command = resolveCommand(tok);
    if (command !== undefined) {
      if (command.scope === "global") {
        return fail("no_symbol_allowed", `command ${command.code} does not take a symbol`);
      }
      if (assetClass !== undefined && command.assetClasses.length > 0 && !command.assetClasses.includes(assetClass)) {
        return fail("asset_class_mismatch", `command ${command.code} does not apply to asset class ${assetClass}`);
      }
      const modifier = modifierAfter(tokens, i);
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
    if (exchange === undefined && assetClass === undefined && validExchange(tok)) {
      exchange = asciiUpper(tok);
      i += 1;
      continue;
    }
    return fail("unrecognized_token", `unrecognized token \`${tok}\``);
  }
  return fail("missing_command", `missing command after \`${first}\``);
}
