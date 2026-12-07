import { describe, expect, it } from "vitest";
import { planCommand } from "../command-bar/dispatcher";

function spec(line: string) {
  const p = planCommand(line);
  if (!p.ok) throw new Error(p.error);
  return p.spec;
}

describe("dispatcher contexts keep the invoked alias", () => {
  it("AAPL GIP and AAPL GIP5 differ in invokedCode but share the canonical command", () => {
    const a = spec("AAPL GIP");
    const b = spec("AAPL GIP5");
    expect(a.commandCode).toBe("GIP");
    expect(b.commandCode).toBe("GIP");
    expect(a.invokedCode).toBe("GIP");
    expect(b.invokedCode).toBe("GIP5");
    expect(a).not.toEqual(b);
  });

  it("DIV vs DVD, global aliases, dot and copilot", () => {
    expect([spec("AAPL DIV").commandCode, spec("AAPL DIV").invokedCode]).toEqual(["DVD", "DIV"]);
    expect(spec("AAPL DVD").invokedCode).toBe("DVD");
    expect([spec("eco").commandCode, spec("eco").invokedCode]).toEqual(["MECO", "ECO"]);
    expect(spec(".VOLARB x").invokedCode).toBe(".VOLARB");
    expect(spec("?hi").invokedCode).toBe("NASK");
  });

  it("new panels start pending (STALE with an epoch stamp), never A", () => {
    for (const line of ["AAPL DES", "MOST", ".X", "?q"]) {
      const f = spec(line).freshness;
      expect(f.code, line).toBe("STALE");
      expect(f.sourceProvider).toBe("pending");
    }
  });
});
