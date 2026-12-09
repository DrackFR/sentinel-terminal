// Crosshair / visible-range sync between charts of one app (renderer option `sync: "<group>"`).
// A tiny module-level bus scoped per app root (`container.closest(".sq-app")`), so two panels
// showing the same app never cross-talk; without an app root a chart simply does not sync.
// Members receive what the others publish, never their own messages.

export interface SyncHandlers {
  /** Crosshair moved to `time` (epoch seconds) in another chart, or left it (undefined). */
  crosshair(time: number | undefined): void;
  /** Another chart (with `bars` bars) scrolled/zoomed to the logical range [from, to]. */
  range(from: number, to: number, bars: number): void;
}

export interface SyncLink {
  crosshair(time: number | undefined): void;
  range(from: number, to: number, bars: number): void;
  leave(): void;
}

const scopes = new WeakMap<Element, Map<string, Set<SyncHandlers>>>();

/** Number of members of a sync group under `scope` (tests). */
export function syncMembers(scope: Element, group: string): number {
  return scopes.get(scope)?.get(group)?.size ?? 0;
}

export function joinSync(container: HTMLElement, group: string, handlers: SyncHandlers): SyncLink | undefined {
  const scope = container.closest(".sq-app");
  if (scope === null || group === "") return undefined;
  let groups = scopes.get(scope);
  if (groups === undefined) {
    groups = new Map();
    scopes.set(scope, groups);
  }
  let members = groups.get(group);
  if (members === undefined) {
    members = new Set();
    groups.set(group, members);
  }
  members.add(handlers);
  const set = members;
  const map = groups;
  const others = (): SyncHandlers[] => [...set].filter((m) => m !== handlers);
  return {
    crosshair(time) {
      for (const m of others()) m.crosshair(time);
    },
    range(from, to, bars) {
      for (const m of others()) m.range(from, to, bars);
    },
    leave() {
      set.delete(handlers);
      if (set.size === 0) map.delete(group);
    },
  };
}
