// CALC (batch F): a small, safe expression evaluator (recursive descent, no `eval`) with
// financial helpers. Pure: no DOM, no IPC.
//
// Grammar: expr := term (('+'|'-') term)* ; term := unary (('*'|'/') unary)* ;
// unary := ('-'|'+') unary | power ; power := postfix ('^' unary)? ;
// postfix := primary ('%')* (a trailing % divides by 100; there is no modulo) ; primary := number | ident | ident '(' args ')' | '(' expr ')'.
// Numbers accept `_` digit separators (`1_000`) and k/m/b/t suffixes (`2.5m`).

export interface CalcFunction {
  readonly name: string;
  readonly args: string;
  readonly help: string;
  readonly arity: readonly [min: number, max: number];
  readonly fn: (...a: number[]) => number;
}

const fin = (x: number): number => {
  if (!Number.isFinite(x)) throw new CalcError("The result is not a finite number.");
  return x;
};

export class CalcError extends Error {}

/** Annual rate `r` (decimal), `n` periods. */
function fv(rate: number, n: number, pv: number, pmt = 0): number {
  if (rate === 0) return -(pv + pmt * n);
  const g = (1 + rate) ** n;
  return -(pv * g + (pmt * (g - 1)) / rate);
}

function pv(rate: number, n: number, fvv: number, pmt = 0): number {
  if (rate === 0) return -(fvv + pmt * n);
  const g = (1 + rate) ** n;
  return -(fvv + (pmt * (g - 1)) / rate) / g;
}

function pmt(rate: number, n: number, pvv: number, fvv = 0): number {
  if (n === 0) throw new CalcError("pmt needs at least one period.");
  if (rate === 0) return -(pvv + fvv) / n;
  const g = (1 + rate) ** n;
  return -(rate * (pvv * g + fvv)) / (g - 1);
}

export const FUNCTIONS: readonly CalcFunction[] = [
  { name: "chg", args: "from, to", help: "Percent change from → to", arity: [2, 2], fn: (a, b) => ((b - a) / Math.abs(a)) * 100 },
  { name: "cagr", args: "start, end, years", help: "Compound annual growth rate, %", arity: [3, 3], fn: (s, e, y) => ((e / s) ** (1 / y) - 1) * 100 },
  { name: "fv", args: "rate%, n, pv[, pmt]", help: "Future value (spreadsheet sign convention)", arity: [3, 4], fn: (r, n, p, m) => fv(r / 100, n, p, m ?? 0) },
  { name: "pv", args: "rate%, n, fv[, pmt]", help: "Present value", arity: [3, 4], fn: (r, n, f, m) => pv(r / 100, n, f, m ?? 0) },
  { name: "pmt", args: "rate%, n, pv[, fv]", help: "Payment per period", arity: [3, 4], fn: (r, n, p, f) => pmt(r / 100, n, p, f ?? 0) },
  { name: "comp", args: "rate%, n", help: "Compounded growth over n periods, %", arity: [2, 2], fn: (r, n) => ((1 + r / 100) ** n - 1) * 100 },
  { name: "ann", args: "total%, years", help: "Annualize a total return, %", arity: [2, 2], fn: (t, y) => ((1 + t / 100) ** (1 / y) - 1) * 100 },
  { name: "sqrt", args: "x", help: "Square root", arity: [1, 1], fn: Math.sqrt },
  { name: "abs", args: "x", help: "Absolute value", arity: [1, 1], fn: Math.abs },
  { name: "ln", args: "x", help: "Natural log", arity: [1, 1], fn: Math.log },
  { name: "log", args: "x", help: "Base-10 log", arity: [1, 1], fn: Math.log10 },
  { name: "exp", args: "x", help: "e^x", arity: [1, 1], fn: Math.exp },
  { name: "round", args: "x[, dp]", help: "Round to dp decimals", arity: [1, 2], fn: (x, d) => {
    const f = 10 ** Math.max(0, Math.min(12, Math.trunc(d ?? 0)));
    return Math.round(x * f) / f;
  } },
  { name: "min", args: "a, b, …", help: "Smallest", arity: [1, 64], fn: (...a) => Math.min(...a) },
  { name: "max", args: "a, b, …", help: "Largest", arity: [1, 64], fn: (...a) => Math.max(...a) },
  { name: "avg", args: "a, b, …", help: "Mean", arity: [1, 64], fn: (...a) => a.reduce((s, x) => s + x, 0) / a.length },
];

const BY_NAME = new Map(FUNCTIONS.map((f) => [f.name, f]));
const CONSTANTS: Readonly<Record<string, number>> = { pi: Math.PI, e: Math.E };
const SUFFIX: Readonly<Record<string, number>> = { k: 1e3, m: 1e6, b: 1e9, t: 1e12 };

type Tok =
  | { t: "num"; v: number }
  | { t: "id"; v: string }
  | { t: "op"; v: string };

