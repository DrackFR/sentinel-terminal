// Grid adapter of the monitors pack (SPEC-0021 §4.1): one Perspective table and one <perspective-viewer>
// (Datagrid) on the leased client of the shared SPEC-0020 M2 engine. Rows are small (≤ a few hundred) and
// replaced as columnar objects. The viewer sits in flow inside the grid host; it is loaded and restored only
// through the engine's A6.1 helper (`restoreViewer`), and the pack adds no style, listener or node inside
// the Datagrid's shadow root. A header-click sort is reverted to the widget's own order.
import { getLogger } from "../../../telemetry/logger";
import type { PerspectiveLease } from "../../../ui/engines/perspective";
import { restoreViewer } from "./engine";

const log = getLogger("widgets.monitors");

export const VIEWER_TAG = "perspective-viewer";

export interface PspTableLike {
  replace(data: Record<string, unknown[]>): Promise<void>;
  delete(): Promise<void>;
}

export interface PspClientLike {
  table(schema: Record<string, string>, options: { index: string; name: string }): Promise<PspTableLike>;
}

export interface PspViewerLike extends HTMLElement {
  delete(): Promise<void>;
}

export interface PspGridOptions {
  readonly host: HTMLElement;
  readonly lease: PerspectiveLease;
  readonly tableName: string;
  readonly schema: Readonly<Record<string, string>>;
  readonly index: string;
  /** A Datagrid row click with the clicked row's visible values. */
  readonly onRowClick?: (row: Readonly<Record<string, unknown>>) => void;
}

export interface PspGrid {
  readonly viewer: PspViewerLike;
  /** Replaces every row (columnar, every schema column). */
  replace(columns: Record<string, unknown[]>): Promise<void>;
  /** Restores the viewer with `config` (the `table` field is set here). */
  configure(config: Record<string, unknown>): Promise<void>;
  /** A6.4: removes the viewer at once and stops listening; calls nothing on the viewer or the client. */
  abandon(): void;
  /** Removes the viewer, then deletes the viewer and the table. */
  dispose(): Promise<void>;
}

/** Creates the table and the viewer. Rejects if the engine refuses; the viewer is removed first. */
export async function createPspGrid(opts: PspGridOptions, initial: Record<string, unknown>): Promise<PspGrid> {
  const client = opts.lease.client as unknown as PspClientLike;
  const table = await client.table({ ...opts.schema }, { index: opts.index, name: opts.tableName });
  const viewer = document.createElement(VIEWER_TAG) as unknown as PspViewerLike;
  viewer.className = "mon-grid__viewer";
  // Empty cells stay empty (group header rows show their label only); text columns carry an explicit "—".
  viewer.style.setProperty("--psp-label--null--content", '""');
  opts.host.append(viewer);

  let config: Record<string, unknown> = { ...initial, table: opts.tableName };
  let appliedSort = JSON.stringify(config["sort"] ?? []);
  let disposed = false;
  let reverting = false;

  const onClick = (ev: Event): void => {
    if (disposed) return;
    const row = (ev as CustomEvent<{ row?: Record<string, unknown> } | null>).detail?.row;
    if (row !== undefined && row !== null) opts.onRowClick?.(row);
  };
  const apply = async (): Promise<void> => {
    appliedSort = JSON.stringify(config["sort"] ?? []);
    await restoreViewer(viewer, opts.lease, config);
  };
  const onConfigUpdate = (ev: Event): void => {
    if (disposed || reverting) return;
    let sort: unknown;
    try {
      sort = (ev as CustomEvent<{ getConfig?: () => { sort?: unknown } } | null>).detail?.getConfig?.()?.sort;
    } catch {
      return;
    }
    if (sort === undefined || JSON.stringify(sort) === appliedSort) return;
    reverting = true;
    apply()
      .catch(() => log.warn("monitors grid sort revert failed"))
      .finally(() => {
        reverting = false;
      });
  };
  viewer.addEventListener("perspective-click", onClick);
  viewer.addEventListener("perspective-config-update", onConfigUpdate);
  const detach = (): void => {
    viewer.removeEventListener("perspective-click", onClick);
    viewer.removeEventListener("perspective-config-update", onConfigUpdate);
  };

  try {
    await apply();
  } catch (err) {
    disposed = true;
    detach();
    viewer.remove();
    await viewer.delete().catch(() => undefined);
    await table.delete().catch(() => undefined);
    throw err;
  }

  return {
    viewer,
    replace(columns) {
      return table.replace(columns);
    },
    async configure(next) {
      config = { ...next, table: opts.tableName };
      await apply();
    },
    abandon() {
      if (disposed) return;
      disposed = true;
      detach();
      viewer.remove();
    },
    async dispose() {
      if (disposed) return;
      disposed = true;
      detach();
      viewer.remove();
      try {
        await viewer.delete();
      } catch {
        log.warn("monitors viewer delete failed");
      }
      try {
        await table.delete();
      } catch {
        log.warn("monitors table delete failed");
      }
    },
  };
}
