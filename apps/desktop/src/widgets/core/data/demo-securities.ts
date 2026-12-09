// Deterministic DEMO security directory (SPEC-0008 §4.6). Real public tickers and company names;
// every other value (FIGIs, prices, share counts, identifiers, addresses, people) is synthetic.
// Pure: no DOM.
import { fnv1a32 } from "./rng";

export type DemoCountry = "US" | "BR" | "GB";

export interface DemoSecurity {
  readonly symbol: string;
  /** Synthetic, syntactically canonical FIGI (prefix `DMG`, valid check digit). */
  readonly figi: string;
  readonly name: string;
  readonly assetClass: "EQ";
  readonly exchangeMic: string;
  /** Short exchange code shown next to the symbol (e.g. `US`, `BZ`, `LN`). */
  readonly exchangeCode: string;
  /** Quote currency, case-sensitive (`GBp` = pence). */
  readonly currency: string;
  readonly country: DemoCountry;
  /** Final demo close, in the quote currency: the daily series ends exactly here. */
  readonly basePrice: number;
  /** Price tick (quote currency). */
  readonly tick: number;
  readonly sharesOut: number;
  readonly employees: number;
  readonly fiscalYearEndMonth: number;
  readonly description: string;
  /** False when the synthetic directory carries no reported parent for the LEI. */
  readonly leiParentReported: boolean;
}

/** FIGI shape (OpenFIGI): two consonants, `G`, eight consonants or digits, one check digit. */
export const FIGI_RE = /^[B-DF-HJ-NP-TV-Z]{2}G[B-DF-HJ-NP-TV-Z0-9]{8}[0-9]$/;

const FIGI_BODY_ALPHABET = "BCDFGHJKLMNPQRSTVWXYZ0123456789";

function charValue(ch: string): number {
  const c = ch.charCodeAt(0);
  return c >= 48 && c <= 57 ? c - 48 : c - 55; // 0-9, A=10 .. Z=35
}

/** FIGI check digit: modified Luhn, every second character's value doubled, digits summed. */
export function figiCheckDigit(first11: string): number {
  let sum = 0;
  for (let i = 0; i < first11.length; i++) {
    let v = charValue(first11.charAt(i));
    if (i % 2 === 1) v *= 2;
    sum += Math.floor(v / 10) + (v % 10);
  }
  return (10 - (sum % 10)) % 10;
}

/** A deterministic synthetic FIGI for `symbol` (same symbol, same FIGI). */
export function demoFigi(symbol: string): string {
  let h = fnv1a32(`figi|${symbol.toUpperCase()}`);
  let body = "";
  for (let i = 0; i < 8; i++) {
    body += FIGI_BODY_ALPHABET.charAt(h % FIGI_BODY_ALPHABET.length);
    h = Math.imul(h ^ (h >>> 13), 0x5bd1e995) >>> 0;
    h = (h + i * 0x9e3779b9) >>> 0;
  }
  const first11 = `DMG${body}`;
  return `${first11}${figiCheckDigit(first11)}`;
}

interface Seed {
  readonly symbol: string;
  readonly name: string;
  readonly mic: string;
  readonly base: number;
  readonly sharesOut: number;
  readonly employees: number;
  readonly fyEnd: number;
  readonly what: string;
}

const US = (s: Seed): DemoSecurity => build(s, "US", "US", "USD", 0.01);
const BR = (s: Seed): DemoSecurity => build(s, "BR", "BZ", "BRL", 0.01);
const GB = (s: Seed): DemoSecurity => build(s, "GB", "LN", "GBp", 0.5);

function build(s: Seed, country: DemoCountry, exchangeCode: string, currency: string, tick: number): DemoSecurity {
  return {
    symbol: s.symbol,
    figi: demoFigi(s.symbol),
    name: s.name,
    assetClass: "EQ",
    exchangeMic: s.mic,
    exchangeCode,
    currency,
    country,
    basePrice: s.base,
    tick,
    sharesOut: s.sharesOut,
    employees: s.employees,
    fiscalYearEndMonth: s.fyEnd,
    description: `Demo description. ${s.name} ${s.what} This text is a synthetic placeholder for the demo workspace and is not sourced from any filing or vendor.`,
    leiParentReported: fnv1a32(`lei-parent|${s.symbol}`) % 3 === 0,
  };
}

