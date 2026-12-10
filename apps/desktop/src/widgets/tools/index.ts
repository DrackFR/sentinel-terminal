// Shell and tools pack (batch I, PersonalBB parity). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob. State PersonalBB kept in localStorage (favourites, routines, the chart
// library, watchlists, clock and board choices) lives in the host's user-state store here.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import { createToolsApi, type ToolsApi } from "./api";
import {
  mountClockWith,
  mountFavWith,
  mountFldsWith,
  mountGlibWith,
  mountImportWith,
  mountMktWith,
  mountRtnWith,
  mountSnapWith,
  mountWlWith,
  mountXlWith,
  type ToolsContext,
  type ToolsPanel,
} from "./panels";

type Mount = (container: HTMLElement, ctx: ToolsContext, api: ToolsApi) => ToolsPanel;

function bind(fn: Mount): WidgetRegistration["mount"] {
  return (container: HTMLElement, ctx: WidgetMountContext) => fn(container, ctx, createToolsApi());
}

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["FAV"], title: "Favourites", supportedAssetClasses: [], dataFeed: false, mount: bind(mountFavWith) },
  { codes: ["RTN"], title: "Routines", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountRtnWith(c, x, a)) },
  { codes: ["SNAP"], title: "Snapshots", supportedAssetClasses: [], dataFeed: false, mount: bind(mountSnapWith) },
  { codes: ["CLOCK"], title: "World market clock", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountClockWith(c, x, a)) },
  { codes: ["IMPORT"], title: "Import prices", supportedAssetClasses: [], dataFeed: false, mount: bind(mountImportWith) },
  { codes: ["XL"], title: "Spreadsheet export", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountXlWith(c, x, a)) },
  { codes: ["FLDS"], title: "Field dictionary", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountFldsWith(c, x, a)) },
  { codes: ["GLIB"], title: "Chart library", supportedAssetClasses: [], dataFeed: false, mount: bind(mountGlibWith) },
  { codes: ["WL"], title: "Watchlists", supportedAssetClasses: [], dataFeed: false, mount: bind(mountWlWith) },
  { codes: ["MKT"], title: "Market overview", supportedAssetClasses: [], mount: bind((c, x, a) => mountMktWith(c, x, a)) },
];
