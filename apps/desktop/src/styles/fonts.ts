// Self-hosted fonts (SIL OFL 1.1, @fontsource-variable packages). CSP-safe: no CSS import and no
// CDN. The v2 look (2026-12-10) sets every role in "JetBrains Mono"; Inter, Inter Tight and Unbounded
// stay bundled so the user can pick them per role (Settings > Appearance > Fonts). The packages name
// the families "Inter Variable" etc., while the tokens use the plain names, so the faces are registered through the CSSOM
// FontFace API under the token names, from the package files resolved by Vite `?url` imports.
import interLatinExt from "@fontsource-variable/inter/files/inter-latin-ext-wght-normal.woff2?url";
import interLatin from "@fontsource-variable/inter/files/inter-latin-wght-normal.woff2?url";
import interTightLatinExt from "@fontsource-variable/inter-tight/files/inter-tight-latin-ext-wght-normal.woff2?url";
import interTightLatin from "@fontsource-variable/inter-tight/files/inter-tight-latin-wght-normal.woff2?url";
import jetbrainsLatinExt from "@fontsource-variable/jetbrains-mono/files/jetbrains-mono-latin-ext-wght-normal.woff2?url";
import jetbrainsLatin from "@fontsource-variable/jetbrains-mono/files/jetbrains-mono-latin-wght-normal.woff2?url";
import unboundedLatinExt from "@fontsource-variable/unbounded/files/unbounded-latin-ext-wght-normal.woff2?url";
import unboundedLatin from "@fontsource-variable/unbounded/files/unbounded-latin-wght-normal.woff2?url";
import { getLogger } from "../telemetry/logger";

const log = getLogger("fonts");

export const FONT_FAMILIES = ["JetBrains Mono", "Inter", "Inter Tight", "Unbounded"] as const;
export type FontFamily = (typeof FONT_FAMILIES)[number];
/** Maximum wait before first paint. */
export const FONT_BLOCK_MS = 150;

// Unicode ranges of the fontsource latin / latin-ext subsets (5.3.1).
const LATIN_RANGE =
  "U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD";
const LATIN_EXT_RANGE =
  "U+0100-02BA,U+02BD-02C5,U+02C7-02CC,U+02CE-02D7,U+02DD-02FF,U+0304,U+0308,U+0329,U+1D00-1DBF,U+1E00-1E9F,U+1EF2-1EFF,U+2020,U+20A0-20AB,U+20AD-20C0,U+2113,U+2C60-2C7F,U+A720-A7FF";

export interface FontFaceSource {
  readonly family: FontFamily;
  readonly url: string;
  readonly subset: "latin" | "latin-ext";
  readonly weight: "100 900" | "200 900" | "100 800";
  readonly unicodeRange: string;
}

/** The eight faces, in registration order (the default face first). */
export const FONT_FACES: readonly FontFaceSource[] = [
  { family: "JetBrains Mono", url: jetbrainsLatin, subset: "latin", weight: "100 800", unicodeRange: LATIN_RANGE },
  { family: "JetBrains Mono", url: jetbrainsLatinExt, subset: "latin-ext", weight: "100 800", unicodeRange: LATIN_EXT_RANGE },
  { family: "Inter", url: interLatin, subset: "latin", weight: "100 900", unicodeRange: LATIN_RANGE },
  { family: "Inter", url: interLatinExt, subset: "latin-ext", weight: "100 900", unicodeRange: LATIN_EXT_RANGE },
  { family: "Inter Tight", url: interTightLatin, subset: "latin", weight: "100 900", unicodeRange: LATIN_RANGE },
  { family: "Inter Tight", url: interTightLatinExt, subset: "latin-ext", weight: "100 900", unicodeRange: LATIN_EXT_RANGE },
  { family: "Unbounded", url: unboundedLatin, subset: "latin", weight: "200 900", unicodeRange: LATIN_RANGE },
  { family: "Unbounded", url: unboundedLatinExt, subset: "latin-ext", weight: "200 900", unicodeRange: LATIN_EXT_RANGE },
];

type FontFaceCtor = new (family: string, source: string, descriptors?: FontFaceDescriptors) => FontFace;

/**
 * Adds the 8 FontFace objects (latin + latin-ext, weight "100 900" / Unbounded "200 900" / JetBrains Mono "100 800", display
 * "block") to `doc.fonts`. Resolves when the latin faces are loaded or after FONT_BLOCK_MS,
 * whichever comes first. Never rejects: a failed face is reported through telemetry (scope
 * "fonts", family only). No-op when FontFace is absent (jsdom).
 */
export function registerFonts(doc?: Document): Promise<void> {
  const target = doc ?? (typeof document === "undefined" ? undefined : document);
  const Ctor = (globalThis as { FontFace?: FontFaceCtor }).FontFace;
  if (target === undefined || typeof Ctor !== "function" || target.fonts === undefined) {
    return Promise.resolve();
  }
  const latinLoads: Promise<void>[] = [];
  for (const f of FONT_FACES) {
    let face: FontFace;
    try {
      face = new Ctor(f.family, `url("${f.url}") format("woff2")`, {
        weight: f.weight,
        style: "normal",
        display: "block",
        unicodeRange: f.unicodeRange,
      });
      target.fonts.add(face);
    } catch {
      log.warn("font face could not be registered", { family: f.family });
      continue;
    }
    if (f.subset === "latin") {
      let loading: Promise<unknown>;
      try {
        loading = Promise.resolve(face.load());
      } catch {
        loading = Promise.reject(new Error("load threw"));
      }
      latinLoads.push(
        loading.then(
          () => undefined,
          () => log.warn("font face failed to load", { family: f.family }),
        ),
      );
    }
  }
  return new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, FONT_BLOCK_MS);
    void Promise.all(latinLoads).then(() => {
      clearTimeout(timer);
      resolve();
    });
  });
}
