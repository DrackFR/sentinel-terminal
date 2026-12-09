// Linked charts: the pack-local link hub (SPEC-0008 §4.4.3, A2 / audit P-26).
// Pure module: no DOM, no chart library. One module-level instance (`linkHub`) is shared by every
// G / GIP / GIP5 mount of this pack. Only seconds and ranges travel on it (S4).
import type { LinkRange } from "./logic";

/** A chart taking part in linking. Group and toggle are read on every message. */
export interface LinkMember {
  /** The panel's ticker group (`ctx.tickerGroup`); `"None"` or `""` = ungrouped. */
  getGroup(): string;
  /** The per-panel Link toggle. */
  isEnabled(): boolean;
  /** Crosshair second on the shared axis (`linkSec`), or `null` when the pointer left. */
  onCrosshair(sec: number | null): void;
  /** A user-initiated visible range published by a peer. */
  onRange(range: LinkRange): void;
}

export interface LinkHandle {
  publishCrosshair(sec: number | null): void;
  publishRange(range: LinkRange): void;
  /** Idempotent. */
  leave(): void;
}

interface Entry {
  readonly member: LinkMember;
  active: boolean;
}

/** The member's group, or `null` when it is ungrouped or its Link toggle is off. */
function activeGroup(member: LinkMember): string | null {
  if (!member.isEnabled()) return null;
  const g = member.getGroup();
  return g === "" || g === "None" ? null : g;
}

export class LinkHub {
  private readonly entries = new Set<Entry>();
  private readonly ranges = new Map<string, LinkRange>();
  private delivering = false;

  join(member: LinkMember): LinkHandle {
    const entry: Entry = { member, active: true };
    this.entries.add(entry);
    return {
      publishCrosshair: (sec) => {
        this.publish(entry, (m) => m.onCrosshair(sec), undefined);
      },
      publishRange: (range) => {
        const copy: LinkRange = { from: range.from, to: range.to };
        this.publish(entry, (m) => m.onRange(copy), copy);
      },
      leave: () => {
        if (!entry.active) return;
        entry.active = false;
        this.entries.delete(entry);
      },
    };
  }

  /** The last range published by an enabled, grouped member of `group`. */
  lastRange(group: string): LinkRange | undefined {
    return this.ranges.get(group);
  }

  /** Number of joined members (leak checks). */
  memberCount(): number {
    return this.entries.size;
  }

  /** Forgets every member, every recorded range and the delivery guard. Tests only. */
  resetForTests(): void {
    for (const e of this.entries) e.active = false;
    this.entries.clear();
    this.ranges.clear();
    this.delivering = false;
  }

  private publish(sender: Entry, deliver: (m: LinkMember) => void, range: LinkRange | undefined): void {
    // A publish made by a receiver while a message is being delivered is dropped (no loops).
    if (this.delivering || !sender.active) return;
    const group = activeGroup(sender.member);
    if (group === null) return;
    if (range !== undefined) this.ranges.set(group, range);
    this.delivering = true;
    try {
      for (const e of this.entries) {
        if (e === sender || !e.active) continue;
        if (activeGroup(e.member) !== group) continue;
        deliver(e.member);
      }
    } finally {
      this.delivering = false;
    }
  }
}

/** The pack-wide hub shared by every chart mount. */
export const linkHub = new LinkHub();
