// Sentinel entry point (SPEC-0005): boots the registry (mock DataHub and
// placeholder panels until Wave 3/4 modules exist) and mounts the shell.
import "./styles/shell.css";
import { bootstrapRegistry } from "./registry/bootstrap";
import { Shell } from "./shell/Shell";

function start(): void {
  const boot = document.querySelector(".boot");
  boot?.remove();
  const host = document.createElement("div");
  host.id = "sentinel-root";
  document.body.append(host);
  const shell = new Shell(host, { registry: bootstrapRegistry() });
  shell.executeInput("MOST");
}

start();
