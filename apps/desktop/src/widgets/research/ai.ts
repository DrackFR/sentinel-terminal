// The batch W AI panels (PersonalBB `ai.ts` ASK, `aireport.ts` RPT, `aiwatch.ts` WATCH, `ib.ts` rooms with `/ask`).
// Every answer comes from the host's `ai.ask` (S4): it builds the numbered context from its own data and calls the
// owner's own LLM key; without one the panel says "AI not configured" and still shows the context that would be sent.
// "Context" is a dry run (no provider call, no spend). IB rooms live in the host's user state (`ib` namespace).
import type { WidgetMountContext } from "../../registry/contracts";
import { Button } from "../../ui/Button";
import { Select } from "../../ui/Select";
import { TextInput } from "../../ui/TextInput";
import { h } from "../../ui/types";
import { createMonitorFrame, hostCode } from "../monitors/shared/panel";
import { tickerOf } from "../boardn/specs";
import {
  aiStatement,
  askCommand,
  IB_NS,
  isRoomName,
  MAX_ROOM_MESSAGES,
  parseSymbols,
  ROOM_PREFIX,
  roomsOf,
  type AiAskResp,
  type AiTool,
  type IbRoom,
  type ResearchApi,
} from "./api";

export interface AiSpec {
  readonly tool: Exclude<AiTool, "ib">;
  readonly label: string;
  /** Placeholder of the question box (absent = no question box). */
  readonly prompt?: string;
  readonly promptRequired: boolean;
  readonly symbolsPlaceholder: string;
  readonly symbolsRequired: boolean;
  readonly action: string;
}

export const AI_SPECS: Readonly<Record<"NASK" | "RPT" | "WATCH", AiSpec>> = {
  NASK: { tool: "nask", label: "AI copilot", prompt: "Ask about the market, a security or the news…", promptRequired: true, symbolsPlaceholder: "securities (optional): PETR4 AAPL", symbolsRequired: false, action: "Ask" },
  RPT: { tool: "rpt", label: "Research report", prompt: "Focus (optional)", promptRequired: false, symbolsPlaceholder: "security: PETR4", symbolsRequired: true, action: "Write report" },
  WATCH: { tool: "watch", label: "AI watcher", prompt: "Instruction (optional)", promptRequired: false, symbolsPlaceholder: "watch list: PETR4 VALE3 AAPL", symbolsRequired: false, action: "Digest new filings" },
};

const nowIso = (): string => new Date().toISOString();

function errorStatement(err: unknown): { lead: string; rest: string } {
  const code = hostCode(err);
  return code === "INVALID_ARGUMENT"
    ? { lead: "The host refused the request.", rest: "Check the securities (letters, digits, . - ^ =) and the question." }
    : { lead: "The Sentinel host did not answer.", rest: `Try again in a moment (${code.toLowerCase().replace(/_/g, " ")}).` };
}

/** Renders an answer: the AI text (or the honest statement), provider line and the numbered context. */
export function renderAnswer(a: AiAskResp, dry: boolean): HTMLElement {
  const out = h("div", "ai-answer");
  const st = dry ? null : aiStatement(a);
  if (st !== null) {
    const s = h("div", "ai-statement");
    s.append(h("strong", "", st.lead), document.createTextNode(` ${st.rest}`));
    out.append(s);
  } else if (a.text.trim() !== "") {
    const t = h("div", "ai-text");
    t.style.whiteSpace = "pre-wrap";
    t.textContent = a.text;
    out.append(t);
  }
  if (a.configured && a.provider !== undefined) {
    const parts = [`AI-written by ${a.provider}${a.model === undefined ? "" : ` (${a.model})`} with your key`];
    if (a.input_tokens !== undefined || a.output_tokens !== undefined) parts.push(`${a.input_tokens ?? "—"} in / ${a.output_tokens ?? "—"} out tokens`);
    if (dry) parts.push("dry run: nothing was sent");
    out.append(h("div", "ai-meta", `${parts.join(" · ")}. Not a recommendation.`));
  }
  const ctxHead = h("div", "ai-ctx-head", a.context.length === 0 ? "No context: the host has no data on this yet." : `Context (${a.context.length} lines, cited as [n])`);
  out.append(ctxHead);
  if (a.context.length > 0) {
    const ol = h("ol", "ai-ctx");
    for (const c of a.context) {
      const li = h("li", "ai-ctx__line");
      li.value = c.n;
      li.append(h("span", "ai-ctx__src", `[${c.n}] ${c.source}${c.personal_use ? " · Personal use" : ""}`), document.createTextNode(` ${c.text}`));
      ol.append(li);
    }
    out.append(ol);
  }
  return out;
}

