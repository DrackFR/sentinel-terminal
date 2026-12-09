// Test environment for the canvas renderers (not a test file). jsdom has no 2D context and no
// layout: this installs a COUNTING 2D-context stub, fixed plot sizes, a controllable
// ResizeObserver and requestAnimationFrame, and counters for forced layout reads, so tests assert
// deterministic work done (SPEC-0016 A1.1 P-6) instead of wall-clock time.

export const W = 720;
export const H = 280;

/** Context methods that put pixels on the canvas (the "draw calls"). */
const DRAW_METHODS: ReadonlySet<string> = new Set(["fill", "stroke", "fillRect", "strokeRect", "fillText", "strokeText", "drawImage"]);

export interface Counters {
  /** Every context method call. */
  calls: number;
  /** Draw calls (fill, stroke, fillRect, strokeRect, fillText, …). */
  draws: number;
  /** Paint passes (`clearRect` of the whole surface starts each one). */
  passes: number;
  /** Calls per context method. */
  byMethod: Map<string, number>;
  /** Strings painted with fillText. */
  texts: string[];
  /** getBoundingClientRect calls. */
  rectReads: number;
  /** offsetWidth/Height/Top/Left reads. */
  offsetReads: number;
  /** clientWidth/Height reads. */
  clientReads: number;
}

export const counters: Counters = { calls: 0, draws: 0, passes: 0, byMethod: new Map(), texts: [], rectReads: 0, offsetReads: 0, clientReads: 0 };

export function resetCounters(): void {
  counters.calls = 0;
  counters.draws = 0;
  counters.passes = 0;
  counters.byMethod = new Map();
  counters.texts = [];
  counters.rectReads = 0;
  counters.offsetReads = 0;
  counters.clientReads = 0;
}

function bump(name: string): void {
  counters.calls += 1;
  counters.byMethod.set(name, (counters.byMethod.get(name) ?? 0) + 1);
  if (DRAW_METHODS.has(name)) counters.draws += 1;
  if (name === "clearRect") counters.passes += 1;
}

export function fakeContext(): CanvasRenderingContext2D {
  const target: Record<string, unknown> = {
    measureText: (t: string) => ({ width: t.length * 6 }),
    createLinearGradient: () => ({ addColorStop: () => undefined }),
    fillText: (t: unknown) => {
      bump("fillText");
      counters.texts.push(String(t));
    },
  };
  return new Proxy(target, {
    get(t, prop: string) {
      if (prop in t) return t[prop];
      return (..._args: unknown[]) => {
        bump(prop);
      };
    },
    set(t, prop: string, v) {
      t[prop] = v;
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
}

export let liveObservers = 0;
export let observed = 0;
export const observers: FakeRO[] = [];
export class FakeRO {
  private targets = new Set<Element>();
  constructor(private readonly cb: ResizeObserverCallback) {
    liveObservers += 1;
    observers.push(this);
  }
  observe(t: Element): void {
    if (!this.targets.has(t)) observed += 1;
    this.targets.add(t);
  }
  unobserve(t: Element): void {
    if (this.targets.delete(t)) observed -= 1;
  }
  disconnect(): void {
    observed -= this.targets.size;
    this.targets.clear();
    liveObservers -= 1;
  }
  fire(): void {
    if (this.targets.size > 0) this.cb([], this as unknown as ResizeObserver);
  }
}

let frameId = 0;
export const frames = new Map<number, FrameRequestCallback>();

/** Runs every pending animation frame callback (synchronously). */
export function flushFrames(): void {
  const list = [...frames.values()];
  frames.clear();
  for (const cb of list) cb(0);
}

/** Fires every live ResizeObserver (as a layout change would). */
export function fireResize(): void {
  for (const o of observers) o.fire();
}

/** Installs the stubs; returns the restore function. */
export function installRendererEnv(): () => void {
  const restore: (() => void)[] = [];
  const proto = HTMLCanvasElement.prototype as unknown as { getContext: unknown };
  const orig = proto.getContext;
  proto.getContext = function getContext() {
    return fakeContext();
  };
  restore.push(() => (proto.getContext = orig));
  const define = (target: object, prop: string, get: () => unknown): void => {
    const desc = Object.getOwnPropertyDescriptor(target, prop);
    Object.defineProperty(target, prop, { configurable: true, get });
    restore.push(() => {
      if (desc !== undefined) Object.defineProperty(target, prop, desc);
      else delete (target as Record<string, unknown>)[prop];
    });
  };
  define(HTMLElement.prototype, "clientWidth", () => {
    counters.clientReads += 1;
    return W;
  });
  define(HTMLElement.prototype, "clientHeight", () => {
    counters.clientReads += 1;
    return H;
  });
  for (const prop of ["offsetWidth", "offsetHeight", "offsetTop", "offsetLeft"])
    define(HTMLElement.prototype, prop, () => {
      counters.offsetReads += 1;
      return prop === "offsetWidth" ? W : prop === "offsetHeight" ? H : 0;
    });
  const rect = Element.prototype.getBoundingClientRect;
  Element.prototype.getBoundingClientRect = function getBoundingClientRect(this: Element) {
    counters.rectReads += 1;
    return rect.call(this);
  };
  restore.push(() => (Element.prototype.getBoundingClientRect = rect));
  const g = globalThis as unknown as Record<string, unknown>;
  const ro = g["ResizeObserver"];
  g["ResizeObserver"] = FakeRO;
  restore.push(() => (g["ResizeObserver"] = ro));
  const raf = g["requestAnimationFrame"];
  const caf = g["cancelAnimationFrame"];
  g["requestAnimationFrame"] = (cb: FrameRequestCallback) => {
    frames.set(++frameId, cb);
    return frameId;
  };
  g["cancelAnimationFrame"] = (id: number) => frames.delete(id);
  restore.push(() => {
    g["requestAnimationFrame"] = raf;
    g["cancelAnimationFrame"] = caf;
  });
  return () => {
    for (const r of restore.splice(0).reverse()) r();
  };
}
