// SQQ Builder / Reference mount contract used by the Studio right rail and the Help Center (§4.10).
import type { TabMount } from "../shared/env";
import type { SquantClient } from "../shared/squant-client";

export interface SqqEnv {
  readonly client: SquantClient;
  readonly demo: boolean;
  /** Active project (for **Save as…**), if any. */
  projectId(): string | undefined;
  /** Default `as_of` for a new query (the project `as_of`; "now" resolves to the demo instant). */
  defaultAsOf(): string;
  /** Opens the Builder loaded with an SQQ text (Reference → **Open in Builder**). */
  openInBuilder(text: string): void;
  /** Opens the Reference on an entry name (Builder `?` links). */
  openReference(name: string): void;
}

export interface SqqBuilderMount extends TabMount {
  /** Replaces the Builder state with the parsed text (unknown parts kept as raw stages). */
  load(text: string): void;
  /** The emitted SQQ text. */
  text(): string;
  focus(): void;
}

export interface SqqReferenceMount extends TabMount {
  search(query: string): void;
  /** Shows one registry entry (function name) or field id. */
  show(name: string): void;
}
