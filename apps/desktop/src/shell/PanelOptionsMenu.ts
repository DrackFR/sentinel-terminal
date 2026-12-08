// Panel Options menu (SPEC-0020 §4.6): 210px, item for item as screens/01-launchpad.html.
import { openMenu } from "../ui/Menu";
import type { ExportFormat } from "../ui/panel-host";
import type { TickerGroup } from "./layout";

export const DETACH_DISABLED_REASON = "Detached windows arrive in a later Spec";

export interface PanelOptionsContext {
  exportFormats: readonly ExportFormat[];
  hasSettings: boolean;
  group: TickerGroup;
  /** The WS system panel has no link group. */
  linkable: boolean;
  onExport(format: ExportFormat): void;
  onSettings(): void;
  onLinkGroup(): void;
  onHelp(): void;
  /** Item to focus on open (demo capture). */
  focusId?: string;
}

export function openPanelOptionsMenu(anchor: HTMLElement, ctx: PanelOptionsContext): { close(): void; readonly el: HTMLElement } {
  const can = (f: ExportFormat): boolean => ctx.exportFormats.includes(f);
  return openMenu(
    anchor,
    [
      { section: "Export" },
      { id: "export-csv", label: "Export as CSV", icon: "export", shortcut: "Ctrl E", disabled: !can("csv"), onSelect: () => ctx.onExport("csv") },
      { id: "export-png", label: "Export as PNG", icon: "export", disabled: !can("png"), onSelect: () => ctx.onExport("png") },
      { separator: true },
      { id: "settings", label: "Settings", icon: "gear", disabled: !ctx.hasSettings, onSelect: () => ctx.onSettings() },
      {
        id: "link-group",
        label: "Link group",
        icon: "link",
        ...(ctx.linkable && ctx.group !== "None" ? { shortcut: ctx.group } : {}),
        disabled: !ctx.linkable,
        onSelect: () => ctx.onLinkGroup(),
      },
      { id: "detach", label: "Detach to new window", icon: "detach", disabled: true, disabledReason: DETACH_DISABLED_REASON, onSelect: () => undefined },
      { separator: true },
      { id: "help", label: "Help", icon: "doc", shortcut: "F1", onSelect: () => ctx.onHelp() },
    ],
    { width: 210, align: "end", ...(ctx.focusId !== undefined ? { focusId: ctx.focusId } : {}) },
  );
}
