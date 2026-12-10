// Host-backed C4 user state (batch I): the `UserStateStore` the shell hands every widget
// (`WidgetMountContext.userState`) on a live host, over the host's `user.state` op (Rule S4: QM
// lists, chart drawings, templates and settings become host-owned, shared with WL and GLIB).
// Migration: a key the host does not hold yet is read once from the old localStorage adapter
// (`sentinel.v1.<ns>.<key>`) and copied to the host. While the host is unreachable reads fall back
// to that local copy, and writes also go there, so a panel never loses what the user just did.
import type { UserStateStore } from "../../registry/contracts";
import { createLocalStorageUserState } from "../core/data/user-state";
import { getLogger } from "../../telemetry/logger";
import type { NavApi } from "./api";

const log = getLogger("widgets.nav");

export function createHostUserState(api: Pick<NavApi, "stateGet" | "statePut" | "stateDelete">, local: UserStateStore = createLocalStorageUserState()): UserStateStore {
  return {
    async get(ns, key) {
      let entry;
      try {
        entry = await api.stateGet(ns, key);
      } catch {
        return local.get(ns, key);
      }
      if (entry !== undefined) return entry.value_json;
      const old = await local.get(ns, key);
      if (old === undefined) return undefined;
      try {
        await api.statePut(ns, key, JSON.parse(old) as unknown);
      } catch {
        // not JSON or host refused: keep reading the local copy
      }
      return old;
    },
    async put(ns, key, json) {
      await local.put(ns, key, json);
      try {
        await api.statePut(ns, key, JSON.parse(json) as unknown);
      } catch {
        log.warn("user.state put kept locally", { ns });
      }
    },
    async delete(ns, key) {
      await local.delete(ns, key);
      try {
        await api.stateDelete(ns, key);
      } catch {
        log.warn("user.state delete kept locally", { ns });
      }
    },
  };
}
