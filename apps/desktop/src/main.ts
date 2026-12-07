// Sentinel boot screen (SPEC-0001).
// Calls the single `boot_health` IPC stub and renders the result using
// Obsidian & Brushed Silver tokens only (no hardcoded colors, no console output).
import { invoke } from "@tauri-apps/api/core";

interface BootHealth {
  version: string;
  commands_total: number;
  layers: string[];
}

function setText(id: string, value: string): void {
  const node = document.getElementById(id);
  if (node !== null) {
    node.textContent = value;
  }
}

function setState(state: "ok" | "error"): void {
  document.body.dataset["bootState"] = state;
}

async function boot(): Promise<void> {
  try {
    const health = await invoke<BootHealth>("boot_health");
    setText("boot-version", `v${health.version}`);
    setText("boot-commands", `0 / ${health.commands_total} implemented`);
    setText("boot-layers", health.layers.join(" → "));
    setText("boot-status", "Shell ready");
    setText("boot-badge", "A");
    setState("ok");
  } catch {
    setText("boot-status", "IPC unavailable — running outside the Tauri shell");
    setText("boot-badge", "S");
    setState("error");
  }
}

void boot();
