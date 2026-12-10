// TV (PersonalBB `tv.ts`): live TV on channels the user saved. Nothing is bundled or curated: a channel is a name and
// a link, kept host-side in `user.state` (ns `tv`, key `channels`; S4). Three kinds of link: an HLS stream (any
// https …m3u8), a YouTube video, or a YouTube channel (`@handle` or its page). A channel is stored as its handle, and
// the host asks YouTube what it is broadcasting when the user picks it (`market.board` `tv`, personal use, off by
// default), so a saved channel does not go dark when yesterday's broadcast ends.
// Playback: the desktop CSP (SPEC-0020 A4) admits no remote frame or media origin, so the panel opens the stream in
// the browser (https only) instead of playing it in place.
import type { UserStateStore, WidgetMountContext } from "../../registry/contracts";
import { Button } from "../../ui/Button";
import { KeyValue } from "../../ui/KeyValue";
import { Select } from "../../ui/Select";
import { TextInput } from "../../ui/TextInput";
import { h } from "../../ui/types";
import { decodeBoard, queryBoard, unsettledBoard, type BoardAnswer } from "../board/data";
import { createMonitorFrame, hostCode, needsPersonalUse, reasonText } from "../monitors/shared/panel";

export type Kind = "hls" | "ytvideo" | "ytchannel";
export interface Channel {
  readonly id: string;
  readonly name: string;
  readonly kind: Kind;
  readonly link: string;
}

export const TV_NS = "tv";
export const TV_KEY = "channels";
export const MAX_CHANNELS = 64;
const RETRY_MS = 2_000;

const KIND_LABEL: Record<Kind, string> = { hls: "HLS stream", ytvideo: "YouTube video", ytchannel: "YouTube channel" };

// ---------------------------------------------------------------- links

const YT_HOSTS = /^(?:www\.|m\.|music\.)?(?:youtube\.com|youtube-nocookie\.com)$/i;
const HANDLE = /^@[\p{L}\p{N}._-]{3,100}$/u;

function asUrl(s: string): URL | null {
  try {
    const u = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(s) ? s : `https://${s}`);
    return u.protocol === "https:" || u.protocol === "http:" ? u : null;
  } catch {
    return null;
  }
}

/** The 11-character id of a YouTube video link (watch?v=, youtu.be/, /live/, /embed/, /shorts/), else null. */
export function ytVideoId(link: string): string | null {
  const u = asUrl(link.trim());
  if (u === null) return null;
  const host = u.hostname.toLowerCase();
  let id: string | null = null;
  if (host === "youtu.be") id = u.pathname.split("/")[1] ?? null;
  else if (YT_HOSTS.test(host)) {
    const p = u.pathname.split("/").filter(Boolean);
    if (p[0] === "watch") id = u.searchParams.get("v");
    else if (["live", "embed", "shorts", "v"].includes(p[0] ?? "")) id = p[1] ?? null;
  }
  return id !== null && /^[\w-]{11}$/.test(id) ? id : null;
}

/** A YouTube channel reference (`@handle`, `channel/UC…`, `c/…`, `user/…`), else null. */
export function ytChannelRef(link: string): string | null {
  const s = link.trim();
  if (HANDLE.test(s)) return s;
  const u = asUrl(s);
  if (u === null || !YT_HOSTS.test(u.hostname)) return null;
  const p = u.pathname.split("/").filter(Boolean);
  if (p[0] !== undefined && HANDLE.test(p[0])) return p[0];
  if (p[0] === "channel" && /^UC[\w-]{22}$/.test(p[1] ?? "")) return `channel/${p[1] ?? ""}`;
  if ((p[0] === "c" || p[0] === "user") && /^[\p{L}\p{N}._-]{1,100}$/u.test(p[1] ?? "")) return `${p[0]}/${p[1] ?? ""}`;
  return null;
}

/** The kind a link is, as typed; null when it is none of the three. */
export function detectKind(link: string): Kind | null {
  const s = link.trim();
  if (s === "") return null;
  if (ytVideoId(s) !== null) return "ytvideo";
  if (ytChannelRef(s) !== null) return "ytchannel";
  const u = asUrl(s);
  if (u === null || !u.hostname.includes(".")) return null;
  if (YT_HOSTS.test(u.hostname) || u.hostname === "youtu.be") return null;
  return "hls";
}

/** The `market.board` key of a channel reference (the board text has no `@`), or null when the host cannot take it. */
export function boardKey(ref: string): string | null {
  const k = ref.replace(/^@/, "");
  return /^[A-Za-z0-9._\-/]{1,64}$/.test(k) ? k : null;
}

/** Parses the stored list (drops anything malformed). */
export function parseChannels(json: string | undefined): Channel[] {
  if (json === undefined) return [];
  let raw: unknown;
  try {
    raw = JSON.parse(json);
  } catch {
    return [];
  }
  if (!Array.isArray(raw)) return [];
  const out: Channel[] = [];
  for (const c of raw) {
    if (typeof c !== "object" || c === null) continue;
    const { id, name, kind, link } = c as Record<string, unknown>;
    if (typeof name !== "string" || typeof link !== "string" || (kind !== "hls" && kind !== "ytvideo" && kind !== "ytchannel")) continue;
    out.push({ id: typeof id === "string" && id !== "" ? id : `c${out.length}`, name, kind, link });
  }
  return out.slice(0, MAX_CHANNELS);
}

