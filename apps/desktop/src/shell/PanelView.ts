// DOM for one tiled panel: standardized header (title, symbol, ticker group,
// freshness badge, close) plus a body hosting either a registered widget or the
// Wave-2 placeholder renderer.
import type { Registry } from "../registry/bootstrap";
import type { WidgetMountContext } from "../registry/contracts";
import { getLogger } from "../telemetry/logger";
import { createFreshnessBadge, type FreshnessMeta, msUntilNextThreshold, updateFreshnessBadge } from "./FreshnessBadge";
import type { LayoutManager, PanelState, TickerGroup } from "./layout";
import { TICKER_GROUPS } from "./layout";

const log = getLogger("panel");

interface Mounted {
  unmount(): void;
  setVisible(visible: boolean): void;
}

export class PanelView {
  readonly element: HTMLElement;
  private readonly titleEl: HTMLElement;
  private readonly symbolEl: HTMLElement;
  private readonly groupBtn: HTMLButtonElement;
  private readonly badge: HTMLElement;
  private readonly body: HTMLElement;
  private mounted: Mounted | undefined;
  /** Canonical command code of the current mount (telemetry only). */
  private mountedCommandCode = "";
  private mountKey = "";
  private rectKey = "";
  private focused: boolean | undefined;
  private lastFreshness = "";
  private lastGroup: TickerGroup | undefined;
  private lastHeader = "";
  /** Bumped before every unmount (remount, identity change, dispose); older mounts' callbacks are ignored. */
  private generation = 0;
  private freshnessTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly panelId: string,
    private readonly layout: LayoutManager,
    private readonly registry: Registry,
  ) {
    const el = document.createElement("section");
    el.className = "panel";
    el.dataset["panelId"] = panelId;
    el.setAttribute("role", "group");

    const header = document.createElement("header");
    header.className = "panel__header";
    this.titleEl = document.createElement("span");
    this.titleEl.className = "panel__title mono";
    this.symbolEl = document.createElement("span");
    this.symbolEl.className = "panel__symbol mono";
    this.groupBtn = document.createElement("button");
    this.groupBtn.type = "button";
    this.groupBtn.className = "panel__group mono";
    this.groupBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const cur = this.layout.getPanel(this.panelId);
      if (cur !== undefined) {
        const next = TICKER_GROUPS[(TICKER_GROUPS.indexOf(cur.group) + 1) % TICKER_GROUPS.length] as TickerGroup;
        this.layout.setGroup(this.panelId, next);
      }
    });
    this.badge = createFreshnessBadge({ code: "L", sourceProvider: "", updatedAtUtc: "" });
    const close = document.createElement("button");
    close.type = "button";
    close.className = "panel__close";
    close.textContent = "x";
    close.setAttribute("aria-label", "Close panel");
    close.addEventListener("click", (ev) => {
      ev.stopPropagation();
      this.layout.closePanel(this.panelId);
    });
    header.append(this.titleEl, this.symbolEl, this.groupBtn, this.badge, close);

    this.body = document.createElement("div");
    this.body.className = "panel__body";
    el.append(header, this.body);
    el.addEventListener("mousedown", () => this.layout.focus(this.panelId));
    this.element = el;
  }

  update(state: PanelState): void {
    const isFocused = this.layout.focusedPanelId === state.id;
    if (isFocused !== this.focused) {
      this.focused = isFocused;
      this.element.classList.toggle("panel--focused", isFocused);
      if (isFocused) {
        this.element.setAttribute("aria-current", "true");
      } else {
        this.element.removeAttribute("aria-current");
      }
    }
    const { x, y, w, h } = state.rect;
    const rectKey = `${x},${y},${w},${h}`;
    if (rectKey !== this.rectKey) {
      this.rectKey = rectKey;
      this.element.style.gridColumn = `${x + 1} / span ${w}`;
      this.element.style.gridRow = `${y + 1} / span ${h}`;
    }
    const headerKey = `${state.title}|${state.symbol ?? ""}`;
    if (headerKey !== this.lastHeader) {
      this.lastHeader = headerKey;
      this.titleEl.textContent = state.title;
      this.symbolEl.textContent = state.symbol ?? "";
    }
    if (state.group !== this.lastGroup) {
      this.lastGroup = state.group;
      this.groupBtn.textContent = state.group === "None" ? "-" : state.group;
      this.groupBtn.dataset["group"] = state.group;
      this.groupBtn.setAttribute("aria-label", `Ticker group ${state.group}`);
    }
    const fKey = `${state.freshness.code}|${state.freshness.sourceProvider}|${state.freshness.updatedAtUtc}|${state.freshness.entitlementNote ?? ""}`;
    if (fKey !== this.lastFreshness) {
      this.lastFreshness = fKey;
      updateFreshnessBadge(this.badge, state.freshness);
      this.armFreshnessTimer();
    } else if (this.freshnessTimer === undefined) {
      this.armFreshnessTimer();
    }
    const key = `${state.commandCode}|${state.invokedCode}|${state.figi ?? ""}|${state.symbol ?? ""}|${state.modifier ?? ""}|${state.group}`;
    if (key !== this.mountKey) {
      this.mountKey = key;
      this.remount(state);
    }
  }

  /** One timer for the next age threshold; re-armed after each transition. */
  private armFreshnessTimer(): void {
    this.clearFreshnessTimer();
    const meta = this.layout.getPanel(this.panelId)?.freshness;
    const delay = meta === undefined ? undefined : msUntilNextThreshold(meta);
    if (delay === undefined) {
      return;
    }
    this.freshnessTimer = setTimeout(() => {
      this.freshnessTimer = undefined;
      const cur = this.layout.getPanel(this.panelId);
      if (cur !== undefined) {
        this.layout.setFreshness(this.panelId, cur.freshness); // re-normalizes against the clock
      }
    }, Math.min(delay, 2_000_000_000));
  }

  private clearFreshnessTimer(): void {
    if (this.freshnessTimer !== undefined) {
      clearTimeout(this.freshnessTimer);
      this.freshnessTimer = undefined;
    }
  }

  /**
   * D5 provenance: invalidates the outgoing mount BEFORE its `unmount()` runs, so a
   * callback fired synchronously from inside `unmount()` (or any time later) can never
   * stamp the old identity's freshness or symbol onto the new mount.
   */
  private unmountCurrent(): void {
    this.generation += 1;
    const old = this.mounted;
    this.mounted = undefined;
    if (old === undefined) {
      return;
    }
    try {
      old.unmount();
    } catch {
      // A faulty widget must not abort the remount; the error text is never logged (S5).
      log.warn("widget unmount threw; remount continues", { panel: this.panelId, commandCode: this.mountedCommandCode });
    }
  }

  private remount(state: PanelState): void {
    this.unmountCurrent();
    this.body.replaceChildren();
    this.generation += 1; // the new mount's own generation
    const gen = this.generation;
    const live = (): boolean => gen === this.generation;
    const ctx: WidgetMountContext = {
      panelId: state.id,
      commandCode: state.commandCode,
      invokedCode: state.invokedCode,
      tickerGroup: state.group,
      dataHub: this.registry.dataHub,
      onFreshnessChange: (meta: FreshnessMeta) => {
        if (live()) this.layout.setFreshness(state.id, meta);
      },
      onNavigateSymbol: (figi, symbolDisplay) => {
        if (live()) this.layout.setSymbol(state.id, figi, symbolDisplay);
      },
    };
    if (state.figi !== undefined) ctx.canonicalFigi = state.figi;
    if (state.symbol !== undefined) ctx.symbolDisplay = state.symbol;
    if (state.modifier !== undefined) ctx.modifier = state.modifier;
    const widget = this.registry.findWidget(state.invokedCode, state.commandCode);
    this.mountedCommandCode = state.commandCode;
    this.mounted = widget !== undefined ? widget.mount(this.body, ctx) : mountPlaceholder(this.body, state, ctx, this.registry.usingMockDataHub);
  }

  setVisible(visible: boolean): void {
    this.mounted?.setVisible(visible);
  }

  dispose(): void {
    this.clearFreshnessTimer();
    this.unmountCurrent(); // callbacks during or after unmount() become no-ops
    this.element.remove();
  }
}

