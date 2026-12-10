// Sentinel entry point: registers the self-hosted UI 2.0 fonts, boots the registry (mock
// DataHub and placeholder panels until Wave 3/4 modules exist) and mounts the UI 2.0 shell.
// `?demo=1[&screen=NN][&overlay=…][&fn=…]` opens the frozen demo workspace (SPEC-0020 §4.14).
import "./styles/shell.css";
import "./ui";
import { initAppearance } from "./appearance";
import { bootstrapRegistry } from "./registry/bootstrap";
import { DetachedShell } from "./shell/DetachedShell";
import { createAppearanceTransport } from "./shell/appearance-bridge";
import { getHostServices } from "./shell/host-services";
import { isDetachedId } from "./shell/detached-geometry";
import { Shell } from "./shell/Shell";
import { parseDemoOptions } from "./shell/demo/demo-workspace";
import { createRecoveryPersistence } from "./shell/persistence";
import { registerFonts } from "./styles/fonts";

function start(): void {
  const host = document.createElement("div");
  host.id = "sentinel-root";
  document.body.append(host);
  const registry = bootstrapRegistry();
  // Appearance (theme, fonts, widget style) before the first paint: the local mirror applies now, the host copy
  // follows. The frozen demo workspace keeps the default look.
  const detachedId = new URLSearchParams(window.location.search).get("detached");
  if (!new URLSearchParams(window.location.search).has("demo")) {
    const windowId = isDetachedId(detachedId) ? detachedId : "main";
    void initAppearance({ store: getHostServices()?.userState?.(), transport: createAppearanceTransport(registry.dataHub, windowId) });
  }
  if (isDetachedId(detachedId)) {
    new DetachedShell(host, { windowId: detachedId, registry });
    requestAnimationFrame(() => performance.mark("sentinel:first-paint"));
    return;
  }
  const demo = parseDemoOptions(window.location.search);
  try {
    new Shell(host, { registry, ...(demo !== undefined ? { demo } : {}) });
  } catch (e) {
    // A saved workspace that breaks the shell must not lock the app out: back it up, start fresh.
    if (demo !== undefined) throw e;
    host.replaceChildren();
    new Shell(host, { registry, persistence: createRecoveryPersistence() });
  }
  // First paint: the chrome (titlebar, toolbar, status bar) is in the DOM and fonts are ready.
  requestAnimationFrame(() => performance.mark("sentinel:first-paint"));
}

void registerFonts().then(start);