const newId = (): string => Math.random().toString(36).slice(2, 10);

// ---------------------------------------------------------------- panel

export function mountTv(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const store: UserStateStore | undefined = ctx.userState;
  const frame = createMonitorFrame(container, ctx, { className: "brd brd-tv", label: "Live TV" });
  let channels: Channel[] = [];
  let current: Channel | null = null;
  let answer: BoardAnswer | null = null;
  let hostError: string | null = null;
  let managing = false;
  let unmounted = false;
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const destroyers: (() => void)[] = [];
  const own = <T extends { destroy(): void }>(c: T): T => {
    destroyers.push(() => c.destroy());
    return c;
  };

  const body = h("div", "brd-tv__body");
  frame.content.append(body);

  async function load(): Promise<void> {
    channels = parseChannels(await store?.get(TV_NS, TV_KEY).catch(() => undefined));
    const want = ctx.invokedCode.split(/\s+/).slice(1).join(" ").trim().toLowerCase();
    current = channels.find((c) => want !== "" && c.name.trim().toLowerCase() === want) ?? channels[0] ?? null;
    void pick(current);
  }

  async function save(): Promise<void> {
    await store?.put(TV_NS, TV_KEY, JSON.stringify(channels.map(({ id, name, kind, link }) => ({ id, name, kind, link }))));
  }

  /** The https link the stream opens at, or null. */
  function watchUrl(): string | null {
    if (current === null) return null;
    if (current.kind === "hls") return current.link.trim().startsWith("https://") ? current.link.trim() : null;
    if (current.kind === "ytvideo") {
      const id = ytVideoId(current.link);
      return id === null ? null : `https://www.youtube.com/watch?v=${id}`;
    }
    const vid = answer?.notes["video_id"];
    if (vid !== undefined && /^[\w-]{11}$/.test(vid)) return `https://www.youtube.com/watch?v=${vid}`;
    const page = answer?.notes["channel_url"];
    return page !== undefined && page.startsWith("https://www.youtube.com/") ? page : null;
  }

  async function pick(ch: Channel | null): Promise<void> {
    current = ch;
    answer = null;
    hostError = null;
    if (timer !== null) clearTimeout(timer);
    timer = null;
    render();
    if (ch === null || ch.kind !== "ytchannel") return;
    const ref = ytChannelRef(ch.link);
    const key = ref === null ? null : boardKey(ref);
    if (key === null) {
      hostError = "UNSUPPORTED_HANDLE";
      render();
      return;
    }
    const mine = ++seq;
    try {
      const a = decodeBoard(await queryBoard(ctx.dataHub, "tv", key, null, {}, Date.now()));
      if (unmounted || mine !== seq) return;
      answer = a;
      if (unsettledBoard(a)) timer = setTimeout(() => void pick(current), RETRY_MS);
    } catch (e) {
      if (unmounted || mine !== seq) return;
      hostError = hostCode(e);
    }
    render();
  }

  function statusRows(): { key: string; value: string }[] {
    if (current === null) return [];
    const rows = [
      { key: "Channel", value: current.name },
      { key: "Kind", value: KIND_LABEL[current.kind] },
    ];
    if (current.kind === "ytchannel" && answer !== null) {
      const n = answer.notes;
      if (n["status"] !== undefined) rows.push({ key: "Status", value: n["status"] });
      if (n["title"] !== undefined) rows.push({ key: "Showing", value: n["title"] });
      if (n["channel"] !== undefined) rows.push({ key: "YouTube channel", value: n["channel"] });
      if (n["checked_at"] !== undefined) rows.push({ key: "Checked", value: n["checked_at"] });
    }
    return rows;
  }

  function renderPlayer(): void {
    const sel = own(
      Select<string>({
        options: channels.length === 0 ? [{ value: "", label: "No channels" }] : channels.map((c) => ({ value: c.id, label: c.name })),
        value: current?.id ?? "",
        label: "Channel",
        onChange: (v) => void pick(channels.find((c) => c.id === v) ?? null),
      }),
    );
    const url = watchUrl();
    const watch = own(
      Button({
        label: "Watch in browser",
        variant: "accent",
        size: "sm",
        disabled: url === null || ctx.openExternalUrl === undefined,
        onClick: () => {
          if (url !== null) ctx.openExternalUrl?.(url);
        },
      }),
    );
    const check = own(Button({ label: "Check again", variant: "ghost", size: "sm", disabled: current?.kind !== "ytchannel", onClick: () => void pick(current) }));
    const manage = own(Button({ label: "Manage channels", variant: "ghost", size: "sm", onClick: () => ((managing = true), render()) }));
    frame.setToolbar([sel.el], [check.el, watch.el, manage.el]);
    if (current === null) {
      frame.showEmpty({ lead: "No channels yet.", rest: "Add an HLS stream, a YouTube video or a YouTube channel under Manage channels." });
      return;
    }
    frame.showEmpty(null);
    const kv = own(KeyValue({ groups: [{ rows: statusRows() }], dense: true }));
    const lines: HTMLElement[] = [kv.el];
    if (current.kind === "ytchannel") {
      const a = answer;
      if (hostError === "UNSUPPORTED_HANDLE") lines.push(h("p", "brd-tv__msg", "This handle has characters the host cannot look up; save the channel page link (/channel/UC…) instead."));
      else if (hostError !== null) lines.push(h("p", "brd-tv__msg", `The host did not answer (${reasonText(hostError)}).`));
      else if (a !== null && a.state === "unavailable" && needsPersonalUse(a.reason)) lines.push(h("p", "brd-tv__msg", "What a YouTube channel is showing comes from YouTube's own page: a personal-use source, switched off in SET. Turn personal-use sources back on in SET, or save a video link."));
      else if (a !== null && a.notes["status"] === "offline") lines.push(h("p", "brd-tv__msg", "The channel is not live now; Watch opens its page."));
    }
    lines.push(h("p", "brd-tv__note", "Streams open in your browser: the desktop's content policy admits no remote player."));
    body.replaceChildren(...lines);
    frame.setProvenance({ demo: false, personalUse: answer?.personalUse === true, knownAtMs: answer?.knownAtMs ?? null, refreshing: answer?.refreshing === true, provider: "user channels" });
    frame.setDetail(current.kind === "ytchannel" ? "YouTube channel resolved by the host (personal use)" : KIND_LABEL[current.kind]);
  }

  function renderManage(): void {
    const draft: Channel[] = channels.map((c) => ({ ...c }));
    const list = h("div", "brd-tv__list");
    const problem = h("p", "brd-tv__msg");
    const rowParts: { destroy(): void }[] = [];
    destroyers.push(() => rowParts.splice(0).forEach((x) => x.destroy()));
    const part = <T extends { destroy(): void }>(x: T): T => (rowParts.push(x), x);
    const rowsEl = (): void => {
      rowParts.splice(0).forEach((x) => x.destroy());
      list.replaceChildren(
        ...draft.map((c, i) => {
          const row = h("div", "brd-tv__row");
          const name = part(TextInput({ value: c.name, size: "sm", label: "Name", placeholder: "Name", onInput: (v) => (draft[i] = { ...(draft[i] as Channel), name: v }) }));
          const link = part(
            TextInput({
              value: c.link,
              size: "sm",
              label: "Link",
              placeholder: "https://…m3u8, YouTube video or @channel",
              onInput: (v) => {
                draft[i] = { ...(draft[i] as Channel), link: v, kind: detectKind(v) ?? (draft[i] as Channel).kind };
              },
            }),
          );
          const del = part(Button({ label: "Remove", variant: "ghost", size: "sm", onClick: () => (draft.splice(i, 1), rowsEl()) }));
          row.append(name.el, link.el, h("span", "brd-tv__kind", KIND_LABEL[c.kind]), del.el);
          return row;
        }),
      );
    };
    rowsEl();
    const add = own(
      Button({
        label: "Add channel",
        variant: "ghost",
        size: "sm",
        onClick: () => {
          if (draft.length >= MAX_CHANNELS) return;
          draft.push({ id: newId(), name: "", kind: "hls", link: "" });
          rowsEl();
        },
      }),
    );
    const done = own(
      Button({
        label: "Save",
        variant: "accent",
        size: "sm",
        onClick: () => {
          const bad = draft.find((c) => c.name.trim() === "" || detectKind(c.link) === null || (detectKind(c.link) === "hls" && !c.link.trim().startsWith("https://")));
          if (bad !== undefined) {
            problem.textContent = `"${bad.name || "(no name)"}": a channel needs a name and an https stream, a YouTube video or a YouTube channel link.`;
            return;
          }
          channels = draft.map((c) => ({ ...c, name: c.name.trim(), link: c.link.trim(), kind: detectKind(c.link) ?? c.kind }));
          managing = false;
          void save();
          void pick(channels.find((c) => c.id === current?.id) ?? channels[0] ?? null);
        },
      }),
    );
    const cancel = own(Button({ label: "Cancel", variant: "ghost", size: "sm", onClick: () => ((managing = false), render()) }));
    frame.setToolbar([h("span", "brd-tv__title", "Channels")], [add.el, cancel.el, done.el]);
    frame.showEmpty(null);
    body.replaceChildren(list, problem, h("p", "brd-tv__note", "Nothing is bundled: add the streams you watch. Saved on this machine's host."));
  }

  function render(): void {
    if (unmounted) return;
    for (const d of destroyers.splice(0)) d();
    if (managing) renderManage();
    else renderPlayer();
  }

  render();
  void load();
  return {
    unmount() {
      unmounted = true;
      if (timer !== null) clearTimeout(timer);
      for (const d of destroyers.splice(0)) d();
      frame.destroy();
    },
    setVisible() {
      /* nothing polls while hidden */
    },
  };
}
