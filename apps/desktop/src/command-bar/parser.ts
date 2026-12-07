// Command-bar grammar: <SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER],
// `.CMD` (BQuant), `?` / `/` (AI Copilot). Port of parse_command_input in
// crates/sentinel-core/src/commands.rs so both sides accept the same inputs.
import { type AssetClass, type CommandSpec, resolveCommand, toAssetClass } from "./catalog";

export const MAX_INPUT_LEN = 512;
const MAX_TOKENS = 8;

export type ParsedCommand =
  | {
      kind: "security";
      symbol: string;
      exchange?: string;
      assetClass?: AssetClass;
      command: CommandSpec;
      modifier?: string;
    }
  | { kind: "global"; command: CommandSpec; modifier?: string }
  | { kind: "dot"; name: string; args: string[] }
  | { kind: "copilot"; prefix: "?" | "/"; query: string };

export type ParseResult = { ok: true; value: ParsedCommand } | { ok: false; error: string };

const fail = (error: string): ParseResult => ({ ok: false, error });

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
    return (rest[0] as string).toUpperCase();
  }
  return null;
}

function copilot(prefix: "?" | "/", rest: string): ParseResult {
  const query = rest.trim();
  return query === "" ? fail("empty copilot query") : { ok: true, value: { kind: "copilot", prefix, query } };
}

function dotCommand(rest: string): ParseResult {
  if (/^\s/.test(rest)) {
    return fail("dot-command name must follow `.` directly");
  }
  const parts = rest.split(/\s+/).filter((p) => p !== "");
  const name = parts[0] ?? "";
  if (name === "" || name.length > 48 || !/^[A-Za-z0-9_]+$/.test(name)) {
    return fail(`invalid dot-command name \`${name}\``);
  }
  return { ok: true, value: { kind: "dot", name: name.toUpperCase(), args: parts.slice(1) } };
}

export function parseCommandInput(raw: string): ParseResult {
  const input = raw.trim();
  if (input === "") {
    return fail("empty input");
  }
  if (input.length > MAX_INPUT_LEN) {
    return fail(`input longer than ${MAX_INPUT_LEN} bytes`);
  }
  const lead = input.charAt(0);
  if (lead === "?" || lead === "/") {
    return copilot(lead, input.slice(1));
  }
  if (lead === ".") {
    return dotCommand(input.slice(1));
  }

  const tokens = input.split(/\s+/);
  if (tokens.length > MAX_TOKENS) {
    return fail(`more than ${MAX_TOKENS} tokens`);
  }
  const first = tokens[0] as string;
  const n = tokens.length;

  const firstCmd = resolveCommand(first);
  if (firstCmd !== undefined) {
    if (firstCmd.scope === "global" || firstCmd.scope === "either") {
      const modifier = modifierAfter(tokens, 0);
      if (modifier === null) {
        return fail("at most one modifier is allowed after the command");
      }
      const value: Extract<ParsedCommand, { kind: "global" }> = { kind: "global", command: firstCmd };
      if (modifier !== undefined) {
        value.modifier = modifier;
      }
      return { ok: true, value };
    }
    if (n === 1) {
      return fail(`command ${firstCmd.code} requires a symbol: \`<SYMBOL> ${firstCmd.code}\``);
    }
  }

  if (!validSymbol(first)) {
    return fail(`invalid symbol \`${first}\``);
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
        return fail(`command ${command.code} does not take a symbol`);
      }
      if (assetClass !== undefined && command.assetClasses.length > 0 && !command.assetClasses.includes(assetClass)) {
        return fail(`command ${command.code} does not apply to asset class ${assetClass}`);
      }
      const modifier = modifierAfter(tokens, i);
      if (modifier === null) {
        return fail("at most one modifier is allowed after the command");
      }
      const value: Extract<ParsedCommand, { kind: "security" }> = { kind: "security", symbol: first.toUpperCase(), command };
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
      exchange = tok.toUpperCase();
      i += 1;
      continue;
    }
    return fail(`unrecognized token \`${tok}\``);
  }
  return fail(`missing command after \`${first}\``);
}
