// WS bridge (batch F): the main shell registers its workspace here so the WS panel can snapshot
// the current tabs and load a saved workspace in place. Absent in a detached window and in tests
// that do not mount a shell; WS then says so instead of guessing.
import type { PersistedWorkspaceV1 } from "./persistence";

export interface WorkspaceBridge {
  /** The current workspace (tabs, pages, panels; never secrets). */
  snapshot(): PersistedWorkspaceV1;
  /** Replaces every tab with the saved workspace's tabs; false when it holds none. */
  apply(ws: PersistedWorkspaceV1): boolean;
  /** Batch I (FAV, RTN, GLIB, MKT): runs one command line as if typed in the command bar; the
   *  error message on failure. */
  execute?(line: string): string | undefined;
}

let current: WorkspaceBridge | undefined;

export function registerWorkspaceBridge(bridge: WorkspaceBridge | undefined): void {
  current = bridge;
}

export function getWorkspaceBridge(): WorkspaceBridge | undefined {
  return current;
}
