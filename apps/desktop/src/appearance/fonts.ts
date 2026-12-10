// User fonts, one per text role (Settings > Appearance > Fonts; PersonalBB FONTS port). Proprietary typefaces are
// never bundled: for each role the user names a font installed on the system or loads a font file they are
// licensed to use. Files are binary, so they stay in this machine's IndexedDB (one record per role, shared by
// every window of the app); the host-owned prefs only record the choice and the file name.
import { getLogger } from "../telemetry/logger";
import type { FontRole, RoleFont } from "./prefs";

const log = getLogger("appearance");

const DB = "sentinel-fonts";
const STORE = "files";
/** Largest font file accepted (bytes). */
export const MAX_FONT_BYTES = 16 * 1024 * 1024;

interface FontRec {
  name: string;
  data: ArrayBuffer;
}

function hasIdb(): boolean {
  return typeof indexedDB !== "undefined";
}

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, 1);
    req.onupgradeneeded = () => req.result.createObjectStore(STORE);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("indexedDB open failed"));
  });
}

async function idb<T>(mode: IDBTransactionMode, fn: (s: IDBObjectStore) => IDBRequest): Promise<T> {
  const db = await openDb();
  try {
    return await new Promise<T>((resolve, reject) => {
      const req = fn(db.transaction(STORE, mode).objectStore(STORE));
      req.onsuccess = () => resolve(req.result as T);
      req.onerror = () => reject(req.error ?? new Error("indexedDB request failed"));
    });
  } finally {
    db.close();
  }
}

type FontFaceCtor = new (family: string, source: ArrayBuffer | string) => FontFace;

function fontFaceCtor(): FontFaceCtor | undefined {
  const c = (globalThis as { FontFace?: FontFaceCtor }).FontFace;
  return typeof c === "function" ? c : undefined;
}

/** FontFace family registered for a role's file. */
export const fileFamily = (role: FontRole): string => `Sentinel Font ${role}`;

/** Loaded face per role, keyed by the stored file name so an unchanged choice is not parsed again. */
const faces = new Map<FontRole, { key: string; face: FontFace }>();

/** Validates and stores a font file for a role. Rejects files that are not fonts or are too large. */
export async function storeFontFile(role: FontRole, file: File): Promise<void> {
  if (file.size > MAX_FONT_BYTES) throw new Error("The font file is larger than 16 MB.");
  const Ctor = fontFaceCtor();
  if (Ctor === undefined || !hasIdb()) throw new Error("Font files are not supported here.");
  const data = await file.arrayBuffer();
  try {
    await new Ctor("sentinel-font-probe", data).load();
  } catch {
    throw new Error("That file is not a font this app can read.");
  }
  await idb("readwrite", (s) => s.put({ name: file.name, data } satisfies FontRec, role));
  markStale(role);
}

export async function dropFontFile(role: FontRole): Promise<void> {
  if (!hasIdb()) return;
  try {
    await idb("readwrite", (s) => s.delete(role));
  } catch {
    // nothing stored
  }
}

/** Forces the role's file to be read again (a new file may carry the same name). */
export function markStale(role: FontRole): void {
  const f = faces.get(role);
  if (f !== undefined) f.key = "";
}

export function markAllStale(): void {
  for (const f of faces.values()) f.key = "";
}

/** CSS family list entry for a role's choice (`"Name", `), or "" to inherit. */
export async function familyFor(role: FontRole, choice: RoleFont | undefined, doc: Document = document): Promise<string> {
  if (choice === undefined) return "";
  if (choice.source === "system") return `"${choice.name.replace(/["\\]/g, "")}", `;
  const Ctor = fontFaceCtor();
  if (Ctor === undefined || !hasIdb() || doc.fonts === undefined) return "";
  try {
    const cached = faces.get(role);
    if (cached !== undefined && cached.key === choice.name) return `"${fileFamily(role)}", `;
    const rec = await idb<FontRec | undefined>("readonly", (s) => s.get(role));
    if (rec === undefined) return "";
    const face = new Ctor(fileFamily(role), rec.data);
    await face.load();
    if (cached !== undefined) doc.fonts.delete(cached.face);
    doc.fonts.add(face);
    faces.set(role, { key: choice.name, face });
    return `"${fileFamily(role)}", `;
  } catch {
    log.warn("font file could not be loaded", { role });
    return "";
  }
}

/** Removes the faces of roles that no longer use a file. */
export function pruneFaces(fonts: Partial<Record<FontRole, RoleFont>>, doc: Document = document): void {
  for (const [role, f] of faces) {
    if (fonts[role]?.source !== "file") {
      doc.fonts?.delete(f.face);
      faces.delete(role);
    }
  }
}

/**
 * Whether an installed (or bundled) font answers to this name. `document.fonts.check` alone says true for any
 * local name in Chromium, so the text is also measured against the three generic families: a real font changes
 * the width of at least one of them.
 */
export function fontAvailable(name: string, doc: Document = document): boolean {
  const n = name.replace(/["\\]/g, "").trim();
  if (n === "") return false;
  try {
    if (doc.fonts !== undefined && !doc.fonts.check(`12px "${n}"`)) return false;
  } catch {
    return false;
  }
  const ctx = doc.createElement("canvas").getContext("2d");
  if (ctx === null) return true;
  const text = "mmmmmmmmmmlli 0123456789 WQ@";
  return ["monospace", "serif", "sans-serif"].some((base) => {
    ctx.font = `48px ${base}`;
    const w = ctx.measureText(text).width;
    ctx.font = `48px "${n}", ${base}`;
    return ctx.measureText(text).width !== w;
  });
}
