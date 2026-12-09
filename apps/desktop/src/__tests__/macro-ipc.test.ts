// Vertical slice 3: the ECO / ECAL reads ride the frozen A2 `'analytics'` query kind (S4: widgets
// read through their DataHub client) and map to the binary macro commands with `asOfUtc` (D3).
import { beforeEach, describe, expect, it, vi } from "vitest";

const core = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => core);

import { MACRO_ANALYTICS_OPS, queryArrowBatch } from "../ipc/arrow_client";

const AS_OF = "2026-12-09T15:00:00Z";

beforeEach(() => {
  core.invoke.mockReset();
  core.invoke.mockResolvedValue(new ArrayBuffer(8));
});

describe("macro analytics ops", () => {
  it("map to the macro binary commands with asOfUtc", async () => {
    expect(MACRO_ANALYTICS_OPS).toEqual(["macro.monitor", "macro.vintages", "macro.pit", "econ.calendar"]);
    await queryArrowBatch({ kind: "analytics", op: "macro.monitor", args: { region: "BR", focus: false }, asOfUtc: AS_OF });
    await queryArrowBatch({ kind: "analytics", op: "macro.vintages", args: { seriesId: "bcb.sgs.432", obsFrom: "2026-11-05", obsTo: null }, asOfUtc: AS_OF });
    await queryArrowBatch({ kind: "analytics", op: "macro.pit", args: { seriesId: "bcb.sgs.432", startDate: "2021-12-09" }, asOfUtc: AS_OF });
    await queryArrowBatch({ kind: "analytics", op: "econ.calendar", args: { fromUtc: "2026-11-25T15:00:00Z", toUtc: "2027-01-08T15:00:00Z", regions: ["BR"] }, asOfUtc: AS_OF });
    expect(core.invoke.mock.calls).toEqual([
      ["fetch_macro_monitor_arrow", { args: { region: "BR", focus: false, asOfUtc: AS_OF } }],
      ["fetch_macro_vintages_arrow", { args: { seriesId: "bcb.sgs.432", obsFrom: "2026-11-05", obsTo: null, asOfUtc: AS_OF } }],
      ["fetch_macro_pit_arrow", { args: { seriesId: "bcb.sgs.432", asOfUtc: AS_OF, includePreliminary: true, startDate: "2021-12-09" } }],
      ["fetch_econ_calendar_arrow", { args: { fromUtc: "2026-11-25T15:00:00Z", toUtc: "2027-01-08T15:00:00Z", regions: ["BR"], asOfUtc: AS_OF } }],
    ]);
  });

  it("any other analytics op stays not_ready without an IPC call", async () => {
    await expect(queryArrowBatch({ kind: "analytics", op: "macro.export", args: {}, asOfUtc: AS_OF })).rejects.toEqual({ kind: "not_ready", detail: { component: "fetch_analytics_arrow" } });
    expect(core.invoke).not.toHaveBeenCalled();
  });
});

describe("FRED notice", () => {
  it("is the fred_alfred policy notice, verbatim", async () => {
    const { readFileSync } = await import("node:fs");
    const { FRED_NOTICE } = await import("../widgets/macro/model");
    const toml = readFileSync(new URL("../../../../crates/sentinel-providers/src/policy/providers.toml", import.meta.url), "utf8");
    expect(toml).toContain(`notice = "${FRED_NOTICE}"`);
  });
});
