// AL notifier (batch F): the data host evaluates alerts; the main window polls the host's alert
// list and announces each newly triggered alert once, as an in-app toast and, when the user has
// granted it, a WebView `Notification` (Tauri has no notification plugin in this build). The
// "seen up to" mark lives in the host (Rule S4) so a restart never repeats or loses an announcement.
import { getLogger } from "../../telemetry/logger";
import { parseEntry, type Alert, type NavApi } from "./api";
import { CONDITION_LABELS } from "./panels";
import "./nav.css";

const log = getLogger("widgets.nav.notifier");

export const SEEN_NS = "alerts.seen";
export const SEEN_KEY = "mark";
export const NOTIFY_POLL_MS = 30_000;

export interface NotifierOptions {
  readonly pollMs?: number;
  readonly toast?: (text: string) => void;
  readonly osNotify?: (title: string, body: string) => void;
  readonly setInterval?: (fn: () => void, ms: number) => number;
  readonly clearInterval?: (id: number) => void;
  /** Opens AL when a toast is clicked. */
  readonly openAlerts?: () => void;
}

export function alertMessage(a: Alert): string {
  const price = a.trigger_price === null ? "—" : a.trigger_price.toLocaleString("en-US", { maximumFractionDigits: 4 });
  const note = a.spec.note === "" ? "" : ` · ${a.spec.note}`;
  return `${a.spec.ticker} ${a.spec.exchange}: ${CONDITION_LABELS[a.spec.condition]} ${a.spec.threshold} hit at ${price}${note}`;
}

/** Alerts triggered after `mark` (ISO time), oldest first. */
export function freshTriggers(alerts: readonly Alert[], mark: string): Alert[] {
  return alerts
    .filter((a) => a.state === "triggered" && a.triggered_at !== null && a.triggered_at > mark)
    .sort((x, y) => (x.triggered_at ?? "").localeCompare(y.triggered_at ?? ""));
}

function defaultToast(openAlerts?: () => void): (text: string) => void {
  return (text) => {
    let box = document.querySelector<HTMLElement>(".nav-toasts");
    if (box === null) {
      box = document.createElement("div");
      box.className = "nav-toasts";
      box.setAttribute("role", "status");
      document.body.append(box);
    }
    const t = document.createElement("div");
    t.className = "nav-toast";
    t.textContent = `Alert · ${text}`;
    t.addEventListener("click", () => {
      t.remove();
      openAlerts?.();
    });
    box.append(t);
    window.setTimeout(() => t.remove(), 12_000);
  };
}

function defaultOsNotify(title: string, body: string): void {
  if (typeof Notification === "undefined") return;
  try {
    if (Notification.permission === "granted") {
      new Notification(title, { body });
    } else if (Notification.permission === "default") {
      void Notification.requestPermission().then((p) => {
        if (p === "granted") new Notification(title, { body });
      });
    }
  } catch {
    // The WebView may not expose notifications: the toast already told the user.
  }
}

export function startAlertNotifier(api: NavApi, opts: NotifierOptions = {}): { stop(): void; tick(): Promise<void> } {
  const toast = opts.toast ?? defaultToast(opts.openAlerts);
  const osNotify = opts.osNotify ?? defaultOsNotify;
  const setI = opts.setInterval ?? ((fn, ms) => window.setInterval(fn, ms));
  const clearI = opts.clearInterval ?? ((id) => window.clearInterval(id));
  let mark: string | undefined;
  let running = false;
  let stopped = false;

  const tick = async (): Promise<void> => {
    if (running || stopped) return;
    running = true;
    try {
      if (mark === undefined) {
        mark = parseEntry<{ v: 1; at: string }>(await api.stateGet(SEEN_NS, SEEN_KEY))?.at;
      }
      const ans = await api.alerts({ action: "list" });
      if (mark === undefined) {
        // First run ever: start from what is already triggered, without a burst of old news.
        const latest = ans.alerts.map((a) => a.triggered_at ?? "").sort().pop() ?? "";
        mark = latest === "" ? "1970-01-01T00:00:00Z" : latest;
        await api.statePut(SEEN_NS, SEEN_KEY, { v: 1, at: mark });
        return;
      }
      const fresh = freshTriggers(ans.alerts, mark);
      if (fresh.length === 0 || stopped) return;
      for (const a of fresh) {
        const text = alertMessage(a);
        toast(text);
        osNotify("Sentinel alert", text);
      }
      mark = fresh[fresh.length - 1]?.triggered_at ?? mark;
      await api.statePut(SEEN_NS, SEEN_KEY, { v: 1, at: mark });
      log.info("alerts announced", { count: fresh.length });
    } catch {
      // Host offline or restarting: try again next tick.
    } finally {
      running = false;
    }
  };

  void tick();
  const id = setI(() => void tick(), opts.pollMs ?? NOTIFY_POLL_MS);
  return {
    stop: () => {
      stopped = true;
      clearI(id);
    },
    tick,
  };
}
