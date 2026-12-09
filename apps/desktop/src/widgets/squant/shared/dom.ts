// Small DOM helpers for the SQuant pack: elements are built with DOM APIs and `textContent` only.

/** Element with class names and optional text. */
export function el<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className !== undefined && className !== "") node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Tracks disposers (listeners, observers, child components) so `dispose()` releases every one. */
export class Disposer {
  private items: (() => void)[] = [];
  private done = false;

  on<E extends Event = Event>(target: EventTarget, type: string, fn: (ev: E) => void, opts?: AddEventListenerOptions | boolean): void {
    const listener = fn as EventListener;
    target.addEventListener(type, listener, opts);
    this.add(() => target.removeEventListener(type, listener, opts));
  }

  add(dispose: () => void): void {
    if (this.done) {
      dispose();
      return;
    }
    this.items.push(dispose);
  }

  /** Adds a kit component (anything with `destroy()`), returning it. */
  own<T extends { destroy(): void }>(c: T): T {
    this.add(() => c.destroy());
    return c;
  }

  get size(): number {
    return this.items.length;
  }

  get disposed(): boolean {
    return this.done;
  }

  dispose(): void {
    this.done = true;
    for (const d of this.items.splice(0).reverse()) {
      try {
        d();
      } catch {
        // One failing disposer must not keep the others alive.
      }
    }
  }
}

/** Button-like keyboard activation (Enter / Space) for non-button elements with role="button". */
export function activateOnKey(node: HTMLElement, fn: () => void, d: Disposer): void {
  d.on<KeyboardEvent>(node, "keydown", (ev) => {
    if (ev.key === "Enter" || ev.key === " ") {
      ev.preventDefault();
      fn();
    }
  });
}

/** A section label (11px uppercase, faint). */
export function label(text: string, className = "sq-label"): HTMLElement {
  return el("div", className, text);
}
