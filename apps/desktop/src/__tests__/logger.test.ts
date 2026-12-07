import { beforeEach, describe, expect, it } from "vitest";
import { planCommand } from "../command-bar/dispatcher";
import { clearLogs, getLogger, recentLogs, setLogSink, type LogRecord } from "../telemetry/logger";

const SECRET = "sk-live-PROBE0123456789abcdef";
beforeEach(() => {
  clearLogs();
  setLogSink(undefined);
});

const dump = (): string => JSON.stringify(recentLogs());

describe("S5 log redaction probes", () => {
  it("redacts sensitive keys and token-like strings", () => {
    getLogger("t").info(`auth Bearer ${SECRET}`, { apiKey: SECRET, note: SECRET, nested: { password: "p", ok: 1 } });
    expect(dump()).not.toContain(SECRET);
    expect(dump()).toContain("[REDACTED]");
    expect(recentLogs()[0]?.fields).toMatchObject({ nested: { ok: 1 } });
  });

  it("replaces objects nested beyond the depth limit instead of keeping them", () => {
    const seen: LogRecord[] = [];
    setLogSink((r) => seen.push(r));
    const deep = { l1: { l2: { l3: { l4: { l5: { l6: { harmless: "x", leak: SECRET, arr: [{ k: SECRET }] } } } } } } };
    getLogger("t").info("deep", deep);
    const out = dump() + JSON.stringify(seen);
    expect(out).not.toContain(SECRET);
    expect(out).not.toContain("harmless");
    expect(out).toContain("[REDACTED:DEPTH]");
    // Within the limit, structure is preserved.
    getLogger("t").info("shallow", { a: { b: { c: 1 } } });
    expect(recentLogs()[1]?.fields).toEqual({ a: { b: { c: 1 } } });
  });

  it("never logs raw command text from rejected commands", () => {
    const probe = `AAPL ${SECRET} DES`;
    expect(planCommand(probe).ok).toBe(false);
    planCommand(`.${SECRET}`);
    planCommand(`?${SECRET}`);
    expect(dump()).not.toContain(SECRET);
    expect(dump()).not.toContain("PROBE0123456789");
    expect(recentLogs().some((r) => r.fields["code"] === "unrecognized_token")).toBe(true);
  });
});
