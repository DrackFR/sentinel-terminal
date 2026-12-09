// The GLCO universe (SPEC-0021 §4.5, Amendment A3): front-month futures, Sentinel-curated. The order is the
// display order inside each group. `id` is the host's id (`cmd:<ROOT>`); the host alone knows the vendor
// symbols. `demoLevel` feeds the DEMO fixture only.

export type GlcoGroup = "Energy" | "Metals" | "Agriculture" | "Livestock";

export const GLCO_GROUPS: readonly GlcoGroup[] = ["Energy", "Metals", "Agriculture", "Livestock"];

export interface GlcoContract {
  readonly id: string;
  readonly name: string;
  /** Root symbol shown in the `Tkr` column. */
  readonly root: string;
  readonly group: GlcoGroup;
  /** Listing venue (NYM, CMX, CBT, KCB, NYB, CME, ICE). */
  readonly venue: string;
  /** Quote unit. */
  readonly unit: string;
  readonly tz: string;
  readonly demoLevel: number;
}

/** Universe id of the default list (the C1 key of `mkt.index_snapshot`). */
export const GLCO_DEFAULT = "GLCO.DEFAULT";

const NY = "America/New_York";
const CHI = "America/Chicago";
const c = (root: string, name: string, group: GlcoGroup, venue: string, unit: string, tz: string, demoLevel: number): GlcoContract => ({
  id: `cmd:${root}`,
  name,
  root,
  group,
  venue,
  unit,
  tz,
  demoLevel,
});

export const GLCO_CONTRACTS: readonly GlcoContract[] = [
  c("CL", "WTI crude", "Energy", "NYM", "$/bbl", NY, 68.42),
  c("BZ", "Brent crude", "Energy", "NYM", "$/bbl", NY, 72.15),
  c("HO", "Heating oil", "Energy", "NYM", "$/gal", NY, 2.318),
  c("RB", "Gasoline RBOB", "Energy", "NYM", "$/gal", NY, 1.986),
  c("NG", "Natural gas HH", "Energy", "NYM", "$/MMBtu", NY, 4.212),
  c("TTF", "Natural gas TTF", "Energy", "ICE", "€/MWh", NY, 31.6),
  c("GC", "Gold", "Metals", "CMX", "$/oz", NY, 4_205.3),
  c("SI", "Silver", "Metals", "CMX", "$/oz", NY, 58.12),
  c("PL", "Platinum", "Metals", "NYM", "$/oz", NY, 1_642.5),
  c("PA", "Palladium", "Metals", "NYM", "$/oz", NY, 1_471.0),
  c("HG", "Copper", "Metals", "CMX", "$/lb", NY, 5.312),
  c("ALI", "Aluminium", "Metals", "CMX", "$/t", NY, 2_841.0),
  c("ZC", "Corn", "Agriculture", "CBT", "¢/bu", CHI, 441.25),
  c("ZS", "Soybeans", "Agriculture", "CBT", "¢/bu", CHI, 1_098.5),
  c("ZW", "Wheat SRW", "Agriculture", "CBT", "¢/bu", CHI, 538.75),
  c("KE", "Wheat HRW", "Agriculture", "KCB", "¢/bu", CHI, 522.0),
  c("ZL", "Soybean oil", "Agriculture", "CBT", "¢/lb", CHI, 51.84),
  c("ZM", "Soybean meal", "Agriculture", "CBT", "$/st", CHI, 312.4),
  c("KC", "Coffee", "Agriculture", "NYB", "¢/lb", NY, 381.15),
  c("SB", "Sugar #11", "Agriculture", "NYB", "¢/lb", NY, 14.82),
  c("CC", "Cocoa", "Agriculture", "NYB", "$/t", NY, 5_912.0),
  c("CT", "Cotton", "Agriculture", "NYB", "¢/lb", NY, 64.18),
  c("OJ", "Orange juice", "Agriculture", "NYB", "¢/lb", NY, 182.4),
  c("LE", "Live cattle", "Livestock", "CME", "¢/lb", CHI, 228.6),
  c("HE", "Lean hogs", "Livestock", "CME", "¢/lb", CHI, 84.35),
  c("GF", "Feeder cattle", "Livestock", "CME", "¢/lb", CHI, 331.9),
];

const BY_ID: ReadonlyMap<string, GlcoContract> = new Map(GLCO_CONTRACTS.map((x) => [x.id, x] as const));

export function glcoContractById(id: string): GlcoContract | undefined {
  return BY_ID.get(id);
}