function mountPlaceholder(container: HTMLElement, state: PanelState, ctx: WidgetMountContext, simulate: boolean): Mounted {
  const dl = document.createElement("dl");
  dl.className = "placeholder mono";
  const rows: [string, string][] = [
    ["Command", state.commandCode],
    ["Invoked", state.invokedCode],
    ["Symbol", state.symbol ?? "-"],
    // A symbol without a FIGI awaits verified identity resolution (never a synthetic FIGI live).
    ["FIGI", state.figi ?? (state.symbol !== undefined ? "unresolved" : "n/a")],
    ["Exchange", state.exchange ?? "-"],
    ["Asset class", state.assetClass ?? "-"],
    ["Modifier", state.modifier ?? "-"],
    ["Group", state.group],
  ];
  for (const [k, v] of rows) {
    const dt = document.createElement("dt");
    dt.textContent = k;
    const dd = document.createElement("dd");
    dd.textContent = v;
    dl.append(dt, dd);
  }
  const note = document.createElement("p");
  note.className = "placeholder__note";
  note.textContent = "Placeholder: widget not registered (Wave 4).";
  container.append(dl, note);

  let unsub: (() => Promise<void>) | undefined;
  let disposed = false;
  // S4/D2: only a resolved canonical identity (FIGI) may subscribe through a live DataHub.
  // Identity-less panels (MOST, NASK, ...) subscribe only on the mock path, where the
  // simulated topic exists purely to exercise freshness; otherwise they stay pending/STALE.
  const topic =
    state.figi !== undefined
      ? `market:quote:${state.figi}`
      : simulate
        ? `macro:pit:${state.commandCode.replace(/[^A-Za-z0-9_]/g, "_")}`
        : undefined;
  if (topic !== undefined) {
    void ctx.dataHub
      .subscribeTopic(topic, (_buf, meta) => ctx.onFreshnessChange(meta))
      .then((u) => {
        if (disposed) {
          void u();
        } else {
          unsub = u;
        }
      })
      .catch(() => undefined);
  }
  return {
    unmount() {
      disposed = true;
      if (unsub !== undefined) {
        void unsub();
      }
    },
    setVisible(visible) {
      container.hidden = !visible;
    },
  };
}
