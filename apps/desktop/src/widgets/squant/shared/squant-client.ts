// Type-only copy of the SPEC-0015 §4.10 desktop client contract (SPEC-0016 §4.15). Structurally
// identical to `apps/desktop/src/ipc/squant` (SPEC-0015 M3); M2 deletes this copy and pins equality
// with an `expectTypeOf` test.

export interface SquantEvent {
  readonly topic: string;
  readonly payload: unknown;
}

export interface SquantClient {
  control<TRes>(op: string, payload: unknown): Promise<TRes>;
  arrow(op: string, payload: unknown): Promise<ArrayBuffer>;
  events(onEvent: (e: SquantEvent) => void): Promise<() => Promise<void>>;
}
