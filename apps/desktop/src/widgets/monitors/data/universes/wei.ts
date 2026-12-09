// The WEI universes (SPEC-0021 §4.3, Amendment A2 key scheme). Sentinel-curated configuration:
// the order is the display order (Americas, EMEA, APAC). `id` is the host's index id (`idx:<CODE>`);
// the host alone knows each vendor symbol. `demoLevel` is the prototype's level (DEMO fixture only).

export type WeiRegion = "Americas" | "EMEA" | "APAC";

export const WEI_REGIONS: readonly WeiRegion[] = ["Americas", "EMEA", "APAC"];

export interface WeiIndex {
  /** Host index id (`idx:SPX`). */
  readonly id: string;
  readonly name: string;
  /** Short symbol shown in the `Tkr` column. */
  readonly tkr: string;
  readonly region: WeiRegion;
  /** IANA zone of the listing exchange (the `Time` column). */
  readonly tz: string;
  /** Level of the DEMO fixture (the prototype's value). */
  readonly demoLevel: number;
}

/** Universe id of the cash indices (the C1 key of `mkt.index_snapshot` / `mkt.bars_sparse`). */
export const WEI_CASH = "WEI.CASH";

const ix = (id: string, name: string, tkr: string, region: WeiRegion, tz: string, demoLevel: number): WeiIndex => ({
  id,
  name,
  tkr,
  region,
  tz,
  demoLevel,
});

export const WEI_CASH_INDICES: readonly WeiIndex[] = [
  ix("idx:DJI", "Dow Jones", "INDU", "Americas", "America/New_York", 47_852.31),
  ix("idx:SPX", "S&P 500", "SPX", "Americas", "America/New_York", 6_912.48),
  ix("idx:NDX", "Nasdaq 100", "NDX", "Americas", "America/New_York", 25_610.77),
  ix("idx:TSX", "S&P/TSX", "SPTSX", "Americas", "America/Toronto", 30_121.42),
  ix("idx:MXX", "Mexico IPC", "MEXBOL", "Americas", "America/Mexico_City", 61_204.18),
  ix("idx:IBOV", "Ibovespa", "IBOV", "Americas", "America/Sao_Paulo", 158_412.5),
  ix("idx:SX5E", "Euro Stoxx 50", "SX5E", "EMEA", "Europe/Berlin", 5_721.36),
  ix("idx:FTSE", "FTSE 100", "UKX", "EMEA", "Europe/London", 9_841.22),
  ix("idx:CAC", "CAC 40", "CAC", "EMEA", "Europe/Paris", 8_214.55),
  ix("idx:DAX", "DAX", "DAX", "EMEA", "Europe/Berlin", 24_631.8),
  ix("idx:IBEX", "IBEX 35", "IBEX", "EMEA", "Europe/Madrid", 16_823.4),
  ix("idx:FTSEMIB", "FTSE MIB", "FTSEMIB", "EMEA", "Europe/Rome", 44_918.02),
  ix("idx:OMXS30", "OMX Stockholm 30", "OMXS30", "EMEA", "Europe/Stockholm", 2_781.31),
  ix("idx:SMI", "Swiss Market Index", "SMI", "EMEA", "Europe/Zurich", 12_951.3),
  ix("idx:N225", "Nikkei 225", "NKY", "APAC", "Asia/Tokyo", 50_318.44),
  ix("idx:TOPIX", "TOPIX", "TPX", "APAC", "Asia/Tokyo", 3_352.18),
  ix("idx:HSI", "Hang Seng", "HSI", "APAC", "Asia/Hong_Kong", 26_402.11),
  ix("idx:CSI300", "CSI 300", "SHSZ300", "APAC", "Asia/Shanghai", 4_612.07),
  ix("idx:ASX200", "S&P/ASX 200", "AS51", "APAC", "Australia/Sydney", 8_721.9),
  ix("idx:KOSPI", "KOSPI", "KOSPI", "APAC", "Asia/Seoul", 3_951.26),
  ix("idx:NIFTY", "Nifty 50", "NIFTY", "APAC", "Asia/Kolkata", 26_184.35),
  ix("idx:TAIEX", "Taiex", "TWSE", "APAC", "Asia/Taipei", 27_486.9),
];

/** The indices FRED carries (keyed EOD fallback while personal-use sources are off). */
export const WEI_FRED_INDEX_IDS: ReadonlySet<string> = new Set(["idx:DJI", "idx:SPX", "idx:NDX"]);

const BY_ID: ReadonlyMap<string, WeiIndex> = new Map(WEI_CASH_INDICES.map((i) => [i.id, i] as const));

export function weiIndexById(id: string): WeiIndex | undefined {
  return BY_ID.get(id);
}
