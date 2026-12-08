// Playwright for SPEC-0020 (local only, Windows + installed Edge): the UI 2.0 captures and the
// chrome comparison against the live prototypes (e2e/shots.e2e.ts), first paint (e2e/shell.e2e.ts),
// the catalog smoke (e2e/smoke-commands.e2e.ts) and the guarded single capture (e2e/shot.e2e.ts).
// Every run targets the production build served by `vite preview` on 4173 with `?demo=1`.
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  testMatch: /.*\.e2e\.ts$/,
  outputDir: "./test-results",
  snapshotPathTemplate: "./test-results/baselines/{arg}{ext}",
  timeout: 120_000,
  retries: 0,
  workers: 4,
  reporter: [["list"]],
  use: {
    baseURL: "http://127.0.0.1:4173",
    channel: "msedge",
    viewport: { width: 1920, height: 1080 },
    deviceScaleFactor: 1,
    colorScheme: "dark",
  },
  // First paint is timed alone, before the captures and the smoke run load the machine (4 workers);
  // the "shots" project starts after it.
  projects: [
    { name: "first-paint", testMatch: /shell\.e2e\.ts$/ },
    { name: "shots", testIgnore: /shell\.e2e\.ts$/, dependencies: ["first-paint"] },
  ],
  webServer: {
    command: "npx vite build && npx vite preview --host 127.0.0.1 --port 4173 --strictPort",
    url: "http://127.0.0.1:4173",
    reuseExistingServer: true,
    timeout: 180_000,
  },
});
