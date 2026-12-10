// Host surface of the batch W AI tools: `ai.ask` (NASK, RPT, WATCH, IB `/ask`) and `user.state` (the IB rooms) through
// the allow-listed `host_utility_call` bridge. Rule S4: the host builds the context from its own data and calls the
// owner's LLM key (BYOK); the UI never sees the key and never fetches.
import { invoke } from "@tauri-apps/api/core";
import { createNavApi, type Invoke, type StateEntry } from "../nav/api";

export type AiTool = "nask" | "rpt" | "watch" | "ib";

export interface AiAskReq {
  tool: AiTool;
  symbols: string[];
  prompt: string;
  dry_run: boolean;
  as_of: string;
}

export interface AiContextLine {
  n: number;
  source: string;
  text: string;
  known_at?: string;
  personal_use: boolean;
}

export interface AiAskResp {
  tool: string;
  configured: boolean;
  reason?: string;
  provider?: string;
  model?: string;
  text: string;
  context: AiContextLine[];
  input_tokens?: number;
  output_tokens?: number;
  answered_at: string;
}

export interface ResearchApi {
  ask(req: AiAskReq): Promise<AiAskResp>;
  stateList(ns: string): Promise<StateEntry[]>;
  statePut(ns: string, key: string, value: unknown): Promise<void>;
  stateDelete(ns: string, key: string): Promise<void>;
}

export function createResearchApi(call: Invoke = invoke): ResearchApi {
  const nav = createNavApi(call);
  return {
    ask: async (req) => JSON.parse(await call<string>("host_utility_call", { op: "ai.ask", payloadJson: JSON.stringify(req) })) as AiAskResp,
    stateList: (ns) => nav.stateList(ns),
    statePut: (ns, key, value) => nav.statePut(ns, key, value),
    stateDelete: (ns, key) => nav.stateDelete(ns, key),
  };
}

/** Upper-cased subject symbols of a free-text list (`petr4, aapl` → `PETR4 AAPL`), at most 12, valid ones only. */
export function parseSymbols(text: string): string[] {
  const out: string[] = [];
  for (const raw of text.split(/[\s,;]+/)) {
    const s = raw.trim().toUpperCase();
    if (s !== "" && /^[A-Z0-9.\-^=]{1,24}$/.test(s) && !out.includes(s)) out.push(s);
  }
  return out.slice(0, 12);
}

/** The owner-facing statement of an answer without AI text, or null when it has some. */
export function aiStatement(a: AiAskResp): { lead: string; rest: string } | null {
  if (a.text.trim() !== "") return null;
  switch (a.reason) {
    case undefined:
      return null;
    case "AI_NOT_CONFIGURED":
      return { lead: "AI not configured.", rest: "Add an Anthropic or OpenAI key in the key vault (BYOK). The context below is what would be sent." };
    case "VAULT_LOCKED":
      return { lead: "The key vault is locked.", rest: "Unlock it to use your AI key; the context below is what would be sent." };
    default:
      return { lead: `The AI provider did not answer (${a.reason.toLowerCase().replace(/_/g, " ")}).`, rest: "Nothing was invented; the context below is what was sent." };
  }
}

// ---------------------------------------------------------------------------------------------- IB rooms

export const IB_NS = "ib";
export const ROOM_PREFIX = "room:";
export const MAX_ROOM_MESSAGES = 500;

export interface IbMessage {
  at: string;
  from: string;
  text: string;
}

export interface IbRoom {
  room: string;
  messages: IbMessage[];
}

/** A room name: 1–40 printable characters. */
export function isRoomName(name: string): boolean {
  const t = name.trim();
  return t.length > 0 && t.length <= 40 && !/[\u0000-\u001f]/.test(t);
}

/** The rooms stored in the host's user state (bad entries are skipped). */
export function roomsOf(entries: readonly StateEntry[]): IbRoom[] {
  const out: IbRoom[] = [];
  for (const e of entries) {
    if (!e.key.startsWith(ROOM_PREFIX)) continue;
    try {
      const v = JSON.parse(e.value_json) as Partial<IbRoom>;
      const messages = Array.isArray(v.messages) ? v.messages.filter((m): m is IbMessage => typeof m?.text === "string" && typeof m.at === "string" && typeof m.from === "string") : [];
      out.push({ room: e.key.slice(ROOM_PREFIX.length), messages });
    } catch {
      // A corrupt entry is left out, never guessed.
    }
  }
  return out.sort((a, b) => a.room.localeCompare(b.room));
}

/** `/ask <question>` → the question, else null. */
export function askCommand(text: string): string | null {
  const m = /^\/ask\s+([\s\S]+)$/i.exec(text.trim());
  return m === null ? null : (m[1] ?? "").trim() || null;
}
