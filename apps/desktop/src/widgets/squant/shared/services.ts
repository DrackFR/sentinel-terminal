// App services handed to the Studio chunk group (SPEC-0016 A1.1, GitHub issue 104). `studio/`, `help/`,
// `featured/` and `sqq/` never import `apps/`: the pack entry (`index.ts`) injects a loader that
// imports the `apps` chunk on first use, so the dot-app host and the renderers stay out of the
// Studio chunk and the two can later run in separate processes.
import type { OutputKind, OutputRenderer } from "../apps/contracts";
import type { PickedClient } from "./client";
import type { SquantShell } from "./host";

export type RendererLookup = (kind: OutputKind) => OutputRenderer | undefined;

export interface MountedApp {
  unmount(): void;
  setVisible(visible: boolean): void;
}

export interface AppServices {
  /** Mounts the dot-app host for `shell.invokedCode` (e.g. `.FSCORE`) into `container`. */
  mountApp(container: HTMLElement, shell: SquantShell, client: PickedClient): MountedApp;
  /** The output renderer of a kind (undefined → "renderer unavailable"). */
  readonly findRenderer: RendererLookup;
}

/** Loads the `apps` chunk (memoised by the module loader). */
export type LoadAppServices = () => Promise<AppServices>;
