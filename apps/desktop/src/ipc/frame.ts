// SPEC-0006 §4.2.5: TS mirror of the frozen SNF1 live-frame layout (`src-tauri/src/datahub/frame.rs`).
//
//   offset 0   : [u8; 4] magic "SNF1"
//   offset 4   : u32 LE  header_len (1..=4096)
//   offset 8   : header_len bytes UTF-8 JSON = FrameHeaderDto
//   offset 8+n : Apache Arrow IPC stream bytes
//
// A malformed frame is dropped and counted through telemetry; it never throws into widget code.
// Logs carry the drop reason and counter only: never the topic, header or payload (Rule S5).
import type { FreshnessMeta } from "../shell/FreshnessBadge";
import { getLogger } from "../telemetry/logger";
import type { FrameHeaderDto, FrameKindDto, FreshnessCodeDto } from "./bindings";

export const FRAME_MAGIC: readonly number[] = [0x53, 0x4e, 0x46, 0x31]; // "SNF1"
export const FRAME_PREFIX_LEN = 8;
export const MAX_HEADER_LEN = 4096;

export const FRAME_KINDS: readonly FrameKindDto[] = [
  "quote",
  "book_delta",
  "book_snapshot",
  "trade",
  "perp_stats",
  "status",
  "freshness",
];
const FRESHNESS_CODES: readonly FreshnessCodeDto[] = ["A", "L", "S", "*"];

export type FrameDropReason =
  | "not_binary"
  | "truncated"
  | "bad_magic"
  | "bad_header_len"
  | "bad_header_json"
  | "unknown_kind"
  | "bad_header_fields";

export interface DecodedFrame {
  readonly header: FrameHeaderDto;
  /** The Arrow IPC stream bytes (`buffer.slice(8 + n)`). */
  readonly arrow: ArrayBuffer;
  /** The frozen `FreshnessMeta` handed to `onArrowBatch` (`kind` is not passed on). */
  readonly meta: FreshnessMeta;
}

const log = getLogger("ipc");
const decoder = new TextDecoder("utf-8", { fatal: true });
let malformed = 0;

/** Number of malformed frames dropped since start (or the last reset). */
export function malformedFrameCount(): number {
  return malformed;
}

/** Test hook: resets the malformed-frame counter. */
export function resetMalformedFrameCount(): void {
  malformed = 0;
}

function drop(reason: FrameDropReason): undefined {
  malformed += 1;
  log.warn("malformed SNF1 frame dropped", { reason, malformedTotal: malformed });
  return undefined;
}

function isArrayBuffer(value: unknown): value is ArrayBuffer {
  // Realm-independent (jsdom and the WebView may hand over a foreign ArrayBuffer).
  return Object.prototype.toString.call(value) === "[object ArrayBuffer]";
}

function asArrayBuffer(message: unknown): ArrayBuffer | undefined {
  if (isArrayBuffer(message)) {
    return message;
  }
  if (ArrayBuffer.isView(message) && isArrayBuffer(message.buffer)) {
    return message.buffer.slice(message.byteOffset, message.byteOffset + message.byteLength);
  }
  return undefined;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isU32(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 0xffff_ffff;
}

function parseHeader(json: Record<string, unknown>): FrameHeaderDto | FrameDropReason {
  const { topic, kind, seq, code, sourceProvider, updatedAtUtc, rows, dropped, resyncRequired } = json;
  if (typeof kind !== "string" || !(FRAME_KINDS as readonly string[]).includes(kind)) {
    return "unknown_kind";
  }
  if (
    typeof topic !== "string" ||
    typeof seq !== "string" ||
    typeof code !== "string" ||
    !(FRESHNESS_CODES as readonly string[]).includes(code) ||
    typeof sourceProvider !== "string" ||
    typeof updatedAtUtc !== "string" ||
    !isU32(rows) ||
    !isU32(dropped) ||
    typeof resyncRequired !== "boolean"
  ) {
    return "bad_header_fields";
  }
  return {
    topic,
    kind: kind as FrameKindDto,
    seq,
    code: code as FreshnessCodeDto,
    sourceProvider,
    updatedAtUtc,
    rows,
    dropped,
    resyncRequired,
  };
}

/**
 * Validates and splits one SNF1 frame. Returns `undefined` (and counts the drop) for any
 * malformed input.
 */
export function decodeFrame(message: unknown): DecodedFrame | undefined {
  const buffer = asArrayBuffer(message);
  if (buffer === undefined) {
    return drop("not_binary");
  }
  if (buffer.byteLength < FRAME_PREFIX_LEN) {
    return drop("truncated");
  }
  const bytes = new Uint8Array(buffer);
  if (FRAME_MAGIC.some((b, i) => bytes[i] !== b)) {
    return drop("bad_magic");
  }
  const headerLen = new DataView(buffer).getUint32(4, true);
  if (headerLen < 1 || headerLen > MAX_HEADER_LEN) {
    return drop("bad_header_len");
  }
  const bodyStart = FRAME_PREFIX_LEN + headerLen;
  if (buffer.byteLength <= bodyStart) {
    return drop("truncated");
  }
  let json: unknown;
  try {
    json = JSON.parse(decoder.decode(bytes.subarray(FRAME_PREFIX_LEN, bodyStart)));
  } catch {
    return drop("bad_header_json");
  }
  if (!isRecord(json)) {
    return drop("bad_header_json");
  }
  const header = parseHeader(json);
  if (typeof header === "string") {
    return drop(header);
  }
  return {
    header,
    arrow: buffer.slice(bodyStart),
    meta: { code: header.code, sourceProvider: header.sourceProvider, updatedAtUtc: header.updatedAtUtc },
  };
}
