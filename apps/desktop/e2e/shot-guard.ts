// Guards of the single-capture harness (SPEC-0020 §4.14, PersonalBB P-29 (semantics)). Pure: throws
// an Error naming the violated guard before any navigation or write.
import * as os from "node:os";
import * as path from "node:path";

/** Repository root (apps/desktop/e2e -> repo). Playwright runs from apps/desktop. */
export const REPO_ROOT = path.resolve(process.cwd(), "../..");

function norm(p: string): string {
  const r = path.resolve(p);
  return process.platform === "win32" ? r.toLowerCase() : r;
}

function isUnder(child: string, parent: string): boolean {
  const c = norm(child);
  const p = norm(parent);
  return c === p || c.startsWith(p.endsWith(path.sep) ? p : p + path.sep);
}

/**
 * (a) local base URL on any port but 1420; (b) the URL carries demo=1; (c) the output path sits
 * under docs/screenshots/ or the OS temp dir and never under docs/design/.
 */
export function assertShotTarget(baseUrl: string, url: string, outPath: string): void {
  let base: URL;
  try {
    base = new URL(baseUrl);
  } catch {
    throw new Error(`guard (a) local URL only: unparsable base URL ${baseUrl}`);
  }
  if (base.protocol !== "http:" || (base.hostname !== "127.0.0.1" && base.hostname !== "localhost")) {
    throw new Error(`guard (a) local URL only: ${baseUrl}`);
  }
  if (base.port === "1420") {
    throw new Error("guard (a) local URL only: port 1420 is the running dev instance");
  }
  const full = new URL(url, base);
  if (full.origin !== base.origin) {
    throw new Error(`guard (a) local URL only: ${full.origin}`);
  }
  if (full.searchParams.get("demo") !== "1") {
    throw new Error(`guard (b) demo only: ${url} has no demo=1`);
  }
  const out = path.isAbsolute(outPath) ? outPath : path.resolve(REPO_ROOT, outPath);
  if (isUnder(out, path.join(REPO_ROOT, "docs", "design"))) {
    throw new Error(`guard (c) safe output path: ${outPath} is under docs/design`);
  }
  if (!isUnder(out, path.join(REPO_ROOT, "docs", "screenshots")) && !isUnder(out, os.tmpdir())) {
    throw new Error(`guard (c) safe output path: ${outPath} is outside docs/screenshots and the temp dir`);
  }
}
