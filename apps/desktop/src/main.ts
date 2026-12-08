// Sentinel entry point: registers the self-hosted UI 2.0 fonts, boots the registry (mock
// DataHub and placeholder panels until Wave 3/4 modules exist) and mounts the UI 2.0 shell.
// `?demo=1[&screen=NN][&overlay=…][&fn=…]` opens the frozen demo workspace (SPEC-0020 §4.14).
import "./styles/shell.css";
import "./ui";
import { bootstrapRegistry } from "./registry/bootstrap";
import { Shell } from "./shell/Shell";
import { parseDemoOptions } from "./shell/demo/demo-workspace";
import { registerFonts } from "./styles/fonts";

function start(): void {
  const host = document.createElement("div");
  host.id = "sentinel-root";
  document.body.append(host);
  const demo = parseDemoOptions(window.location.search);
  new Shell(host, { registry: bootstrapRegistry(), ...(demo !== undefined ? { demo } : {}) });
  // First paint: the chrome (titlebar, toolbar, status bar) is in the DOM and fonts are ready.
  requestAnimationFrame(() => performance.mark("sentinel:first-paint"));
}

void registerFonts().then(start);
