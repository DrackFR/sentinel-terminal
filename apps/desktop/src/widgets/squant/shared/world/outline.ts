// Simplified world outline (public-domain 1:110m admin-0 outlines) for the Choropleth renderer and
// the Featured gallery thumbnails. Decoded once on first use and cached; ~10k vertices in total.
import { OUTLINE_DATA, OUTLINE_SCALE } from "./outline-data";

export interface CountryShape {
  /** ISO 3166-1 alpha-3 (user-assigned X.. codes for the few areas without one). */
  readonly iso3: string;
  /**
   * Closed rings (last point not repeated), each a flat [lon, lat, lon, lat, …] in degrees. Rings
   * crossing the antimeridian are continuous (|lon| may exceed 180 by a few degrees) and repeated
   * shifted by 360°, so a renderer clips its drawing to the −180…180 frame.
   */
  readonly rings: readonly Float32Array[];
}

/** Longitude/latitude extent of the bundled outline (equirectangular framing). */
export const OUTLINE_BOUNDS = { minLon: -180, maxLon: 180, minLat: -56, maxLat: 84 } as const;

const ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const DIGIT = new Int8Array(128).fill(-1);
for (let i = 0; i < ALPHABET.length; i += 1) DIGIT[ALPHABET.charCodeAt(i)] = i;

function decodeRing(s: string): Float32Array {
  const ints: number[] = [];
  let acc = 0;
  let mul = 1;
  for (let i = 0; i < s.length; i += 1) {
    const d = DIGIT[s.charCodeAt(i)] ?? -1;
    if (d < 0) continue;
    acc += (d & 31) * mul;
    if (d >= 32) {
      mul *= 32;
      continue;
    }
    ints.push(acc % 2 === 1 ? -(acc + 1) / 2 : acc / 2);
    acc = 0;
    mul = 1;
  }
  const out = new Float32Array(ints.length - (ints.length % 2));
  let x = 0;
  let y = 0;
  for (let i = 0; i + 1 < ints.length; i += 2) {
    x += ints[i] ?? 0;
    y += ints[i + 1] ?? 0;
    out[i] = x / OUTLINE_SCALE;
    out[i + 1] = y / OUTLINE_SCALE;
  }
  return out;
}

/** Pure decoder of the compact outline string (exported for tests). */
export function decodeOutline(data: string): CountryShape[] {
  const shapes: CountryShape[] = [];
  for (const rec of data.split("|")) {
    if (rec.length < 4) continue;
    const rings = rec
      .slice(3)
      .split(";")
      .map(decodeRing)
      .filter((r) => r.length >= 6);
    if (rings.length > 0) shapes.push({ iso3: rec.slice(0, 3), rings });
  }
  return shapes;
}

let cache: readonly CountryShape[] | undefined;

/** Every country shape, decoded once and cached for the session. */
export function worldOutline(): readonly CountryShape[] {
  cache ??= Object.freeze(decodeOutline(OUTLINE_DATA));
  return cache;
}
