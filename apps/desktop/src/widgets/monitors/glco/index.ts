// GLCO / CO: global commodities (SPEC-0021 §4.5, Amendment A3). One table grouped Energy, Metals,
// Agriculture, Livestock, fed by the host's `mkt.index_snapshot` (universe `GLCO.DEFAULT`): front-month
// futures from a personal-use source when it is on, FRED spot closes for WTI, Brent and Henry Hub otherwise.
// Spreads need the futures curve (licensed, BYOK) and show "—" with that statement.
import type { WidgetMountContext } from "../../../registry/contracts";
import { DataTable, type Column } from "../../../ui/DataTable";
import { Segmented } from "../../../ui/Segmented";
import { Statement } from "../../../ui/Statement";
import { h } from "../../../ui/types";
import { DATASET_INDEX_SNAPSHOT, decodeIndexSnapshot, queryUniverseDataset, type IndexSnapshotRow } from "../data/datasets";
import { withDemoFallback } from "../data/demo";
import { GLCO_DEFAULT } from "../data/universes/glco";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, NOT_KNOWN_AS_OF, PERSONAL_USE_LABEL, reasonText } from "../shared/panel";
import { GLCO_MODES, fmtPrice, glcoColumns, glcoRows, glcoSourceText, type GlcoMode, type GlcoRow } from "./model";

export const GLCO_HOST_LEAD = "Commodity prices are unavailable.";
export const GLCO_OFF_LEAD = "No commodity source is on.";
export const GLCO_OFF_REST = "Turn on personal-use sources in Settings for front-month futures, or add a FRED key for WTI, Brent and Henry Hub spot.";
export const GLCO_SPREADS_LEAD = "Spreads need the futures curve.";
export const GLCO_SPREADS_REST = "Add a BYOK futures provider in KEYS; front-month levels stay in Performance.";
export const GLCO_POLL_MS = 30_000;
export const GLCO_REFRESH_POLL_MS = 2_000;

export function mountGlco(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = withDemoFallback(ctx.dataHub);
  const frame = createMonitorFrame(container, ctx, { className: "mon-glco", label: "Global commodities" });
  let mode: GlcoMode = "performance";
  let byId = new Map<string, IndexSnapshotRow>();
  let loaded = false;
  let demo = false;
  let refreshing = false;
  let hostError: string | null = null;
  let selected: string | undefined;
  let unmounted = false;

  const modes = Segmented({
    items: GLCO_MODES.map((m) => ({ id: m.id, label: m.label })),
    activeId: mode,
    size: "sm",
    onSelect: (id) => {
      mode = id as GlcoMode;
      render();
    },
  });
  frame.setToolbar([modes.el]);

  const note = h("div", "mon-note");
  const noteText = Statement({ lead: GLCO_SPREADS_LEAD, rest: GLCO_SPREADS_REST, size: "sm" });
  note.append(noteText.el);
  const tableHost = h("div", "mon-table");
  frame.content.append(note, tableHost);

  const dataColumns = (): Column<GlcoRow>[] =>
    glcoColumns(mode).map((c) => ({
      id: c.id,
      header: c.header,
      align: c.align,
      width: c.width,
      value: c.value,
      render: (r: GlcoRow) => h("span", "", c.text(r)),
      ...(c.tone !== undefined ? { tone: c.tone } : {}),
    }));

  const table = DataTable<GlcoRow>({
    columns: dataColumns(),
    rows: [],
    rowKey: (r) => r.contract.id,
    groupBy: (r) => r.group,
    size: "xs",
    onSelect: (key) => {
      selected = key;
      renderDetail();
    },
  });
  tableHost.append(table.el);

  const renderDetail = (): void => {
    const row = glcoRows(byId).find((r) => r.contract.id === selected);
    if (row === undefined) {
      frame.setDetail(loaded && !demo ? glcoSourceText(glcoRows(byId)) : "");
      return;
    }
    const s = row.snap;
    const bits = [`${row.contract.name} (${row.contract.root}, ${row.contract.venue}, ${row.contract.unit})`];
    if (row.last !== null) {
      bits.push(fmtPrice(row.last));
      if (s?.sessionDate) bits.push(`session ${s.sessionDate}`);
      bits.push(demo ? "Demo data" : s?.personalUse === true ? `${PERSONAL_USE_LABEL}, front month, delayed` : "FRED spot, end of day");
    } else bits.push(s?.state === "pending" || s?.reason === NOT_KNOWN_AS_OF ? "loading" : `no price (${reasonText(s?.reason ?? null)})`);
    frame.setDetail(bits.join(" · "));
  };

  const emptyState = (): { lead: string; rest: string } | null => {
    if (!loaded) return hostError !== null ? { lead: GLCO_HOST_LEAD, rest: HOST_DOWN_REST } : null;
    const rows = [...byId.values()];
    if (rows.length > 0 && rows.every((r) => r.last === null && r.state === "unavailable")) return { lead: GLCO_OFF_LEAD, rest: GLCO_OFF_REST };
    return null;
  };

  function render(): void {
    if (unmounted) return;
    modes.update({ activeId: mode });
    note.hidden = mode !== "spreads";
    table.update({ columns: dataColumns(), rows: glcoRows(byId), ...(selected !== undefined ? { selectedKey: selected } : {}) });
    frame.showEmpty(emptyState());
    const rows = [...byId.values()].filter((r) => r.last !== null);
    const known = rows.reduce((m, r) => Math.max(m, r.knownAtMs ?? 0), 0);
    frame.setProvenance({
      demo,
      personalUse: rows.some((r) => r.personalUse),
      knownAtMs: known > 0 ? known : null,
      refreshing,
      provider: "FRED",
      extraTags: rows.some((r) => r.state === "eod" && !r.personalUse) ? ["FRED spot · end of day *"] : [],
    });
    renderDetail();
  }

  const poller = createPoller(
    async () => {
      try {
        const buf = await queryUniverseDataset(hub, DATASET_INDEX_SNAPSHOT, GLCO_DEFAULT, Date.now());
        if (unmounted) return false;
        const snap = decodeIndexSnapshot(buf);
        demo = hub.isDemoBuffer(buf);
        byId = new Map(snap.rows.map((r) => [r.instrument, r] as const));
        refreshing = snap.refreshing;
        hostError = null;
        loaded = true;
      } catch (err) {
        hostError = hostCode(err);
        throw err;
      } finally {
        render();
      }
      return refreshing || [...byId.values()].some((r) => r.state === "pending" || r.reason === NOT_KNOWN_AS_OF);
    },
    { everyMs: GLCO_POLL_MS, refreshMs: GLCO_REFRESH_POLL_MS, name: "GLCO" },
  );

  render();
  poller.now();

  return {
    setVisible(next) {
      poller.setVisible(next);
    },
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      table.destroy();
      modes.destroy();
      noteText.destroy();
      frame.destroy();
    },
  };
}
