// Synthetic demo securities (SPEC-0016 §4.13): "Demo Co 01…", sectors "Sector A…", FIGI-shaped ids
// that exist only on the demo path (prefix `DMG`, never a real allocation range).

export const DEMO_AS_OF = "2026-12-07T21:00:00Z";
export const DEMO_AS_OF_DATE = "2026-12-07";

export const SECTORS = ["Sector A", "Sector B", "Sector C", "Sector D", "Sector E", "Sector F", "Sector G", "Sector H"] as const;

export interface DemoSecurity {
  readonly figi: string;
  readonly ticker: string;
  readonly name: string;
  readonly sector: string;
}

const pad2 = (n: number): string => String(n).padStart(2, "0");

/** `FIGI:DMG00DEMO{nn}{check}` — 12 characters after the prefix, synthetic only. */
export function demoFigi(i: number, family = "DEMO"): string {
  const body = `DMG00${family.slice(0, 4).padEnd(4, "X")}${pad2(i)}`;
  return `FIGI:${body}${i % 10}`;
}

/** `n` securities spread round-robin over the first `sectors` sectors. */
export function demoEquities(n: number, sectors: number): DemoSecurity[] {
  const out: DemoSecurity[] = [];
  for (let i = 1; i <= n; i += 1) {
    out.push({
      figi: demoFigi(i),
      ticker: `DMO${pad2(i)}`,
      name: `Demo Co ${pad2(i)}`,
      sector: SECTORS[(i - 1) % sectors] as string,
    });
  }
  return out;
}

/** Demo benchmark index (synthetic). */
export const DEMO_INDEX = { id: "IDX:DEMO50", name: "Demo Index 50", figi: "FIGI:DMG00DIDX500" } as const;