function tokenize(src: string): Tok[] {
  const out: Tok[] = [];
  let i = 0;
  while (i < src.length) {
    const c = src[i] as string;
    if (/\s/.test(c)) {
      i += 1;
      continue;
    }
    if (/[0-9.]/.test(c)) {
      let j = i;
      while (j < src.length && /[0-9._]/.test(src[j] as string)) j += 1;
      if (j < src.length && /[eE]/.test(src[j] as string) && /[-+0-9]/.test(src[j + 1] ?? "")) {
        j += 2;
        while (j < src.length && /[0-9]/.test(src[j] as string)) j += 1;
      }
      const text = src.slice(i, j).replace(/_/g, "");
      if (!/^(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?$/.test(text)) throw new CalcError(`Bad number "${src.slice(i, j)}".`);
      let v = Number(text);
      const s = (src[j] ?? "").toLowerCase();
      if (s in SUFFIX && !/[a-z0-9_]/i.test(src[j + 1] ?? "")) {
        v *= SUFFIX[s] as number;
        j += 1;
      }
      out.push({ t: "num", v });
      i = j;
      continue;
    }
    if (/[a-z_]/i.test(c)) {
      let j = i;
      while (j < src.length && /[a-z0-9_]/i.test(src[j] as string)) j += 1;
      out.push({ t: "id", v: src.slice(i, j).toLowerCase() });
      i = j;
      continue;
    }
    const op = c === "×" ? "*" : c === "÷" ? "/" : c === "−" ? "-" : c;
    if ("+-*/^%(),".includes(op)) {
      out.push({ t: "op", v: op });
      i += 1;
      continue;
    }
    throw new CalcError(`Unexpected "${c}".`);
  }
  return out;
}

class Parser {
  private i = 0;
  constructor(
    private readonly toks: Tok[],
    private readonly vars: Readonly<Record<string, number>>,
  ) {}

  parse(): number {
    if (this.toks.length === 0) throw new CalcError("Type an expression.");
    const v = this.expr();
    if (this.i < this.toks.length) throw new CalcError("Unexpected input after the expression.");
    return fin(v);
  }

  private peek(): Tok | undefined {
    return this.toks[this.i];
  }

  private isOp(v: string): boolean {
    const t = this.peek();
    return t?.t === "op" && t.v === v;
  }

  private expect(v: string): void {
    if (!this.isOp(v)) throw new CalcError(`Expected "${v}".`);
    this.i += 1;
  }

  private expr(): number {
    let v = this.term();
    for (;;) {
      if (this.isOp("+")) {
        this.i += 1;
        v += this.term();
      } else if (this.isOp("-")) {
        this.i += 1;
        v -= this.term();
      } else return v;
    }
  }

  private term(): number {
    let v = this.unary();
    for (;;) {
      if (this.isOp("*")) {
        this.i += 1;
        v *= this.unary();
      } else if (this.isOp("/")) {
        this.i += 1;
        const d = this.unary();
        if (d === 0) throw new CalcError("Division by zero.");
        v /= d;
      } else return v;
    }
  }

  // unary binds looser than '^' (so -3^2 = -9) and a power's exponent may carry a sign (2^-1).
  private unary(): number {
    if (this.isOp("-")) {
      this.i += 1;
      return -this.unary();
    }
    if (this.isOp("+")) {
      this.i += 1;
      return this.unary();
    }
    return this.power();
  }

  private power(): number {
    const base = this.postfix();
    if (this.isOp("^")) {
      this.i += 1;
      return base ** this.unary();
    }
    return base;
  }

  private postfix(): number {
    let v = this.primary();
    while (this.isOp("%")) {
      this.i += 1;
      v /= 100;
    }
    return v;
  }

  private primary(): number {
    const t = this.peek();
    if (t === undefined) throw new CalcError("The expression ends too early.");
    if (t.t === "num") {
      this.i += 1;
      return t.v;
    }
    if (t.t === "id") {
      this.i += 1;
      if (this.isOp("(")) {
        this.i += 1;
        const f = BY_NAME.get(t.v);
        if (f === undefined) throw new CalcError(`Unknown function "${t.v}".`);
        const args: number[] = [];
        if (!this.isOp(")")) {
          args.push(this.expr());
          while (this.isOp(",")) {
            this.i += 1;
            args.push(this.expr());
          }
        }
        this.expect(")");
        if (args.length < f.arity[0] || args.length > f.arity[1]) {
          throw new CalcError(`${f.name}(${f.args}) takes ${f.arity[0] === f.arity[1] ? f.arity[0] : `${f.arity[0]}–${f.arity[1]}`} arguments.`);
        }
        return fin(f.fn(...args));
      }
      const c = this.vars[t.v] ?? CONSTANTS[t.v];
      if (c === undefined) throw new CalcError(`Unknown name "${t.v}".`);
      return c;
    }
    if (t.v === "(") {
      this.i += 1;
      const v = this.expr();
      this.expect(")");
      return v;
    }
    throw new CalcError(`Unexpected "${t.v}".`);
  }
}

/** Evaluates `src`; `vars` holds e.g. `ans` (the previous result). Throws CalcError. */
export function evaluate(src: string, vars: Readonly<Record<string, number>> = {}): number {
  return new Parser(tokenize(src), vars).parse();
}

/** Display text of a result: up to 10 significant decimals, no exponent below 1e15. */
export function formatResult(v: number): string {
  if (Number.isInteger(v) && Math.abs(v) < 1e15) return v.toLocaleString("en-US", { maximumFractionDigits: 0 });
  if (Math.abs(v) >= 1e15 || (Math.abs(v) < 1e-6 && v !== 0)) return v.toExponential(8);
  return v.toLocaleString("en-US", { maximumFractionDigits: 10 });
}
