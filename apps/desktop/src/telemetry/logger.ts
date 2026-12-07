// Structured telemetry (Rule S5). The UI never writes to the console: records go
// to a bounded in-memory ring buffer and, optionally, to a pluggable sink
// (e.g. an IPC forwarder wired in a later wave). Credentials are redacted.

export type LogLevel = "trace" | "debug" | "info" | "warn" | "error";

export interface LogRecord {
  readonly ts: number;
  readonly level: LogLevel;
  readonly scope: string;
  readonly message: string;
  readonly fields: Readonly<Record<string, unknown>>;
}

export type LogSink = (record: LogRecord) => void;

const RING_CAPACITY = 500;
const SENSITIVE_KEY = /(key|token|secret|password|passwd|authorization|credential|cookie|vault)/i;
const REDACTED = "[REDACTED]";

const ring: LogRecord[] = [];
let sink: LogSink | undefined;

const MAX_DEPTH = 4;
const DEPTH_MARKER = "[REDACTED:DEPTH]";
// Token-like strings: vendor key prefixes, bearer credentials and long opaque blobs.
const TOKEN_LIKE = /\b(?:sk|pk|rk|ghp|gho|xox[abp])[-_][A-Za-z0-9_-]{8,}|\bBearer\s+\S+|[A-Za-z0-9_\-+/=]{32,}/g;

function scrub(text: string): string {
  return text.replace(TOKEN_LIKE, REDACTED);
}

/**
 * Redacts sensitive keys and token-like strings. Anything nested deeper than
 * MAX_DEPTH is replaced wholesale by a marker (never kept), so secrets cannot
 * hide beyond the inspection limit.
 */
function redact(value: unknown, depth: number): unknown {
  if (typeof value === "string") {
    return scrub(value);
  }
  if (value === null || typeof value !== "object") {
    return value;
  }
  if (depth > MAX_DEPTH) {
    return DEPTH_MARKER;
  }
  if (Array.isArray(value)) {
    return value.map((item) => redact(item, depth + 1));
  }
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(value)) {
    out[k] = SENSITIVE_KEY.test(k) ? REDACTED : redact(v, depth + 1);
  }
  return out;
}

export function setLogSink(next: LogSink | undefined): void {
  sink = next;
}

export function recentLogs(): readonly LogRecord[] {
  return ring.slice();
}

export function clearLogs(): void {
  ring.length = 0;
}

export interface Logger {
  trace(message: string, fields?: Record<string, unknown>): void;
  debug(message: string, fields?: Record<string, unknown>): void;
  info(message: string, fields?: Record<string, unknown>): void;
  warn(message: string, fields?: Record<string, unknown>): void;
  error(message: string, fields?: Record<string, unknown>): void;
}

function emit(level: LogLevel, scope: string, message: string, fields?: Record<string, unknown>): void {
  const record: LogRecord = {
    ts: Date.now(),
    level,
    scope,
    message: scrub(message),
    fields: (redact(fields ?? {}, 0) as Record<string, unknown>),
  };
  ring.push(record);
  if (ring.length > RING_CAPACITY) {
    ring.shift();
  }
  if (sink !== undefined) {
    try {
      sink(record);
    } catch {
      // A failing sink must never break the UI.
    }
  }
}

export function getLogger(scope: string): Logger {
  return {
    trace: (m, f) => emit("trace", scope, m, f),
    debug: (m, f) => emit("debug", scope, m, f),
    info: (m, f) => emit("info", scope, m, f),
    warn: (m, f) => emit("warn", scope, m, f),
    error: (m, f) => emit("error", scope, m, f),
  };
}
