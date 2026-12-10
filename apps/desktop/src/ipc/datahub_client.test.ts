// SPEC-0006 §4.4 / §5.3 / §7: the real DataHubClient over a mocked `@tauri-apps/api/core`.
import { beforeEach, describe, expect, it, vi } from "vitest";

const core = vi.hoisted(() => {
  class MockChannel<T> {
    static last: MockChannel<unknown> | undefined;
    id = 1;
    onmessage: (message: T) => void;
    constructor(handler?: (message: T) => void) {
      this.onmessage = handler ?? (() => {});
      MockChannel.last = this as MockChannel<unknown>;
    }
  }
  return {
    invoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>(),
    isTauri: vi.fn(() => true),
    Channel: MockChannel,
  };
});
vi.mock("@tauri-apps/api/core", () => core);

import { pickDataHub } from "../registry/bootstrap";
import type { ArrowQueryRequest } from "../registry/contracts";
import { clearLogs, recentLogs } from "../telemetry/logger";
import { BINARY_COMMANDS } from "./arrow_client";
import bindingsSource from "./bindings.ts?raw";
import { CONTROL_COMMANDS, createDataHubClient, labelProvenance } from "./datahub_client";
import goldenHex from "./fixtures/snf1-golden.hex?raw";
import { malformedFrameCount, resetMalformedFrameCount } from "./frame";
import * as ipcIndex from "./index";

function fromHex(hex: string): ArrayBuffer {
  const clean = hex.trim();
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i += 1) {
    out[i] = Number.parseInt(clean.slice(2 * i, 2 * i + 2), 16);
  }
  return out.buffer;
}

beforeEach(() => {
  core.invoke.mockReset();
  core.isTauri.mockReturnValue(true);
  core.Channel.last = undefined;
  clearLogs();
  resetMalformedFrameCount();
});