export function mountAiWith(container: HTMLElement, ctx: WidgetMountContext, api: ResearchApi, spec: AiSpec) {
  const frame = createMonitorFrame(container, ctx, { className: `ai ai-${spec.tool}`, label: spec.label });
  let symbols = tickerOf(ctx) ?? "";
  // `?question` in the command bar opens NASK with the question as the modifier (asked at once).
  let prompt = spec.tool === "nask" ? (ctx.modifier ?? "").trim() : "";
  let alive = true;
  let busy = false;
  const symbolsIn = TextInput({ value: symbols, placeholder: spec.symbolsPlaceholder, onInput: (v) => (symbols = v), onCommit: () => void run(false) });
  const promptIn = h("textarea", "ai-prompt");
  promptIn.rows = 3;
  promptIn.placeholder = spec.prompt ?? "";
  promptIn.value = prompt;
  promptIn.addEventListener("input", () => (prompt = promptIn.value));
  promptIn.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && (ev.ctrlKey || ev.metaKey)) void run(false);
  });
  const askBtn = Button({ label: spec.action, variant: "primary", size: "sm", onClick: () => void run(false) });
  const dryBtn = Button({ label: "Context", variant: "outline", size: "sm", title: "Show the context the host would send (no AI call)", onClick: () => void run(true) });
  frame.setToolbar([symbolsIn.el, askBtn.el, dryBtn.el]);
  const form = h("div", "ai-form");
  if (spec.prompt !== undefined) form.append(promptIn);
  const result = h("div", "ai-result");
  frame.content.append(form, result);
  frame.setDetail("ai.ask · your own key (BYOK)");
  frame.showEmpty(null);
  result.append(h("div", "ai-hint", spec.tool === "rpt" ? "Pick a security and write the report." : spec.tool === "watch" ? "List the securities to watch and digest their new filings." : "Ask a question; the answer cites the host's own data."));

  async function run(dry: boolean): Promise<void> {
    if (busy || !alive) return;
    const syms = parseSymbols(symbols);
    if (spec.symbolsRequired && syms.length === 0) {
      frame.showEmpty({ lead: "Pick a security.", rest: "Type a ticker (PETR4, AAPL) in the box." });
      return;
    }
    if (spec.promptRequired && prompt.trim() === "") {
      frame.showEmpty({ lead: "Type a question.", rest: "The copilot answers from the terminal's own data." });
      return;
    }
    busy = true;
    frame.showEmpty(null);
    result.replaceChildren(h("div", "ai-hint", dry ? "Building the context…" : "Asking…"));
    try {
      const a = await api.ask({ tool: spec.tool, symbols: syms, prompt: prompt.trim(), dry_run: dry, as_of: nowIso() });
      if (!alive) return;
      result.replaceChildren(renderAnswer(a, dry));
      frame.setProvenance({ demo: false, personalUse: a.context.some((c) => c.personal_use), knownAtMs: Date.parse(a.answered_at) || null, refreshing: false });
    } catch (err) {
      if (!alive) return;
      result.replaceChildren();
      frame.showEmpty(errorStatement(err));
    } finally {
      busy = false;
    }
  }

  if (prompt !== "") void run(false);

  return {
    unmount(): void {
      alive = false;
      symbolsIn.destroy();
      askBtn.destroy();
      dryBtn.destroy();
      frame.destroy();
    },
    setVisible(_v: boolean): void {},
  };
}

// ------------------------------------------------------------------------------------------------------- IB

