// Shared UI kit entry point (SPEC-0020 §4.12). Widgets import from "../../ui" and never re-implement chrome.
import "./ui.css";

export type { Tone, UiComponent } from "./types";
export { Button, type ButtonProps } from "./Button";
export { TextInput, type TextInputProps } from "./TextInput";
export { Chip, type ChipProps } from "./Chip";
export { renderTags, tag, tagStrip, type TagKind, type TagPart } from "./Tag";
export { Tabs, type TabsProps } from "./Tabs";
export { Segmented, type SegmentedProps } from "./Segmented";
export { Select, type SelectProps } from "./Select";
export { Checkbox, type CheckboxProps } from "./Checkbox";
export { Radio, type RadioItem, type RadioProps } from "./Radio";
export { Switch, type SwitchProps } from "./Switch";
export { Slider, type SliderProps } from "./Slider";
export { TreeNav, type TreeNavItem, type TreeNavProps, type TreeNavSection } from "./TreeNav";
export { openMenu, type MenuItem } from "./Menu";
export { attachTooltip } from "./Tooltip";
export { openPopover, type PopoverOptions } from "./popover";
export { KeyValue, type KeyValueProps, type KeyValueRow } from "./KeyValue";
export { StatFigure, type StatFigureProps } from "./StatFigure";
export { Statement, type StatementProps } from "./Statement";
export { EmptyState, type EmptyStateProps } from "./EmptyState";
export { DataTable, type Column, type DataTableProps } from "./DataTable";
export { InlineBar, type InlineBarProps } from "./InlineBar";
export { Sparkline, paintSparkline, type SparklineProps, type SparkPaintOptions } from "./Sparkline";
export { HeatCell, heatStep, type HeatCellProps, type HeatStep } from "./HeatCell";
export { PanelToolbar, type PanelToolbarProps } from "./PanelToolbar";
export { DemoBadge } from "./DemoBadge";
export { icon, type IconName } from "./icons";
export { readToken, clearTokenCache } from "./tokens";
export {
  fmtNumber,
  fmtPct,
  fmtSigned,
  fmtCompact,
  fmtDate,
  toneOf,
  priceDigits,
  changeOf,
  formatChange,
  type ChangeText,
} from "./format";
export {
  marketPhase,
  sessionStateAt,
  MARKET_SESSIONS,
  MARKET_PHASE_LABEL,
  TWENTY_FOUR_SEVEN_CLASSES,
  type MarketHours,
  type MarketPhase,
  type Session,
} from "./market-phase";
export {
  getPanelHost,
  registerPanelHost,
  type ExportFormat,
  type ExportResult,
  type FunctionTab,
  type PanelHelp,
  type PanelHost,
} from "./panel-host";
