// The environment the `QNT` panel hands to each of its function tabs (Studio, Help Center,
// Featured). Tabs talk to each other only through these callbacks.
import type { PanelHost } from "../../../ui";
import type { SquantClient } from "./squant-client";

export type QntTab = "studio" | "help" | "featured";
export type HelpSection = "examples" | "guide" | "reference" | "learn";

export interface SquantTabEnv {
  readonly client: SquantClient;
  readonly demo: boolean;
  readonly host: PanelHost | undefined;
  readonly panelId: string;
  /** Switches the QNT function tab (through the Panel Host API). */
  showTab(id: QntTab): void;
  /** Opens the Studio tab on a project, optionally with a notebook open. */
  openInStudio(projectId: string, path?: string): void;
  /** Opens the SQQ Builder in the Studio right rail, optionally loaded with text. */
  openSqqBuilder(initial?: { readonly text: string }): void;
  /** Opens the Help Center on a section, optionally a User Guide article id. */
  openHelp(section: HelpSection, articleId?: string): void;
  /**
   * Opens a terminal command (e.g. `.FSCORE`). The Panel Host API has no "open panel" call yet, so
   * M1 shows the app inside the QNT panel (recorded in the handoff `open_risks`).
   */
  openCommand(code: string): void;
}

/** A mounted tab body. */
export interface TabMount {
  setVisible(visible: boolean): void;
  unmount(): void;
}
