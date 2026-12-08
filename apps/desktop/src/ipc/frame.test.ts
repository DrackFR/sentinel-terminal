// SPEC-0006 §4.2.5 / §7: the TS half of the shared SNF1 golden fixture (the Rust half is
// `src-tauri/tests/frame_golden.rs`) and the malformed-frame drop path.
import { beforeEach, describe, expect, it } from "vitest";
import { clearLogs, recentLogs } from "../telemetry/logger";
import goldenHex from "./fixtures/snf1-golden.hex?raw";
import { decodeFrame, malformedFrameCount, MAX_HEADER_LEN, resetMalformedFrameCount } from "./frame";

const GOLDEN_TOPIC = "market:quote:SNGLP0000012";

function fromHex(hex: string): ArrayBuffer {
  const clean = hex.trim();
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i += 1) {
    out[i] = Number.parseInt(clean.slice(2 * i, 2 * i + 2), 16);
  }
  return out.buffer;
}

function frameWith(header: unknown, body = new Uint8Array([0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0])): ArrayBuffer {
  const json =
    header instanceof Uint8Array
      ? header
      : new TextEncoder().encode(typeof header === "string" ? header : JSON.stringify(header));
  const out = new Uint8Array(8 + json.length + body.length);
  out.set([0x53, 0x4e, 0x46, 0x31]);
  new DataView(out.buffer).setUint32(4, json.length, true);
  out.set(json, 8);
  out.set(body, 8 + json.length);
  return out.buffer;
}

const validHeader = {
  topic: "market:trade:SNGLP0000001",
  kind: "trade",
  seq: "7",
  code: "A",
  sourceProvider: "loopback",
  updatedAtUtc: "2026-01-01T00:00:00Z",
  rows: 1,
  dropped: 0,
  resyncRequired: false,
};

beforeEach(() => {
  clearLogs();
  resetMalformedFrameCount();
});

describe("SNF1 golden fixture", () => {
  it("decodes the Rust-encoded golden frame to its header, meta and Arrow tail", () => {
    const buffer = fromHex(goldenHex);
    const bytes = new Uint8Array(buffer);
    const frame = decodeFrame(buffer);
    expect(frame).toBeDefined();
    expect(frame?.header).toEqual({
      topic: GOLDEN_TOPIC,
      kind: "freshness",
      seq: "42",
      code: "L",
      sourceProvider: "loopback",
      updatedAtUtc: "2026-01-01T00:00:00Z",
      rows: 0,
      dropped: 3,
      resyncRequired: true,
    });
    expect(frame?.meta).toEqual({ code: "L", sourceProvider: "loopback", updatedAtUtc: "2026-01-01T00:00:00Z" });
    expect(frame?.meta).not.toHaveProperty("kind");
    const headerLen = new DataView(buffer).getUint32(4, true);
    expect(new Uint8Array(frame?.arrow ?? new ArrayBuffer(0))).toEqual(bytes.subarray(8 + headerLen));
    // Arrow IPC stream: continuation marker first, end-of-stream marker last.
    expect(Array.from(bytes.subarray(8 + headerLen, 12 + headerLen))).toEqual([0xff, 0xff, 0xff, 0xff]);
    expect(Array.from(bytes.subarray(bytes.length - 8))).toEqual([0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    expect(malformedFrameCount()).toBe(0);
  });

  it("accepts a typed-array view of a frame", () => {
    const frame = decodeFrame(new Uint8Array(frameWith(validHeader)));
    expect(frame?.header.kind).toBe("trade");
  });
});

describe("malformed frames are dropped and counted", () => {
  const cases: [string, unknown][] = [
    ["not binary", "SNF1"],
    ["truncated prefix", new Uint8Array([0x53, 0x4e, 0x46]).buffer],
    ["bad magic", (() => { const b = new Uint8Array(frameWith(validHeader)); b[3] = 0x32; return b.buffer; })()],
    ["header_len 0", (() => { const b = frameWith(validHeader); new DataView(b).setUint32(4, 0, true); return b; })()],
    ["header_len > 4096", (() => { const b = frameWith(validHeader); new DataView(b).setUint32(4, MAX_HEADER_LEN + 1, true); return b; })()],
    ["header past the end", (() => { const b = frameWith(validHeader); new DataView(b).setUint32(4, b.byteLength, true); return b; })()],
    ["no Arrow body", frameWith(validHeader, new Uint8Array(0))],
    ["unknown kind", frameWith({ ...validHeader, kind: "bogus" })],
    ["bad JSON", frameWith("{not json")],
    ["bad UTF-8", frameWith(new Uint8Array([0x7b, 0x22, 0xc3, 0x28, 0x22, 0x3a, 0x31, 0x7d]))],
    ["unknown code", frameWith({ ...validHeader, code: "X" })],
    ["negative rows", frameWith({ ...validHeader, rows: -1 })],
    ["array header", frameWith([1, 2])],
  ];

  it.each(cases)("%s", (_name, message) => {
    expect(() => decodeFrame(message)).not.toThrow();
    expect(malformedFrameCount()).toBe(1);
    const warns = recentLogs().filter((r) => r.level === "warn" && r.scope === "ipc");
    expect(warns).toHaveLength(1);
    expect(warns[0]?.fields["malformedTotal"]).toBe(1);
  });

  it("never logs the topic or header contents", () => {
    decodeFrame(frameWith({ ...validHeader, kind: "bogus", topic: "market:quote:ZZSECRETTOPIC" }));
    expect(malformedFrameCount()).toBe(1);
    expect(JSON.stringify(recentLogs())).not.toContain("ZZSECRETTOPIC");
  });
});
