// Personal-use data label (owner decision 2026-12-09, D5): the desktop backend tags an OHLCV Arrow
// stream served (in part) by a personal-use source with `sentinel.use_class = personal_use`; the
// widgets read it and label the data "Personal use" (no vendor name in UI text).
import { RecordBatch, Schema, Table, tableFromIPC, tableToIPC } from "apache-arrow";
import { describe, expect, it } from "vitest";
import type { DataHubClient } from "../../../registry/contracts";
import { encodeOhlcvArrow, isPersonalUseArrow, PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY } from "../chart/arrow_ohlcv_adapter";
import { allocBars, type Bars } from "../chart/core/types";
import { PERSONAL_USE_NOTE, PERSONAL_USE_SOURCE } from "../data/types";
import { eodMeta, readEod } from "../qm/eod";

const DAY = 86_400;

function daily(closes: readonly number[], firstDay: number): Bars {
  const b = allocBars(closes.length);
  closes.forEach((c, i) => {
    b.time[i] = firstDay + i * DAY;
    b.open[i] = c;
    b.high[i] = c;
    b.low[i] = c;
    b.close[i] = c;
    b.volume[i] = 100;
  });
  return b;
}

/** The same stream with the backend's personal-use schema label. */
function labelled(buf: ArrayBuffer): ArrayBuffer {
  const t = tableFromIPC(new Uint8Array(buf));
  const schema = new Schema(t.schema.fields, new Map([[USE_CLASS_METADATA_KEY, PERSONAL_USE_METADATA_VALUE]]));
  const batches = t.batches.map((b) => new RecordBatch(schema, b.data));
  const bytes = tableToIPC(new Table(schema, batches), "stream");
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

const hubOf = (buf: ArrayBuffer): DataHubClient => ({ queryArrowBatch: async () => buf }) as unknown as DataHubClient;

describe("isPersonalUseArrow", () => {
  const first = Date.parse("2026-12-01T00:00:00Z") / 1000;
  const plain = encodeOhlcvArrow(daily([10, 11], first));

  it("reads the backend label; unlabelled, empty and unreadable buffers are not personal use", () => {
    expect(isPersonalUseArrow(labelled(plain))).toBe(true);
    expect(isPersonalUseArrow(plain)).toBe(false);
    expect(isPersonalUseArrow(new ArrayBuffer(0))).toBe(false);
    expect(isPersonalUseArrow(new Uint8Array([1, 2, 3, 4]))).toBe(false);
  });
});

describe("QM end-of-day rows", () => {
  const first = Date.parse("2026-12-03T00:00:00Z") / 1000;
  const now = Date.parse("2026-12-09T12:00:00Z");
  const plain = encodeOhlcvArrow(daily([10, 11, 12], first));

  it("a row read from personal-use bars carries the flag and the labelled freshness", async () => {
    const row = await readEod(hubOf(labelled(plain)), "F", now);
    expect(row?.personalUse).toBe(true);
    expect(row?.last).toBe(12);
    const meta = eodMeta(row!);
    expect(meta.sourceProvider).toBe(PERSONAL_USE_SOURCE);
    expect(meta.entitlementNote).toBe(PERSONAL_USE_NOTE);
  });

  it("a row read from other bars stays unlabelled", async () => {
    const row = await readEod(hubOf(plain), "F", now);
    expect(row?.personalUse).toBeUndefined();
    const meta = eodMeta(row!);
    expect(meta.sourceProvider).toBe("datahub");
    expect(meta.entitlementNote).toBeUndefined();
  });
});
