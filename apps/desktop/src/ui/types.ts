// Shared UI kit types (SPEC-0020 §4.12).

/** Every kit component returns this handle. */
export interface UiComponent<P> {
  readonly el: HTMLElement;
  update(next: Partial<P>): void;
  destroy(): void;
}

export type Tone = "neutral" | "accent" | "up" | "down" | "warn";

/** Small DOM factory used across the kit: element with class names and optional text. */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (className !== undefined && className !== "") {
    el.className = className;
  }
  if (text !== undefined) {
    el.textContent = text;
  }
  return el;
}

/** Tracks event listeners so `destroy()` removes every one of them. */
export class Listeners {
  private readonly items: (() => void)[] = [];

  on<E extends Event = Event>(target: EventTarget, type: string, fn: (ev: E) => void, opts?: AddEventListenerOptions | boolean): void {
    const listener = fn as EventListener;
    target.addEventListener(type, listener, opts);
    this.items.push(() => target.removeEventListener(type, listener, opts));
  }

  add(dispose: () => void): void {
    this.items.push(dispose);
  }

  get size(): number {
    return this.items.length;
  }

  clear(): void {
    for (const d of this.items.splice(0)) {
      d();
    }
  }
}
