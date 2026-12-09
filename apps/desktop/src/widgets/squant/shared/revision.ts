// Notebook revision (SPEC-0016 §4.8.2): hex(SHA-256(canonical)), canonical = the compact UTF-8 JSON
// array [[id, cell_type, source], …] over all cells in order, `\r\n` normalized to `\n`.

export interface RevisionCell {
  readonly id: string;
  readonly type: string;
  readonly source: string;
}

export function canonicalCells(cells: readonly RevisionCell[]): string {
  return JSON.stringify(cells.map((c) => [c.id, c.type, c.source.replace(/\r\n/g, "\n")]));
}

export async function notebookRevision(cells: readonly RevisionCell[]): Promise<string> {
  const bytes = new TextEncoder().encode(canonicalCells(cells));
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}