export function mountIbWith(container: HTMLElement, ctx: WidgetMountContext, api: ResearchApi) {
  const frame = createMonitorFrame(container, ctx, { className: "ai ai-ib", label: "Chat rooms" });
  let alive = true;
  let rooms: IbRoom[] = [];
  let current = "Chats";
  let draft = "";
  let newRoom = "";
  let select: ReturnType<typeof Select<string>> | undefined;
  const list = h("div", "ib-messages");
  const input = TextInput({ value: "", placeholder: "Message, or /ask <question>", onInput: (v) => (draft = v), onCommit: () => void send() });
  const sendBtn = Button({ label: "Send", variant: "primary", size: "sm", onClick: () => void send() });
  const roomIn = TextInput({ value: "", placeholder: "new room", onInput: (v) => (newRoom = v), onCommit: () => void addRoom() });
  const addBtn = Button({ label: "Add room", variant: "outline", size: "sm", onClick: () => void addRoom() });
  const compose = h("div", "ib-compose");
  compose.append(input.el, sendBtn.el);
  frame.content.append(list, compose);
  frame.setDetail("rooms in your user state · /ask uses your own AI key");

  const room = (): IbRoom => {
    let r = rooms.find((x) => x.room === current);
    if (r === undefined) {
      r = { room: current, messages: [] };
      rooms.push(r);
      rooms.sort((a, b) => a.room.localeCompare(b.room));
    }
    return r;
  };

  function toolbar(): void {
    select?.destroy();
    const names = rooms.map((r) => r.room);
    if (!names.includes(current)) names.push(current);
    select = Select<string>({
      options: names.sort((a, b) => a.localeCompare(b)).map((n) => ({ value: n, label: n })),
      value: current,
      label: "Room",
      onChange: (v) => {
        current = v;
        draw();
      },
    });
    frame.setToolbar([select.el, roomIn.el, addBtn.el]);
  }

  function draw(): void {
    const r = room();
    list.replaceChildren();
    if (r.messages.length === 0) list.append(h("div", "ai-hint", `No messages in ${r.room} yet. Type /ask <question> to ask your AI.`));
    for (const m of r.messages) {
      const row = h("div", `ib-msg${m.from === "AI" ? " ib-msg--ai" : ""}`);
      row.append(h("span", "ib-msg__meta", `${m.at.slice(0, 16).replace("T", " ")} ${m.from}`), h("span", "ib-msg__text", m.text));
      row.querySelector<HTMLElement>(".ib-msg__text")?.style.setProperty("white-space", "pre-wrap");
      list.append(row);
    }
    toolbar();
  }

  async function save(r: IbRoom): Promise<void> {
    r.messages = r.messages.slice(-MAX_ROOM_MESSAGES);
    await api.statePut(IB_NS, `${ROOM_PREFIX}${r.room}`, r);
  }

  async function addRoom(): Promise<void> {
    const name = newRoom.trim();
    if (!isRoomName(name)) {
      frame.showEmpty({ lead: "Name the room.", rest: "1 to 40 characters." });
      return;
    }
    frame.showEmpty(null);
    current = name;
    newRoom = "";
    roomIn.update({ value: "" });
    try {
      await save(room());
    } catch (err) {
      frame.showEmpty(errorStatement(err));
    }
    draw();
  }

  async function send(): Promise<void> {
    const text = draft.trim();
    if (text === "" || !alive) return;
    draft = "";
    input.update({ value: "" });
    const r = room();
    r.messages.push({ at: nowIso(), from: "me", text });
    draw();
    const q = askCommand(text);
    try {
      if (q !== null) {
        const a = await api.ask({ tool: "ib", symbols: [], prompt: q, dry_run: false, as_of: nowIso() });
        if (!alive) return;
        const st = aiStatement(a);
        r.messages.push({ at: a.answered_at, from: "AI", text: st === null ? a.text : `${st.lead} ${st.rest.split(";")[0] ?? ""}`.trim() });
      }
      await save(r);
      frame.showEmpty(null);
    } catch (err) {
      if (!alive) return;
      frame.showEmpty(errorStatement(err));
    }
    if (alive) draw();
  }

  void (async () => {
    try {
      rooms = roomsOf(await api.stateList(IB_NS));
      if (!alive) return;
      if (rooms.length > 0 && !rooms.some((r) => r.room === current)) current = rooms[0]?.room ?? current;
    } catch (err) {
      if (alive) frame.showEmpty(errorStatement(err));
    }
    if (alive) draw();
  })();
  frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: false });

  return {
    unmount(): void {
      alive = false;
      select?.destroy();
      input.destroy();
      sendBtn.destroy();
      roomIn.destroy();
      addBtn.destroy();
      frame.destroy();
    },
    setVisible(_v: boolean): void {},
  };
}
