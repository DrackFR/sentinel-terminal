// Host services (batch F): the shell never imports a widget pack (static invariant), so the core
// navigation pack registers these when bootstrap loads it: the host-backed store for saved
// workspaces (WS) and the AL notifier. Absent (tests, a build without the pack) means WS shows no
// Workspaces menu and no alert is announced.
import type { LayoutStore } from "./WorkspacesMenu";

export interface HostServices {
  layoutStore(): LayoutStore;
  startAlertNotifier(opts: { openAlerts(): void }): { stop(): void };
}

let current: HostServices | undefined;

export function registerHostServices(services: HostServices | undefined): void {
  current = services;
}

export function getHostServices(): HostServices | undefined {
  return current;
}
