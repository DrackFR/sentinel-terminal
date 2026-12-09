import { afterEach, describe, expect, it } from "vitest";
import { LinkHub, linkHub } from "../chart/link/hub";
import type { LinkHandle, LinkMember } from "../chart/link/hub";
import type { LinkRange } from "../chart/link/logic";
import { dayMid, linkSec, nearestIndex } from "../chart/link/logic";

interface Probe {
  group: string;
  enabled: boolean;
  crosshairs: (number | null)[];
  ranges: LinkRange[];
  onCrosshair?: (sec: number | null) => void;
  onRange?: (r: LinkRange) => void;
  handle: LinkHandle;
}

function probe(hub: LinkHub, group: string, enabled = true): Probe {
  const p = { group, enabled, crosshairs: [], ranges: [] } as unknown as Probe;
  const member: LinkMember = {
    getGroup: () => p.group,
    isEnabled: () => p.enabled,
    onCrosshair: (sec) => {
      p.crosshairs.push(sec);
      p.onCrosshair?.(sec);
    },
    onRange: (r) => {
      p.ranges.push(r);
      p.onRange?.(r);
    },
  };
  p.handle = hub.join(member);
  return p;
}

afterEach(() => {
  linkHub.resetForTests();
});

describe("LinkHub (§4.4.3)", () => {
  it("exports one module-level instance", () => {
    expect(linkHub).toBeInstanceOf(LinkHub);
  });

  it("never echoes a message to its sender", () => {
    const a = probe(linkHub, "A");
    const b = probe(linkHub, "A");
    a.handle.publishCrosshair(100);
    a.handle.publishRange({ from: 1, to: 2 });
    a.handle.publishCrosshair(null);
    expect(a.crosshairs).toEqual([]);
    expect(a.ranges).toEqual([]);
    expect(b.crosshairs).toEqual([100, null]);
    expect(b.ranges).toEqual([{ from: 1, to: 2 }]);
  });

  it("only delivers within the sender's group", () => {
    const a1 = probe(linkHub, "A");
    const a2 = probe(linkHub, "A");
    const b1 = probe(linkHub, "B");
    a1.handle.publishCrosshair(5);
    expect(a2.crosshairs).toEqual([5]);
    expect(b1.crosshairs).toEqual([]);
  });

  it("None and '' members are isolated from each other and record no range", () => {
    const n1 = probe(linkHub, "None");
    const n2 = probe(linkHub, "None");
    const e1 = probe(linkHub, "");
    const e2 = probe(linkHub, "");
    for (const p of [n1, n2, e1, e2]) {
      p.handle.publishCrosshair(1);
      p.handle.publishRange({ from: 1, to: 2 });
    }
    for (const p of [n1, n2, e1, e2]) {
      expect(p.crosshairs).toEqual([]);
      expect(p.ranges).toEqual([]);
    }
    expect(linkHub.lastRange("None")).toBeUndefined();
    expect(linkHub.lastRange("")).toBeUndefined();
  });

  it("a disabled member neither sends nor receives and does not move lastRange", () => {
    const a = probe(linkHub, "A");
    const off = probe(linkHub, "A", false);
    a.handle.publishRange({ from: 10, to: 20 });
    a.handle.publishCrosshair(7);
    expect(off.ranges).toEqual([]);
    expect(off.crosshairs).toEqual([]);
    expect(linkHub.lastRange("A")).toEqual({ from: 10, to: 20 });

    off.handle.publishRange({ from: 30, to: 40 });
    off.handle.publishCrosshair(8);
    expect(a.ranges).toEqual([]);
    expect(a.crosshairs).toEqual([]);
    expect(linkHub.lastRange("A")).toEqual({ from: 10, to: 20 });

    // Turning the toggle back on takes effect on the next message.
    off.enabled = true;
    a.handle.publishCrosshair(9);
    expect(off.crosshairs).toEqual([9]);
  });

  it("lastRange records the last range of an enabled grouped member, per group", () => {
    const a = probe(linkHub, "A");
    const b = probe(linkHub, "B");
    expect(linkHub.lastRange("A")).toBeUndefined();
    a.handle.publishRange({ from: 1, to: 2 });
    a.handle.publishRange({ from: 3, to: 4 });
    b.handle.publishRange({ from: 5, to: 6 });
    expect(linkHub.lastRange("A")).toEqual({ from: 3, to: 4 });
    expect(linkHub.lastRange("B")).toEqual({ from: 5, to: 6 });
    // A crosshair never moves lastRange.
    a.handle.publishCrosshair(99);
    expect(linkHub.lastRange("A")).toEqual({ from: 3, to: 4 });
  });

  it("lastRange keeps its own copy of the published range", () => {
    const a = probe(linkHub, "A");
    const r = { from: 1, to: 2 };
    a.handle.publishRange(r);
    r.from = 100;
    expect(linkHub.lastRange("A")).toEqual({ from: 1, to: 2 });
  });

  it("a group change takes effect on the next message", () => {
    const x = probe(linkHub, "A");
    const a = probe(linkHub, "A");
    const b = probe(linkHub, "B");
    x.handle.publishCrosshair(1);
    expect(a.crosshairs).toEqual([1]);
    expect(b.crosshairs).toEqual([]);

    x.group = "B";
    x.handle.publishCrosshair(2);
    x.handle.publishRange({ from: 3, to: 4 });
    expect(a.crosshairs).toEqual([1]);
    expect(b.crosshairs).toEqual([2]);
    expect(b.ranges).toEqual([{ from: 3, to: 4 }]);
    expect(linkHub.lastRange("B")).toEqual({ from: 3, to: 4 });
    expect(linkHub.lastRange("A")).toBeUndefined();

    // Receiver side too: a moves to B and now hears x.
    a.group = "B";
    x.handle.publishCrosshair(5);
    expect(a.crosshairs).toEqual([1, 5]);

    // Moving to None isolates at once.
    a.group = "None";
    x.handle.publishCrosshair(6);
    expect(a.crosshairs).toEqual([1, 5]);
  });

  it("a receiver that re-publishes is dropped, so each peer receives once", () => {
    const peers = [probe(linkHub, "A"), probe(linkHub, "A"), probe(linkHub, "A")];
    for (const p of peers) {
      p.onCrosshair = (sec) => p.handle.publishCrosshair(sec === null ? null : sec + 1);
      p.onRange = (r) => p.handle.publishRange({ from: r.from + 1, to: r.to + 1 });
    }
    const sender = peers[0] as Probe;
    sender.handle.publishCrosshair(10);
    sender.handle.publishRange({ from: 1, to: 2 });
    expect(sender.crosshairs).toEqual([]);
    expect(sender.ranges).toEqual([]);
    for (const p of peers.slice(1)) {
      expect(p.crosshairs).toEqual([10]);
      expect(p.ranges).toEqual([{ from: 1, to: 2 }]);
    }
    // Dropped re-publishes do not move lastRange either.
    expect(linkHub.lastRange("A")).toEqual({ from: 1, to: 2 });
  });

  it("a throwing handler releases the guard: the second publish also throws", () => {
    const a = probe(linkHub, "A");
    const b = probe(linkHub, "A");
    const boom = new Error("boom");
    b.onCrosshair = () => {
      throw boom;
    };
    expect(() => a.handle.publishCrosshair(1)).toThrow(boom);
    expect(() => a.handle.publishCrosshair(2)).toThrow(boom);
    expect(b.crosshairs).toEqual([1, 2]);

    // And other members can still publish normally once the handler stops throwing.
    delete b.onCrosshair;
    b.handle.publishCrosshair(3);
    expect(a.crosshairs).toEqual([3]);
    a.handle.publishCrosshair(4);
    expect(b.crosshairs).toEqual([1, 2, 4]);
  });

  it("leave() is idempotent and removes the member at once", () => {
    const a = probe(linkHub, "A");
    const b = probe(linkHub, "A");
    const c = probe(linkHub, "A");
    expect(linkHub.memberCount()).toBe(3);
    b.handle.leave();
    b.handle.leave();
    expect(linkHub.memberCount()).toBe(2);
    a.handle.publishCrosshair(1);
    expect(b.crosshairs).toEqual([]);
    expect(c.crosshairs).toEqual([1]);
    // A left member's publishes are ignored.
    b.handle.publishCrosshair(2);
    b.handle.publishRange({ from: 1, to: 2 });
    expect(a.crosshairs).toEqual([]);
    expect(linkHub.lastRange("A")).toBeUndefined();
    // Leaving during delivery is safe.
    c.onCrosshair = () => c.handle.leave();
    a.handle.publishCrosshair(3);
    expect(linkHub.memberCount()).toBe(1);
  });

  it("20 join/leave cycles leave no member behind", () => {
    const keep = probe(linkHub, "A");
    for (let i = 0; i < 20; i++) probe(linkHub, "A").handle.leave();
    expect(linkHub.memberCount()).toBe(1);
    keep.handle.leave();
    expect(linkHub.memberCount()).toBe(0);
  });

  it("separate hub instances do not share members", () => {
    const other = new LinkHub();
    const a = probe(linkHub, "A");
    const b = probe(other, "A");
    a.handle.publishCrosshair(1);
    expect(b.crosshairs).toEqual([]);
  });
});

