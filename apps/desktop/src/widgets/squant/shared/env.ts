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
   * Opens a terminal command (e.g. `.FSCORE`) in a new launchpad panel through the mount context's
   * `openFunction` (SPEC-0011 C3) when the shell provides it; otherwise the app shows inside the
   * QNT panel with a Back action.
   */
  openCommand(code: string): void;
}

/** A mounted tab body. */
export interface TabMount {
  setVisible(visible: boolean): void;
  unmount(): void;
}
