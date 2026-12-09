// KEYS widget pack (SPEC-0006 A4, X-06-A4-1 minimal v0.1 surface). Discovered by
// registry/bootstrap.ts through the `widgets/*/index.ts` glob; no shared file is edited.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import { createHostApi } from "../../ipc/host";
import { mountKeysWith } from "./panel";

export function mountKeys(container: HTMLElement, _ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const panel = mountKeysWith(container, createHostApi());
  return { unmount: () => panel.unmount(), setVisible: (v) => panel.setVisible(v) };
}

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["KEYS"], title: "API keys", supportedAssetClasses: [], mount: mountKeys },
];
