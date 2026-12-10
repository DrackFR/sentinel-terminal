// CALC (batch F): the safe evaluator and its financial helpers.
import { describe, expect, it } from "vitest";
import { CalcError, evaluate, formatResult } from "../calc";

describe("calc evaluate", () => {
  it("does arithmetic with precedence, power and parentheses", () => {
    expect(evaluate("1 + 2 * 3")).toBe(7);
    expect(evaluate("(1 + 2) * 3")).toBe(9);
    expect(evaluate("2 ^ 3 ^ 2")).toBe(512);
    expect(evaluate("-3 ^ 2")).toBe(-9);
  });
  it("reads suffixes, separators, percent and constants", () => {
    expect(evaluate("2.5k")).toBe(2500);
    expect(evaluate("1_000_000")).toBe(1e6);
    expect(evaluate("1.2b")).toBe(1.2e9);
    expect(evaluate("200 * 15%")).toBeCloseTo(30);
    expect(evaluate("pi")).toBeCloseTo(Math.PI);
  });
  it("has percent change and CAGR", () => {
    expect(evaluate("chg(50, 55)")).toBeCloseTo(10);
    expect(evaluate("chg(-50, -40)")).toBeCloseTo(20);
    expect(evaluate("cagr(100, 200, 5)")).toBeCloseTo(14.8698, 3);
  });
  it("has time-value helpers", () => {
    expect(evaluate("fv(10, 2, -100)")).toBeCloseTo(121);
    expect(evaluate("pv(10, 2, -121)")).toBeCloseTo(100);
    expect(Math.abs(evaluate("pmt(0, 10, -1000)"))).toBeCloseTo(100);
  });
  it("uses ans from vars", () => {
    expect(evaluate("ans * 2", { ans: 21 })).toBe(42);
  });
  it("refuses bad input with a CalcError, never eval", () => {
    for (const bad of ["", "1 +", "foo(1)", "alert(1)", "1 / 0", "chg(1)", "2 ** 2", "constructor"]) {
      expect(() => evaluate(bad), bad).toThrow(CalcError);
    }
  });
  it("formats results", () => {
    expect(formatResult(1234.5)).toMatch(/1,234\.5/);
    expect(formatResult(0)).toBe("0");
  });
});
