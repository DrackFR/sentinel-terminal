// Test helpers (not a test file): shell construction and key dispatch.
import { buildRegistry } from "../registry/bootstrap";
import { Shell, type ShellOptions } from "../shell/Shell";
import type { PresetId } from "../shell/layout";
import { createMemoryPersistence } from "../shell/persistence";

export interface Harness {
  shell: Shell;
  root: HTMLElement;
  clock: { t: number };
  key(init: KeyboardEventInit & { key: string }, target?: EventTarget): KeyboardEvent;
  open(line: string): void;
  destroy(): void;
}

export function makeShell(preset: PresetId = "32:9", extra: Partial<ShellOptions> = {}): Harness {
  document.body.replaceChildren();
  const root = document.createElement("div");
  document.body.append(root);
  const clock = { t: 1000 };
  const shell = new Shell(root, {
    registry: buildRegistry({}, {}),
    preset,
    now: () => clock.t,
    persistence: createMemoryPersistence(),
    clock: false,
    autosave: false,
    ...extra,
  });
  return {
    shell,
    root,
    clock,
    key(init, target = document.body) {
      const ev = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
      target.dispatchEvent(ev);
      return ev;
    },
    open(line) {
      const err = shell.executeInput(line);
      if (err !== undefined) {
        throw new Error(err);
      }
    },
    destroy() {
      shell.destroy();
      root.remove();
    },
  };
}
