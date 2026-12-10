// BAS (SPEC-0021 §4.9) model: pure helpers and the DEMO fixture. Per-broker buy/sell activity needs licensed
// B3 data (buyer/seller agent codes), which no free source carries, so the broker views run on this fixture
// only in demo mode, badged "Demo data". Broker names are fictional, never real firms; flows are seeded and
// sum to zero across brokers at every step (every contract bought is sold by someone).
import { fnv1a32, gaussian, mulberry32 } from "../data/rng";

/** 30 fictional brokers in the prototype's style (never real broker names). */
export const BAS_DEMO_BROKERS: readonly string[] = [
  "ATLAS CTVM", "VERTICE DTVM", "NORTE INVEST", "PRISMA CV", "MERIDIANO", "SOLAR CORR", "BRASA DTVM", "ORBITA INV",
  "TERRA CTVM", "CAPITAL SUL", "RIO CORR", "PAMPA DTVM", "SERRA CV", "LITORAL INV", "AURORA CTVM", "CERRADO DTVM",
  "PLANALTO CV", "ESTRELA INV", "MARE CORR", "VALE AZUL", "IGUACU DTVM", "CANYON CV", "FAROL INV", "ARPOADOR CTVM",
  "MANTIQUEIRA", "TROPICO DTVM", "ALVORADA CV", "CORAL INV", "SAVANA CORR", "BUSSOLA DTVM",
];

/** Demo securities: the prototype's mini USD/BRL future and a few B3 names. */
export const BAS_DEMO_SECURITIES: readonly string[] = ["WDOZ6", "PETR4", "VALE3", "ITUB4", "BBAS3", "WINZ26"];

/** Steps of the demo intraday cumulative series (10-minute buckets of a B3 session). */
export const BAS_STEPS = 42;

/** Selected brokers tracked on the chart. */
export const TOP_N = 6;

export interface BrokerRow {
  readonly broker: string;
  readonly buy: number;
  readonly sell: number;
  /** Average buy / sell prices (demo only). */
  readonly avgBuy: number;
  readonly avgSell: number;
}

export const netOf = (r: { readonly buy: number; readonly sell: number }): number => r.buy - r.sell;
export const grossOf = (r: { readonly buy: number; readonly sell: number }): number => r.buy + r.sell;

/** The `n` brokers with the largest gross volume, largest first (ties by name). */
export function topByGross(rows: readonly BrokerRow[], n = TOP_N): string[] {
  return [...rows]
    .sort((a, b) => grossOf(b) - grossOf(a) || a.broker.localeCompare(b.broker))
    .slice(0, n)
    .map((r) => r.broker);
}

export interface SecurityActivity {
  readonly security: string;
  readonly rows: readonly BrokerRow[];
  /** Cumulative net volume per broker, one value per step. */
  readonly series: ReadonlyMap<string, readonly number[]>;
}

const basePrice = (security: string): number => (security.startsWith("WDO") ? 5_420 : security.startsWith("WIN") ? 128_500 : 20 + (fnv1a32(security) % 60));

/** The demo activity of one security: deterministic for a security, zero-sum across brokers at every step. */
export function demoSecurity(security: string): SecurityActivity {
  const rand = mulberry32(fnv1a32(`bas|${security}`));
  const n = BAS_DEMO_BROKERS.length;
  // Broker size (log-normal) scales both its turnover and its flow noise.
  const size = BAS_DEMO_BROKERS.map(() => Math.exp(gaussian(rand) * 0.9));
  const scale = security.startsWith("WDO") || security.startsWith("WIN") ? 400 : 40_000;
  const cum: number[][] = BAS_DEMO_BROKERS.map(() => []);
  const running = new Array<number>(n).fill(0);
  const drift = size.map((s) => gaussian(rand) * 0.15 * s);
  for (let t = 0; t < BAS_STEPS; t++) {
    const step = size.map((s, i) => (gaussian(rand) * s + (drift[i] ?? 0)) * scale * 0.1);
    const mean = step.reduce((a, b) => a + b, 0) / n;
    for (let i = 0; i < n; i++) {
      running[i] = (running[i] ?? 0) + Math.round((step[i] ?? 0) - mean);
      cum[i]?.push(running[i] ?? 0);
    }
  }
  // Rounding leaves a residue: the last broker absorbs it so the nets sum to exactly zero at every step.
  for (let t = 0; t < BAS_STEPS; t++) {
    const total = cum.reduce((a, s) => a + (s[t] ?? 0), 0);
    const last = cum[n - 1];
    if (last !== undefined) last[t] = (last[t] ?? 0) - total;
  }
  const px = basePrice(security);
  const rows: BrokerRow[] = BAS_DEMO_BROKERS.map((broker, i) => {
    const net = cum[i]?.[BAS_STEPS - 1] ?? 0;
    const gross = Math.abs(net) + Math.round((size[i] ?? 1) * scale * (2 + rand() * 3));
    return {
      broker,
      buy: (gross + net) / 2,
      sell: (gross - net) / 2,
      avgBuy: px * (1 + (rand() - 0.5) * 0.004),
      avgSell: px * (1 + (rand() - 0.5) * 0.004),
    };
  });
  const series = new Map<string, readonly number[]>();
  BAS_DEMO_BROKERS.forEach((b, i) => series.set(b, cum[i] ?? []));
  return { security, rows, series };
}

export interface MarketRow {
  readonly broker: string;
  readonly grossValue: number;
  readonly netValue: number;
  readonly securities: number;
  readonly topSecurity: string;
}

export interface BrokerSecurityRow {
  readonly security: string;
  readonly gross: number;
  readonly net: number;
  readonly netValue: number;
  readonly avgPrice: number;
}

/** One broker across the demo securities (Broker view). */
export function demoBroker(broker: string): BrokerSecurityRow[] {
  return BAS_DEMO_SECURITIES.map((security) => {
    const r = demoSecurity(security).rows.find((x) => x.broker === broker);
    const buy = r?.buy ?? 0;
    const sell = r?.sell ?? 0;
    const avg = r === undefined ? 0 : (r.avgBuy * buy + r.avgSell * sell) / Math.max(1, buy + sell);
    return { security, gross: buy + sell, net: buy - sell, netValue: (r?.avgBuy ?? 0) * buy - (r?.avgSell ?? 0) * sell, avgPrice: avg };
  });
}

/** Every demo broker across the demo securities (Market view), largest gross value first. */
export function demoMarket(): MarketRow[] {
  const per = BAS_DEMO_SECURITIES.map((s) => demoSecurity(s));
  return BAS_DEMO_BROKERS.map((broker) => {
    let grossValue = 0;
    let netValue = 0;
    let top = "";
    let topValue = -1;
    let securities = 0;
    for (const a of per) {
      const r = a.rows.find((x) => x.broker === broker);
      if (r === undefined) continue;
      const g = r.avgBuy * r.buy + r.avgSell * r.sell;
      grossValue += g;
      netValue += r.avgBuy * r.buy - r.avgSell * r.sell;
      if (g > 0) securities++;
      if (g > topValue) {
        topValue = g;
        top = a.security;
      }
    }
    return { broker, grossValue, netValue, securities, topSecurity: top };
  }).sort((a, b) => b.grossValue - a.grossValue);
}

/** B3 investor types of the BDI bulletin, in words. */
export const INVESTOR_LABEL: Readonly<Record<string, string>> = {
  foreign: "Foreign",
  institutional: "Institutional",
  individual: "Individual",
  financial: "Financial institutions",
  other: "Other",
};
