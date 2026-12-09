// MACD (SPEC-0008 §4.4.4). Pure.
import { ema } from "./ema";

export interface MacdResult {
  /** line = EMA(fast) − EMA(slow); first value on gap-free input at slow − 1. */
  readonly macd: Float64Array;
  /** EMA(signal) of the line, its leading NaNs skipped; first value at slow + signal − 2. */
  readonly signal: Float64Array;
  /** line − signal. */
  readonly hist: Float64Array;
}

/** MACD(fast, slow, signal). fast < slow is enforced by the registry (validateParams), not here. */
export function macd(x: Float64Array, fast: number, slow: number, signal: number): MacdResult {
  const ef = ema(x, fast);
  const es = ema(x, slow);
  const len = x.length;
  const line = new Float64Array(len);
  for (let i = 0; i < len; i++) line[i] = (ef[i] as number) - (es[i] as number);
  const sig = ema(line, signal);
  const hist = new Float64Array(len);
  for (let i = 0; i < len; i++) hist[i] = (line[i] as number) - (sig[i] as number);
  return { macd: line, signal: sig, hist };
}
