// Cross-window transport of the appearance engine (Rule S4): a change is broadcast by Rust
// (`broadcast_appearance`, through `DataHubClient.executeControlCommand`, so `src/shell/**` never imports
// `src/ipc/**`) and every window listens to the Rust event `sentinel:appearance-changed`. Outside Tauri there is
// no other window, so no transport.
import { isTauri } from "@tauri-apps/api/core";
import type { AppearanceEvent, AppearanceTransport } from "../appearance";
import type { DataHubClient } from "../registry/contracts";
import { getLogger } from "../telemetry/logger";

const log = getLogger("appearance");

export const EVENT_APPEARANCE = "sentinel:appearance-changed";

function runningInTauri(): boolean {
  try {
    return isTauri();
  } catch {
    return false;
  }
}

export function createAppearanceTransport(dataHub: DataHubClient, windowId: string): AppearanceTransport | undefined {
  if (!runningInTauri()) return undefined;
  return {
    windowId,
    broadcast: (event) => dataHub.executeControlCommand<void>("broadcast_appearance", { event }).then(() => undefined),
    listen(handler) {
      let active = true;
      let off: (() => void) | undefined;
      void import("@tauri-apps/api/event")
        .then(({ listen }) => listen<AppearanceEvent>(EVENT_APPEARANCE, (ev) => active && handler(ev.payload)))
        .then((fn) => {
          if (!active) fn();
          else off = fn;
        })
        .catch(() => log.warn("appearance event listen failed"));
      return () => {
        active = false;
        off?.();
        off = undefined;
      };
    },
  };
}