describe("LinkHub performance (§5)", () => {
  it("one crosshair message to 11 linked charts (delivery + nearestIndex over 1,700 daily bars) < 1 ms", { retry: 1 }, () => {
    const base = Date.UTC(2020, 0, 1) / 1000;
    const N = 1700;
    const RECEIVERS = 11;
    const own: Float64Array[] = [];
    const picked = new Int32Array(RECEIVERS);
    for (let r = 0; r < RECEIVERS; r++) {
      // Shift each chart's history so receivers do not share one array.
      own.push(Float64Array.from({ length: N }, (_, i) => base + (i + r) * 86_400 + 43_200));
    }
    const handles: LinkHandle[] = [];
    for (let r = 0; r < RECEIVERS; r++) {
      const times = own[r] as Float64Array;
      handles.push(
        linkHub.join({
          getGroup: () => "A",
          isEnabled: () => true,
          onCrosshair: (sec) => {
            picked[r] = sec === null ? -1 : nearestIndex(times, dayMid(sec));
          },
          onRange: () => undefined,
        }),
      );
    }
    const sender = linkHub.join({
      getGroup: () => "A",
      isEnabled: () => true,
      onCrosshair: () => undefined,
      onRange: () => undefined,
    });
    // Unrelated panels in other groups take part in the scan but receive nothing.
    for (const g of ["B", "None"]) {
      linkHub.join({ getGroup: () => g, isEnabled: () => true, onCrosshair: () => undefined, onRange: () => undefined });
    }

    const secAt = (k: number): number => linkSec(base + ((k * 37) % N) * 86_400, "D");
    for (let k = 0; k < 2000; k++) sender.publishCrosshair(secAt(k)); // warm-up

    const RUNS = 401;
    const BATCH = 50;
    const singles: number[] = [];
    const batched: number[] = [];
    for (let run = 0; run < RUNS; run++) {
      const s = secAt(run);
      const t0 = performance.now();
      sender.publishCrosshair(s);
      singles.push(performance.now() - t0);
      const t1 = performance.now();
      for (let k = 0; k < BATCH; k++) sender.publishCrosshair(secAt(run + k));
      batched.push((performance.now() - t1) / BATCH);
    }
    const sorted = (xs: number[]): number[] => [...xs].sort((x, y) => x - y);
    const q = (xs: number[], p: number): number => sorted(xs)[Math.min(xs.length - 1, Math.floor(p * xs.length))] as number;
    const medianSingle = q(singles, 0.5);
    const p95Single = q(singles, 0.95);
    const medianBatched = q(batched, 0.5);

    // Every receiver found the expected bar for the last message.
    const lastSec = secAt(RUNS - 1 + BATCH - 1);
    for (let r = 0; r < RECEIVERS; r++) {
      expect(picked[r]).toBe(nearestIndex(own[r] as Float64Array, dayMid(lastSec)));
    }

    // eslint-disable-next-line no-console
    console.info(
      `[perf] link hub: 1 crosshair -> ${RECEIVERS} charts x ${N} bars: median ${medianSingle.toFixed(4)} ms, ` +
        `p95 ${p95Single.toFixed(4)} ms, batched mean-per-message median ${medianBatched.toFixed(5)} ms (budget < 1 ms)`,
    );
    expect(medianSingle).toBeLessThan(1);
    expect(medianBatched).toBeLessThan(1);
  });
});
