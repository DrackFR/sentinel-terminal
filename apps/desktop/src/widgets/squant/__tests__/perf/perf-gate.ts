// On-demand perf proxies (SPEC-0016 A1.1 P-6): wall-clock checks never run in the default `npm test`.
// Run them with:
//   SENTINEL_PERF=1 npx vitest run --pool=forks --no-file-parallelism --maxWorkers=1 src/widgets/squant/__tests__/perf
// Each proxy reports the median of N ≥ 7 runs against its budget with the benchmark tolerance
// (≤ +15 % pass; +15–20 % pass and log in issue 54; > +20 % fail).

const env = (globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env ?? {};

/** True only when the perf proxies were asked for. */
export const PERF_ENABLED = env["SENTINEL_PERF"] === "1";

/** Number of measured runs per proxy (median). */
export const PERF_RUNS = 7;

export function median(xs: readonly number[]): number {
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 === 1 ? (s[m] ?? 0) : ((s[m - 1] ?? 0) + (s[m] ?? 0)) / 2;
}

/** Benchmark tolerance verdict for a measured median against its budget. */
export function verdict(value: number, budget: number): "pass" | "pass, log in issue 54" | "fail" {
  if (value <= budget * 1.15) return "pass";
  if (value <= budget * 1.2) return "pass, log in issue 54";
  return "fail";
}

/** Prints one result line (the literal output pasted into the PR). */
export function report(metric: string, samples: readonly number[], budget: number): { value: number; verdict: ReturnType<typeof verdict> } {
  const value = Math.round(median(samples) * 100) / 100;
  const v = verdict(value, budget);
  process.stdout.write(`[perf] ${metric}: median ${value} ms of ${samples.length} (budget ${budget} ms) → ${v}; samples ${samples.map((x) => Math.round(x * 10) / 10).join(", ")}\n`);
  return { value, verdict: v };
}
