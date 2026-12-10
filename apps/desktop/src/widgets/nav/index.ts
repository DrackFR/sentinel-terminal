// Core navigation pack (batch F). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob. WS stays the shell's launchpad-controls panel (saved workspaces live in
// its Workspaces menu); ENT (entitlements) is not built in this batch.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import { registerHostServices } from "../../shell/host-services";
import { createNavApi, type NavApi } from "./api";
import { createHostUserState } from "./host-user-state";
import { startAlertNotifier } from "./notifier";
import {
  mountAlertsWith,
  mountCalcWith,
  mountCatalogWith,
  mountChangeWith,
  mountConnectWith,
  mountNotesWith,
  mountSecfWith,
  mountSettingsWith,
  type NavContext,
  type NavPanel,
} from "./panels";

type Mount = (container: HTMLElement, ctx: NavContext, api: NavApi) => NavPanel;

function bind(fn: Mount): WidgetRegistration["mount"] {
  return (container: HTMLElement, ctx: WidgetMountContext) => fn(container, ctx, createNavApi());
}

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["HELP"], title: "Help", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountCatalogWith(c, x, a, "help")) },
  { codes: ["CMD"], title: "Command catalog", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountCatalogWith(c, x, a, "cmd")) },
  { codes: ["CHANGE"], title: "Change log", supportedAssetClasses: [], dataFeed: false, mount: bind(mountChangeWith) },
  { codes: ["SET"], title: "Settings", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountSettingsWith(c, x, a)) },
  { codes: ["CONNECT"], title: "Connections", supportedAssetClasses: [], dataFeed: false, mount: bind(mountConnectWith) },
  // AL shows host-evaluated quotes: it reports its own freshness (the newest quote it checked).
  { codes: ["AL"], title: "Alerts", supportedAssetClasses: [], freshnessMode: "eod", mount: bind((c, x, a) => mountAlertsWith(c, x, a)) },
  { codes: ["NOTE"], title: "Notes", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountNotesWith(c, x, a)) },
  { codes: ["CALC"], title: "Calculator", supportedAssetClasses: [], dataFeed: false, mount: bind(mountCalcWith) },
  { codes: ["SECF"], title: "Security finder", supportedAssetClasses: [], dataFeed: false, mount: bind((c, x, a) => mountSecfWith(c, x, a)) },
];

// WS saved workspaces and the AL notifier run in the shell; they reach the host through this pack.
let hostUserState: ReturnType<typeof createHostUserState> | undefined;
registerHostServices({
  layoutStore: () => createNavApi(),
  userState: () => (hostUserState ??= createHostUserState(createNavApi())),
  startAlertNotifier: (o) => startAlertNotifier(createNavApi(), o),
});
