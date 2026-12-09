// Run console (SPEC-0016 §4.3.2 right rail): job/schedule/publish events from `studio.job.*`, level
// filter, timestamps, tracebacks in the code font, copy (write-only clipboard), 5,000-line ring buffer.
import { Button, Segmented, Statement } from "../../../ui";
import { JOB_TOPICS } from "../apps/contracts";
import { Disposer, el } from "../shared/dom";
import type { SquantClient, SquantEvent } from "../shared/squant-client";
import type { TabMount } from "../shared/env";

export type LogLevel = "info" | "warn" | "error";
export interface LogLine {
  readonly ts: string;
  readonly level: LogLevel;
  readonly message: string;
  readonly traceback?: string;
}

export const CONSOLE_CAPACITY = 5000;

/** Fixed-capacity ring buffer of log lines (oldest dropped first). */
export class LogRing {
  private readonly buf: LogLine[] = [];
  constructor(readonly capacity = CONSOLE_CAPACITY) {}
  push(l: LogLine): void {
    this.buf.push(l);
    if (this.buf.length > this.capacity) this.buf.splice(0, this.buf.length - this.capacity);
  }
  lines(): readonly LogLine[] {
    return this.buf;
  }
  get size(): number {
    return this.buf.length;
  }
}

export interface RunConsole extends TabMount {
  log(level: LogLevel, message: string, traceback?: string): void;
  readonly ring: LogRing;
}

const TIME = (iso: string): string => iso.slice(11, 19);
const LEVEL_LABEL: Readonly<Record<LogLevel, string>> = { info: "Info", warn: "Warn", error: "Err" };
const EMPTY: Readonly<Record<"all" | LogLevel, { lead: string; rest: string; size: "sm" }>> = {
  all: { lead: "Nothing logged yet.", rest: "Runs, schedules and publishing report here.", size: "sm" },
  info: { lead: "No info lines.", rest: "Run events appear here as they arrive.", size: "sm" },
  warn: { lead: "No warnings.", rest: "Cancelled runs and notices land here.", size: "sm" },
  error: { lead: "No errors.", rest: "Failed runs show their traceback here.", size: "sm" },
};

export function mountRunConsole(container: HTMLElement, client: SquantClient, now: () => string): RunConsole {
  const d = new Disposer();
  const ring = new LogRing();
  const root = el("div", "sq-console");
  root.dataset["sqPanel"] = "console";
  const bar = el("div", "sq-console__bar");
  let filter: "all" | LogLevel = "all";
  const seg = d.own(
    Segmented({
      items: [
        { id: "all", label: "All" },
        { id: "info", label: "Info" },
        { id: "warn", label: "Warn" },
        { id: "error", label: "Error" },
      ],
      activeId: "all",
      size: "sm",
      onSelect: (id) => {
        filter = id as typeof filter;
        paint();
      },
    }),
  );
  const count = el("span", "sq-console__count");
  const copy = d.own(
    Button({
      label: "Copy",
      icon: "doc",
      variant: "ghost",
      size: "sm",
      onClick: () => {
        const text = visible()
          .map((l) => `${l.ts} ${l.level.toUpperCase()} ${l.message}${l.traceback !== undefined ? `\n${l.traceback}` : ""}`)
          .join("\n");
        // Write-only clipboard from the click gesture; never read.
        void navigator.clipboard?.writeText(text).catch(() => undefined);
      },
    }),
  );
  bar.append(seg.el, count, copy.el);
  const list = el("div", "sq-console__list");
  list.setAttribute("role", "log");
  list.tabIndex = 0;
  root.append(bar, list);
  container.append(root);
  let shown = true;
  let dirty = false;
  let emptyD: { el: HTMLElement; destroy(): void } | undefined;
  d.add(() => emptyD?.destroy());

  const visible = (): readonly LogLine[] => (filter === "all" ? ring.lines() : ring.lines().filter((l) => l.level === filter));
  const paint = (): void => {
    if (!shown) {
      dirty = true;
      return;
    }
    dirty = false;
    const lines = visible();
    // Render the newest 500 lines; the ring keeps 5,000 for copy.
    const tail = lines.slice(-500);
    emptyD?.destroy();
    emptyD = undefined;
    if (tail.length === 0) {
      emptyD = Statement(EMPTY[filter]);
      const box = el("div", "sq-console__empty");
      box.append(emptyD.el);
      list.replaceChildren(box);
    } else {
      list.replaceChildren(
        ...tail.map((l) => {
          const row = el("div", `sq-console__line sq-console__line--${l.level}`);
          row.append(el("span", "sq-console__ts", TIME(l.ts)), el("span", "sq-console__lvl", LEVEL_LABEL[l.level]), el("span", "sq-console__msg", l.message));
          if (l.traceback !== undefined) row.append(el("pre", "sq-code sq-console__tb", l.traceback));
          return row;
        }),
      );
    }
    count.textContent = `${lines.length.toLocaleString("en-US")} line${lines.length === 1 ? "" : "s"}`;
    list.scrollTop = list.scrollHeight;
  };

  const log = (level: LogLevel, message: string, traceback?: string): void => {
    ring.push({ ts: now(), level, message, ...(traceback !== undefined ? { traceback } : {}) });
    paint();
  };

  const onEvent = (e: SquantEvent): void => {
    const p = (e.payload ?? {}) as Record<string, unknown>;
    const run = typeof p["run_id"] === "string" ? `[${p["run_id"]}] ` : "";
    if (e.topic === JOB_TOPICS.log) {
      const lvl = p["level"] === "warn" || p["level"] === "error" ? p["level"] : "info";
      log(lvl, `${run}${String(p["message"] ?? "")}`, typeof p["traceback"] === "string" ? p["traceback"] : undefined);
    } else if (e.topic === JOB_TOPICS.finished) {
      const status = String(p["status"] ?? "");
      log(status === "error" ? "error" : status === "cancelled" ? "warn" : "info", `${run}finished: ${status}`, typeof p["error"] === "string" ? p["error"] : undefined);
    } else if (e.topic === JOB_TOPICS.started) {
      log("info", `${run}started ${String(p["name"] ?? "")}`);
    } else if (e.topic.startsWith("studio.schedule.") || e.topic.startsWith("studio.publish.")) {
      log("info", `${e.topic} ${run}`);
    }
  };
  let unsub: (() => Promise<void>) | undefined;
  let gone = false;
  void client.events(onEvent).then((u) => {
    if (gone) void u();
    else unsub = u;
  });

  return {
    ring,
    log,
    setVisible(v) {
      shown = v;
      root.hidden = !v;
      if (v && dirty) paint();
    },
    unmount() {
      gone = true;
      if (unsub !== undefined) void unsub();
      d.dispose();
      root.remove();
    },
  };
}