describe("ipc module surface", () => {
  it("index.ts exports exactly createDataHubClient and resolveIdentity", () => {
    expect(Object.keys(ipcIndex).sort()).toEqual(["createDataHubClient", "resolveIdentity"]);
  });

  it("CONTROL_COMMANDS is identical to the tauri-specta-collected list in bindings.ts", () => {
    const collected = [...bindingsSource.matchAll(/__TAURI_INVOKE(?:<[^(]*>)?\("([a-z_]+)"/g)].map((m) => m[1]);
    expect(collected.length).toBeGreaterThan(0);
    expect([...CONTROL_COMMANDS]).toEqual(collected);
    for (const binary of BINARY_COMMANDS) {
      expect(collected).not.toContain(binary);
    }
  });
});

describe("createDataHubClient", () => {
  it("throws outside the Tauri runtime, so bootstrap falls back to the mock", () => {
    core.isTauri.mockReturnValue(false);
    expect(() => createDataHubClient()).toThrow("tauri runtime unavailable");
    expect(pickDataHub({ "../ipc/index.ts": ipcIndex })).toBeUndefined();
    expect(recentLogs().some((r) => r.level === "warn" && r.message.includes("createDataHubClient threw"))).toBe(true);
    expect(core.invoke).not.toHaveBeenCalled();
  });

  it("is pure and lazy inside Tauri: no IPC at construction, and bootstrap accepts it", () => {
    const hub = pickDataHub({ "../ipc/index.ts": ipcIndex });
    expect(hub).toBeDefined();
    expect(core.invoke).not.toHaveBeenCalled();
  });
});

describe("queryArrowBatch", () => {
  const ohlcv: ArrowQueryRequest = {
    kind: "ohlcv",
    figi: "SNGLP0000012",
    startNs: 1_767_225_600_000_000_000n,
    endNs: 9_007_199_254_740_993_000n,
    mode: "Raw",
    asOfUtc: "2026-01-01T00:00:00Z",
  };

  it("returns the 4.8 MB ArrayBuffer as received (zero copy) with < 1 ms adapter overhead", async () => {
    const payload = new ArrayBuffer(100_000 * 48);
    core.invoke.mockImplementation(() => Promise.resolve(payload));
    const hub = createDataHubClient();
    await hub.queryArrowBatch(ohlcv); // warm-up
    const samples: number[] = [];
    for (let i = 0; i < 25; i += 1) {
      const start = performance.now();
      const out = await hub.queryArrowBatch(ohlcv);
      samples.push(performance.now() - start);
      expect(out).toBe(payload);
    }
    samples.sort((a, b) => a - b);
    const median = samples[Math.floor(samples.length / 2)] ?? Number.POSITIVE_INFINITY;
    expect(median).toBeLessThan(1);
    expect(payload.byteLength).toBe(4_800_000);
    expect(core.invoke).toHaveBeenLastCalledWith("fetch_ohlcv_arrow", {
      args: {
        figi: "SNGLP0000012",
        startNs: "1767225600000000000",
        endNs: "9007199254740993000",
        mode: "Raw",
        asOfUtc: "2026-01-01T00:00:00Z",
      },
    });
  });

  it("maps the served C1 datasets to fetch_dataset_arrow and refuses the others locally", async () => {
    const payload = new ArrayBuffer(8);
    core.invoke.mockResolvedValue(payload);
    const hub = createDataHubClient();
    for (const dataset of ["ref.profile", "ref.snapshot", "fa.statements"]) {
      const out = await hub.queryArrowBatch({
        kind: "dataset",
        dataset,
        key: "BBG000B9XRY4",
        params: { statement: "income", freq: "annual" },
        asOfUtc: "2026-01-01T00:00:00Z",
      });
      expect(out).toBe(payload);
      expect(core.invoke).toHaveBeenLastCalledWith("fetch_dataset_arrow", {
        args: { dataset, key: "BBG000B9XRY4", params: { statement: "income", freq: "annual" }, asOfUtc: "2026-01-01T00:00:00Z" },
      });
    }
    core.invoke.mockClear();
    await expect(
      hub.queryArrowBatch({ kind: "dataset", dataset: "est.eps", key: "BBG000B9XRY4", params: {}, asOfUtc: "2026-01-01T00:00:00Z" }),
    ).rejects.toMatchObject({ kind: "not_ready", detail: { component: "fetch_dataset_arrow" } });
    expect(core.invoke).not.toHaveBeenCalled();
  });

  it("maps macro_pit to fetch_macro_pit_arrow", async () => {
    const payload = new ArrayBuffer(16);
    core.invoke.mockResolvedValue(payload);
    const out = await createDataHubClient().queryArrowBatch({
      kind: "macro_pit",
      seriesId: "SYN.CPI.M",
      asOfUtc: "2026-01-01T00:00:00Z",
      includePreliminary: false,
    });
    expect(out).toBe(payload);
    expect(core.invoke).toHaveBeenCalledWith("fetch_macro_pit_arrow", {
      args: { seriesId: "SYN.CPI.M", asOfUtc: "2026-01-01T00:00:00Z", includePreliminary: false },
    });
  });
});

describe("executeControlCommand", () => {
  it.each([...BINARY_COMMANDS, "unknown_command", "BOOT_HEALTH", "boot_health ", "", "__proto__"])(
    "rejects %j without invoking",
    async (name) => {
      await expect(createDataHubClient().executeControlCommand(name, {})).rejects.toThrow("not a control command");
      expect(core.invoke).not.toHaveBeenCalled();
    },
  );

  it("invokes every control command with its payload", async () => {
    core.invoke.mockResolvedValue("ok");
    const hub = createDataHubClient();
    for (const name of CONTROL_COMMANDS) {
      await expect(hub.executeControlCommand<string>(name, { intervalMs: 16 })).resolves.toBe("ok");
      expect(core.invoke).toHaveBeenLastCalledWith(name, { intervalMs: 16 });
    }
    await hub.executeControlCommand("boot_health", undefined);
    expect(core.invoke).toHaveBeenLastCalledWith("boot_health", {});
  });

  it("rejects a non-object payload", async () => {
    await expect(createDataHubClient().executeControlCommand("boot_health", 5)).rejects.toThrow("payload");
    expect(core.invoke).not.toHaveBeenCalled();
  });

  it("passes IpcError rejections through", async () => {
    const err = { kind: "vault_locked" };
    core.invoke.mockRejectedValue(err);
    await expect(createDataHubClient().executeControlCommand("list_byok_metadata", undefined)).rejects.toBe(err);
  });
});

describe("subscribeTopic", () => {
  const topic = "market:quote:SNGLP0000012";

  it("decodes frames, drops malformed ones and unsubscribes idempotently", async () => {
    core.invoke.mockImplementation((cmd) =>
      Promise.resolve(cmd === "subscribe_topic" ? { handleId: 7, topic } : null),
    );
    const received: [ArrayBuffer, unknown][] = [];
    const unsubscribe = await createDataHubClient().subscribeTopic(topic, (buffer, meta) => {
      received.push([buffer, meta]);
    });
    const channel = core.Channel.last;
    expect(channel).toBeDefined();
    expect(core.invoke).toHaveBeenCalledWith("subscribe_topic", { topic, onFrame: channel });

    const golden = fromHex(goldenHex);
    channel?.onmessage(golden);
    expect(() => channel?.onmessage(new ArrayBuffer(4))).not.toThrow();
    expect(() => channel?.onmessage("not a frame")).not.toThrow();
    expect(received).toHaveLength(1);
    expect(received[0]?.[1]).toEqual({ code: "L", sourceProvider: "loopback", updatedAtUtc: "2026-01-01T00:00:00Z" });
    const headerLen = new DataView(golden).getUint32(4, true);
    expect(received[0]?.[0].byteLength).toBe(golden.byteLength - 8 - headerLen);
    expect(malformedFrameCount()).toBe(2);

    const first = unsubscribe();
    const second = unsubscribe();
    expect(second).toBe(first);
    await first;
    await unsubscribe();
    expect(core.invoke.mock.calls.filter(([cmd]) => cmd === "unsubscribe_topic")).toEqual([
      ["unsubscribe_topic", { handleId: 7 }],
    ]);
    channel?.onmessage(golden);
    expect(received).toHaveLength(1);
    expect(JSON.stringify(recentLogs())).not.toContain("SNGLP0000012");
  });

  it("isolates a throwing widget callback and treats an evicted handle as unsubscribed", async () => {
    core.invoke.mockImplementation((cmd) =>
      cmd === "subscribe_topic"
        ? Promise.resolve({ handleId: 9, topic })
        : Promise.reject({ kind: "unknown_subscription", detail: { handle_id: 9 } }),
    );
    const unsubscribe = await createDataHubClient().subscribeTopic(topic, () => {
      throw new Error("widget bug");
    });
    expect(() => core.Channel.last?.onmessage(fromHex(goldenHex))).not.toThrow();
    await expect(unsubscribe()).resolves.toBeUndefined();
    expect(recentLogs().filter((r) => r.message === "unsubscribe_topic failed")).toHaveLength(0);
  });

  it("relabels a host-forwarded personal-use frame and passes other providers through (A4.5)", async () => {
    core.invoke.mockImplementation((cmd) =>
      Promise.resolve(cmd === "subscribe_topic" ? { handleId: 11, topic } : null),
    );
    const metas: unknown[] = [];
    await createDataHubClient().subscribeTopic(topic, (_buffer, meta) => {
      metas.push(meta);
    });
    // The golden frame with its provider swapped for a host personal-use producer.
    const golden = new Uint8Array(fromHex(goldenHex));
    const headerLen = new DataView(golden.buffer).getUint32(4, true);
    const header = JSON.parse(new TextDecoder().decode(golden.slice(8, 8 + headerLen))) as Record<string, unknown>;
    const json = new TextEncoder().encode(JSON.stringify({ ...header, sourceProvider: "yahoo", code: "A" }));
    const frame = new Uint8Array(8 + json.length + golden.length - 8 - headerLen);
    frame.set(golden.slice(0, 4));
    new DataView(frame.buffer).setUint32(4, json.length, true);
    frame.set(json, 8);
    frame.set(golden.slice(8 + headerLen), 8 + json.length);
    core.Channel.last?.onmessage(frame.buffer);
    expect(metas).toEqual([
      {
        code: "A",
        sourceProvider: "personal use",
        updatedAtUtc: "2026-01-01T00:00:00Z",
        entitlementNote: "Personal use: unofficial source, never redistributed",
      },
    ]);
    expect(JSON.stringify(metas)).not.toContain("yahoo");
    const official = { code: "L" as const, sourceProvider: "brapi", updatedAtUtc: "2026-01-01T00:00:00Z" };
    expect(labelProvenance(official)).toBe(official);
  });

  it("propagates a subscribe failure", async () => {
    const err = { kind: "invalid_topic", detail: { topic: "x" } };
    core.invoke.mockRejectedValue(err);
    await expect(createDataHubClient().subscribeTopic("x", () => {})).rejects.toBe(err);
  });
});