/** The demo directory, in QM list order. */
export const DEMO_SECURITIES: readonly DemoSecurity[] = [
  US({ symbol: "NVDA", name: "NVIDIA Corp.", mic: "XNAS", base: 208.0, sharesOut: 24_400_000_000, employees: 36_000, fyEnd: 1, what: "designs accelerated computing platforms, graphics processors and networking products." }),
  US({ symbol: "AVGO", name: "Broadcom Inc.", mic: "XNAS", base: 364.0, sharesOut: 4_700_000_000, employees: 37_000, fyEnd: 10, what: "designs semiconductor devices and infrastructure software." }),
  US({ symbol: "AAPL", name: "Apple Inc.", mic: "XNAS", base: 245.0, sharesOut: 14_900_000_000, employees: 164_000, fyEnd: 9, what: "designs consumer electronics, software and services." }),
  US({ symbol: "MSFT", name: "Microsoft Corp.", mic: "XNAS", base: 480.0, sharesOut: 7_430_000_000, employees: 228_000, fyEnd: 6, what: "develops software, cloud platforms and devices." }),
  US({ symbol: "AMD", name: "Advanced Micro Devices Inc.", mic: "XNAS", base: 190.0, sharesOut: 1_620_000_000, employees: 28_000, fyEnd: 12, what: "designs processors and graphics products." }),
  US({ symbol: "TSM", name: "Taiwan Semiconductor Manufacturing Co. Ltd.", mic: "XNYS", base: 260.0, sharesOut: 5_190_000_000, employees: 83_000, fyEnd: 12, what: "manufactures integrated circuits for other companies." }),
  US({ symbol: "MU", name: "Micron Technology Inc.", mic: "XNAS", base: 140.0, sharesOut: 1_120_000_000, employees: 48_000, fyEnd: 8, what: "makes memory and storage semiconductors." }),
  US({ symbol: "QCOM", name: "Qualcomm Inc.", mic: "XNAS", base: 170.0, sharesOut: 1_100_000_000, employees: 49_000, fyEnd: 9, what: "develops wireless technology and chipsets." }),
  US({ symbol: "AMZN", name: "Amazon.com Inc.", mic: "XNAS", base: 230.0, sharesOut: 10_600_000_000, employees: 1_500_000, fyEnd: 12, what: "operates online retail and cloud computing services." }),
  US({ symbol: "GOOGL", name: "Alphabet Inc.", mic: "XNAS", base: 205.0, sharesOut: 12_200_000_000, employees: 183_000, fyEnd: 12, what: "operates search, advertising and cloud services." }),
  US({ symbol: "META", name: "Meta Platforms Inc.", mic: "XNAS", base: 690.0, sharesOut: 2_520_000_000, employees: 74_000, fyEnd: 12, what: "operates social media and messaging applications." }),
  US({ symbol: "TSLA", name: "Tesla Inc.", mic: "XNAS", base: 390.0, sharesOut: 3_220_000_000, employees: 125_000, fyEnd: 12, what: "makes electric vehicles and energy storage products." }),
  BR({ symbol: "PETR4", name: "Petroleo Brasileiro S.A. - Petrobras", mic: "BVMF", base: 36.5, sharesOut: 7_440_000_000, employees: 41_000, fyEnd: 12, what: "explores, produces and refines oil and gas." }),
  BR({ symbol: "VALE3", name: "Vale S.A.", mic: "BVMF", base: 58.2, sharesOut: 4_270_000_000, employees: 66_000, fyEnd: 12, what: "mines iron ore and base metals." }),
  BR({ symbol: "ITUB4", name: "Itau Unibanco Holding S.A.", mic: "BVMF", base: 37.1, sharesOut: 4_800_000_000, employees: 96_000, fyEnd: 12, what: "provides banking and financial services." }),
  // Shares out is the §4.3 minor-unit vector: 2,345 GBp x 1,000,000 shares -> Market Cap 23,450,000 GBP.
  GB({ symbol: "SHEL", name: "Shell plc", mic: "XLON", base: 2345, sharesOut: 1_000_000, employees: 96_000, fyEnd: 12, what: "explores, produces and markets oil, gas and energy products." }),
];

/** The QM demo list: one item per directory security, in order. */
export const DEMO_QM_LIST: readonly { readonly figi: string; readonly symbol: string }[] = DEMO_SECURITIES.map((s) => ({ figi: s.figi, symbol: s.symbol }));

const BY_SYMBOL = new Map(DEMO_SECURITIES.map((s) => [s.symbol, s]));
const BY_FIGI = new Map(DEMO_SECURITIES.map((s) => [s.figi, s]));

export function demoSecurityBySymbol(symbol: string): DemoSecurity | undefined {
  return BY_SYMBOL.get(symbol.toUpperCase());
}

export function demoSecurityByFigi(figi: string): DemoSecurity | undefined {
  return BY_FIGI.get(figi);
}

/**
 * The demo security for a FIGI, else for a symbol, else a generic synthetic profile
 * `<SYM> demo company` (US listing, USD, base price derived from the key's hash).
 */
export function resolveDemoSecurity(figi: string | undefined, symbol?: string): DemoSecurity {
  const byFigi = figi === undefined ? undefined : demoSecurityByFigi(figi);
  if (byFigi !== undefined) return byFigi;
  const bySym = symbol === undefined ? undefined : demoSecurityBySymbol(symbol);
  if (bySym !== undefined) return figi === undefined ? bySym : { ...bySym, figi };
  const sym = (symbol ?? "DEMO").toUpperCase();
  const h = fnv1a32(`generic|${figi ?? sym}`);
  const base: Seed = {
    symbol: sym,
    name: `${sym} demo company`,
    mic: "XNAS",
    base: 20 + (h % 20_000) / 100,
    sharesOut: 100_000_000 + (h % 900) * 1_000_000,
    employees: 1_000 + (h % 50_000),
    fyEnd: 12,
    what: "is a generic synthetic profile generated for an instrument outside the demo directory.",
  };
  const sec = US(base);
  return figi === undefined ? sec : { ...sec, figi };
}

/** Major currency for amounts (`GBp` -> `GBP`); used by the reference fixtures. */
export function majorCurrency(ccy: string): string {
  return ccy === "GBp" || ccy === "GBX" || ccy === "GBPp" ? "GBP" : ccy;
}
