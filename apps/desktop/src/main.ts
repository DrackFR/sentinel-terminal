// Sentinel entry point: registers the self-hosted UI 2.0 fonts, boots the registry (mock
// DataHub and placeholder panels until Wave 3/4 modules exist) and mounts the shell.
import "./styles/shell.css";
import { registerFonts } from "./styles/fonts";
import { bootstrapRegistry } from "./registry/bootstrap";
import { Shell } from "./shell/Shell";

function start(): void {
  const host = document.createElement("div");
  host.id = "sentinel-root";
  document.body.append(host);
  const shell = new Shell(host, { registry: bootstrapRegistry() });
  shell.executeInput("MOST");
}

void registerFonts().then(start);
