// MOST model (SPEC-0021 §4.6, A3): pure selection of the ranked rows and the honest state of each asset
// class. The host ranks (it alone sees the universe); the UI only filters by class and direction.
import type { MoverDirection, MoverRow, Movers, MoversClass } from "../data/datasets";
import { glcoContractById } from "../data/universes/glco";
import { needsPersonalUse, NOT_KNOWN_AS_OF, reasonText } from "../shared/panel";

export type MostClass = "equity" | "commodity" | "fx" | "bond" | "crypto";
export type MostDirection = MoverDirection | "both";

export const MOST_MARKETS: readonly { readonly id: string; readonly label: string }[] = [
  { id: "US", label: "United States" },
  { id: "BR", label: "Brazil (B3)" },
  { id: "EU", label: "Europe" },
  { id: "ASIA", label: "Asia" },
  { id: "GLOBAL", label: "Global" },
];
export const MOST_WINDOWS: readonly string[] = ["1D", "5D", "1M", "YTD"];
export const MOST_CLASSES: readonly { readonly id: MostClass; readonly label: string }[] = [
  { id: "equity", label: "Equities" },
  { id: "commodity", label: "Commodities" },
  { id: "fx", label: "FX" },
  { id: "bond", label: "Bonds" },
  { id: "crypto", label: "Crypto" },
];
export const MOST_DIRECTIONS: readonly { readonly id: MostDirection; readonly label: string }[] = [
  { id: "gainers", label: "Gainers" },
  { id: "losers", label: "Losers" },
  { id: "both", label: "Both" },
  { id: "active", label: "Active" },
];
/** True when the host should be asked again soon (a refresh runs, or a fresh capture was withheld). */
export function moversUnsettled(m: Movers): boolean {
  return m.refreshing || m.classes.some((c) => c.state === "pending" || c.reason === NOT_KNOWN_AS_OF);
}

/** Display name: the GLCO contract name for a commodity (the host sends the root), else the listing name. */
export function moverName(r: MoverRow): string {
  return r.assetClass === "commodity" ? (glcoContractById(r.instrument)?.name ?? r.name) : r.name;
}

/** Rows per direction asked of the host. */
export const MOST_N = 20;

/** The rows of one class and direction, host rank order ("both" = gainers then losers). */
export function moverRows(m: Movers, cls: MostClass, direction: MostDirection): MoverRow[] {
  const want = (d: MoverDirection): boolean => (direction === "both" ? d === "gainers" || d === "losers" : d === direction);
  const order: Record<MoverDirection, number> = { gainers: 0, losers: 1, active: 2 };
  return m.rows
    .filter((r) => r.assetClass === cls && want(r.direction))
    .sort((a, b) => order[a.direction] - order[b.direction] || a.rank - b.rank);
}

export interface ClassState {
  readonly lead: string;
  readonly rest: string;
}

/** Why a class shows no rows, or null when it has rows to show. */
export function classState(m: Movers, cls: MostClass, direction: MostDirection, rows: readonly MoverRow[]): ClassState | null {
  if (rows.length > 0) return null;
  const label = MOST_CLASSES.find((c) => c.id === cls)?.label ?? cls;
  const c: MoversClass | undefined = m.classes.find((x) => x.assetClass === cls);
  if (c === undefined) return { lead: `No source for ${label} movers yet.`, rest: "Equities and commodities are served; this class needs a provider Sentinel does not have." };
  if (c.state === "pending" || c.reason === NOT_KNOWN_AS_OF) return { lead: `Loading ${label.toLowerCase()} movers…`, rest: "The first scan is running; the panel asks again on its own." };
  if (c.state === "unavailable") {
    if (needsPersonalUse(c.reason))
      return { lead: `${label} movers need personal-use sources.`, rest: "Turn on personal-use sources in Settings (unofficial, delayed, never redistributed)." };
    return { lead: `${label} movers are unavailable.`, rest: `The source did not answer (${reasonText(c.reason)}).` };
  }
  if (direction === "active" && cls === "commodity") return { lead: "No volume ranking for commodities.", rest: "Front-month futures carry no comparable traded value; use Gainers or Losers." };
  return { lead: "No movers in this window.", rest: "Nothing in the universe moved in this direction." };
}
