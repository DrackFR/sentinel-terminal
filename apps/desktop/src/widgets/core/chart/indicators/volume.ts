// Volume pane (SPEC-0008 §4.4.4). Pure.

/** Per-bar fill role: 1 = `--up-fill`, −1 = `--down-fill`, 0 = `--line`. */
export type VolumeRole = 1 | -1 | 0;

export interface VolumeBars {
  /** The raw volume (a copy); NaN where missing, drawn as whitespace. */
  readonly volume: Float64Array;
  /** Fill role per bar. */
  readonly role: Int8Array;
}

/**
 * Raw volume plus its fill role: up when close ≥ open, down when close < open. With the open
 * missing the close is compared with the previous bar's close (index i − 1, never an earlier one);
 * when that comparison is impossible too (close missing, or open and previous close missing) the
 * role is 0 (`--line`).
 */
export function volumeBars(open: Float64Array, close: Float64Array, volume: Float64Array): VolumeBars {
  const len = volume.length;
  const vol = new Float64Array(len);
  const role = new Int8Array(len);
  for (let i = 0; i < len; i++) {
    const v = volume[i] as number;
    vol[i] = Number.isFinite(v) ? v : Number.NaN;
    const c = close[i] as number;
    if (!Number.isFinite(c)) continue;
    let ref = open[i] as number;
    if (!Number.isFinite(ref)) ref = i > 0 ? (close[i - 1] as number) : Number.NaN;
    if (!Number.isFinite(ref)) continue;
    role[i] = c >= ref ? 1 : -1;
  }
  return { volume: vol, role };
}
