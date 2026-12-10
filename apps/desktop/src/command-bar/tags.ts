// Command-line tags (v2 look): each token of the typed line as a colour-coded chip, placed by the same grammar
// positions as the parser (`commandPosition`): `NVDA US EQ DES` -> ticker, country, asset class, function.
import type { TagPart } from "../ui/Tag";
import { asciiUpper, resolveCommand, toAssetClass } from "./catalog";
import { commandPosition } from "./parser";

const MAX_TAGS = 8;

/** The tag parts of a command line ("" or an AI / dot line gives none, apart from the dot-command name). */
export function commandTags(raw: string): TagPart[] {
  const text = raw.trim();
  if (text === "" || text.startsWith("?") || text.startsWith("/")) return [];
  if (text.startsWith(".")) {
    const name = text.slice(1).split(/\s+/)[0] ?? "";
    return name === "" ? [] : [{ text: `.${asciiUpper(name)}`, kind: "function" }];
  }
  const tokens = text.split(/\s+/).slice(0, MAX_TAGS);
  const pos = commandPosition(tokens);
  return tokens.map((tok, i): TagPart => {
    const up = asciiUpper(tok);
    if (i === pos.index) return { text: up, kind: "function" };
    if (pos.index >= 0 && i > pos.index) return { text: up, kind: "ticker" };
    if (i === 0) return { text: up, kind: resolveCommand(up) !== undefined && tokens.length === 1 ? "function" : "ticker" };
    return { text: up, kind: toAssetClass(up) !== undefined ? "asset" : "country" };
  });
}
