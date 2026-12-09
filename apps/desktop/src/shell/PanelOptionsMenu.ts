// Panel Options menu (SPEC-0020 §4.6): 210px, item for item as screens/01-launchpad.html.
import { openMenu } from "../ui/Menu";
import type { ExportFormat } from "../ui/panel-host";
import type { TickerGroup } from "./layout";

export const DETACH_DISABLED_REASON = "Detached windows require the desktop app";

export interface PanelOptionsContext {
  exportFormats: readonly ExportFormat[];
  hasSettings: boolean;
  group: TickerGroup;
  /** The WS system panel has no link group. */
  linkable: boolean;
  /** True when the panel is already hosted in its own detached OS window. */
  detached?: boolean;
  onExport(format: ExportFormat): void;
  onSettings(): void;
  onLinkGroup(): void;
  onDetach?: () => void;
  onRedock?: () => void;
  onShowMain?: () => void;
  onQuit?: () => void;
  onHelp(): void;
  /** Item to focus on open (demo capture). */
  focusId?: string;
}

export function openPanelOptionsMenu(anchor: HTMLElement, ctx: PanelOptionsContext): { close(): void; readonly el: HTMLElement } {
  const can = (f: ExportFormat): boolean => ctx.exportFormats.includes(f);
  const windowItems =
    ctx.detached === true
      ? [
          {
            id: "redock",
            label: "Re-dock to main window",
            icon: "detach" as const,
            disabled: ctx.onRedock === undefined,
            onSelect: () => ctx.onRedock?.(),
          },
          {
            id: "show-main",
            label: "Show main window",
            icon: "desktop" as const,
            disabled: ctx.onShowMain === undefined,
            onSelect: () => ctx.onShowMain?.(),
          },
          ...(ctx.onQuit !== undefined
            ? [{ id: "quit", label: "Quit Sentinel", icon: "close" as const, shortcut: "Ctrl Q", onSelect: () => ctx.onQuit?.() }]
            : []),
        ]
      : [
          {
            id: "detach",
            label: "Detach to new window",
            icon: "detach" as const,
            disabled: ctx.onDetach === undefined,
            ...(ctx.onDetach === undefined ? { disabledReason: DETACH_DISABLED_REASON } : {}),
            onSelect: () => ctx.onDetach?.(),
          },
        ];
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
      ...windowItems,
      { separator: true },
      { id: "help", label: "Help", icon: "doc", shortcut: "F1", onSelect: () => ctx.onHelp() },
    ],
    { width: 210, align: "end", ...(ctx.focusId !== undefined ? { focusId: ctx.focusId } : {}) },
  );
}
