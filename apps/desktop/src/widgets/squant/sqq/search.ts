// Reference search (SPEC-0016 §4.10): prefix + token match over name, namespace and doc, with a
// token index precomputed once at load so a keystroke is a few binary searches (budget p95 < 16 ms
// over the full registry).

export interface SearchDoc {
  /** Function name or field id. */
  readonly key: string;
  readonly kind: "function" | "field";
  readonly name: string;
  readonly namespace: string;
  readonly doc: string;
}

/** Match quality per field (lower is better). */
const W_NAME = 0;
const W_SEGMENT = 1;
const W_NAMESPACE = 2;
const W_DOC = 4;

function words(text: string): string[] {
  return text.toLowerCase().match(/[a-z0-9_]+/g) ?? [];
}

export class SqqSearchIndex {
  readonly docs: readonly SearchDoc[];
  /** Sorted unique tokens and, per token, (doc, weight) postings. */
  private readonly tokens: string[];
  private readonly postings: Map<string, Map<number, number>>;
  private readonly lowerNames: string[];

  constructor(docs: readonly SearchDoc[]) {
    this.docs = docs;
    this.postings = new Map();
    this.lowerNames = docs.map((d) => d.name.toLowerCase());
    docs.forEach((d, i) => {
      const name = d.name.toLowerCase();
      this.post(name, i, W_NAME);
      for (const seg of name.split(/[^a-z0-9]+/)) if (seg !== "") this.post(seg, i, W_SEGMENT);
      for (const seg of name.split(/[^a-z0-9_]+/)) if (seg !== "") this.post(seg, i, W_SEGMENT);
      this.post(d.namespace.toLowerCase(), i, W_NAMESPACE);
      for (const w of words(d.doc)) this.post(w, i, W_DOC);
    });
    this.tokens = [...this.postings.keys()].sort();
  }

  private post(token: string, doc: number, weight: number): void {
    let p = this.postings.get(token);
    if (p === undefined) {
      p = new Map();
      this.postings.set(token, p);
    }
    const cur = p.get(doc);
    if (cur === undefined || weight < cur) p.set(doc, weight);
  }

  /** First index in `tokens` whose value is ≥ `prefix`. */
  private lowerBound(prefix: string): number {
    let lo = 0;
    let hi = this.tokens.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if ((this.tokens[mid] as string) < prefix) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  /** Docs matching every query token by prefix, best first. Empty query → every doc in order. */
  query(q: string): SearchDoc[] {
    const trimmed = q.trim().toLowerCase();
    if (trimmed === "") return [...this.docs];
    const qTokens = trimmed.split(/[\s,()]+/).filter((t) => t !== "");
    let acc: Map<number, number> | undefined;
    for (const qt of qTokens) {
      const hits = new Map<number, number>();
      for (let i = this.lowerBound(qt); i < this.tokens.length; i += 1) {
        const tok = this.tokens[i] as string;
        if (!tok.startsWith(qt)) break;
        const exact = tok === qt ? 0 : 0.5;
        for (const [doc, w] of this.postings.get(tok) ?? []) {
          const score = w + exact;
          const cur = hits.get(doc);
          if (cur === undefined || score < cur) hits.set(doc, score);
        }
      }
      if (acc === undefined) acc = hits;
      else {
        const next = new Map<number, number>();
        for (const [doc, s] of acc) {
          const h = hits.get(doc);
          if (h !== undefined) next.set(doc, s + h);
        }
        acc = next;
      }
      if (acc.size === 0) return [];
    }
    const scored = [...(acc ?? new Map<number, number>())].map(([doc, s]) => {
      const name = this.lowerNames[doc] as string;
      const bonus = name === trimmed ? -20 : name.startsWith(trimmed) ? -10 : 0;
      return { doc, score: s + bonus };
    });
    scored.sort((a, b) => a.score - b.score || ((this.lowerNames[a.doc] as string) < (this.lowerNames[b.doc] as string) ? -1 : 1));
    return scored.map((x) => this.docs[x.doc] as SearchDoc);
  }
}
