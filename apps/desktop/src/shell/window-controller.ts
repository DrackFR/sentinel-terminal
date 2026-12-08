// Window controls for the custom titlebar (SPEC-0020 §4.2). Inside Tauri the calls go to the
// current window (resolved lazily); in a plain browser (Vite dev, vitest, Playwright) every
// method is a no-op. Errors are caught and logged with the operation name only.
import { isTauri } from "@tauri-apps/api/core";
import { getLogger } from "../telemetry/logger";

const log = getLogger("window");

export interface WindowController {
  /** True only inside Tauri. */
  readonly native: boolean;
  startDragging(): Promise<void>;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<void>;
  close(): Promise<void>;
  isMaximized(): Promise<boolean>;
}

interface NativeWindow {
  startDragging(): Promise<void>;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<void>;
  close(): Promise<void>;
  isMaximized(): Promise<boolean>;
}

/** The browser controller: renders identically, does nothing. */
export function createBrowserWindowController(): WindowController {
  const done = (): Promise<void> => Promise.resolve();
  return {
    native: false,
    startDragging: done,
    minimize: done,
    toggleMaximize: done,
    close: done,
    isMaximized: () => Promise.resolve(false),
  };
}

function runningInTauri(): boolean {
  try {
    return isTauri();
  } catch {
    return false;
  }
}

export function createWindowController(): WindowController {
  if (!runningInTauri()) {
    return createBrowserWindowController();
  }
  let current: Promise<NativeWindow> | undefined;
  const win = (): Promise<NativeWindow> => {
    current ??= import("@tauri-apps/api/window").then((m) => m.getCurrentWindow() as NativeWindow);
    return current;
  };
  const call = <T>(operation: keyof NativeWindow, fallback: T): Promise<T> =>
    win()
      .then((w) => (w[operation] as () => Promise<T>).call(w))
      .catch(() => {
        log.warn("window operation failed", { operation });
        return fallback;
      });
  return {
    native: true,
    startDragging: () => call("startDragging", undefined),
    minimize: () => call("minimize", undefined),
    toggleMaximize: () => call("toggleMaximize", undefined),
    close: () => call("close", undefined),
    isMaximized: () => call("isMaximized", false),
  };
}
