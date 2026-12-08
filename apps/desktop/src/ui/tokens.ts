// Cached design-token reads for canvas code (SPEC-0020 §4.12). DOM code uses CSS vars directly.
const cache = new Map<string, string>();

/** Computed value of a token on the document root (cached until clearTokenCache()). */
export function readToken(name: `--${string}`): string {
  const hit = cache.get(name);
  if (hit !== undefined) {
    return hit;
  }
  const value = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  cache.set(name, value);
  return value;
}

export function clearTokenCache(): void {
  cache.clear();
}
