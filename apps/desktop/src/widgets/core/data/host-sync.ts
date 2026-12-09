// SPEC-0006 A4.2 / cross-spec need X-06-A4-3: a daily-history widget asks the composition host to
// sync the listing, then re-reads storage through `fetch_ohlcv_arrow`. Bars never ride this call
// (S3/D4); the widget keeps no cache of its own (S4). Never used in demo mode.
// Vertical slice 2: `syncFundamentals` does the same for issuer fundamentals, re-read through
// `fetch_dataset_arrow` (`ref.profile`, `ref.snapshot`, `fa.statements`).
// Vertical slice 3: `syncMacro` syncs one closed macro dataset of a region (`macro_series` |
// `econ_calendar`, `BR` | `US`), re-read through `fetch_macro_*` / `fetch_econ_calendar_arrow`.
import type { DataHubClient } from "../../../registry/contracts";

/** `OhlcvSyncDto` (bindings.ts), as far as the widgets read it. */
interface OhlcvSyncDto {
  readonly state: "completed" | "fresh" | "running";
}

export type HostSyncResult =
  | { readonly kind: "reload" }
  | { readonly kind: "none" }
  | { readonly kind: "error"; readonly code: string; readonly lead: string; readonly rest: string };

/** How many `running` answers (each a 60 s host-side wait) are asked again before giving up. */
export const MAX_RUNNING_RETRIES = 4;
/** Cold start: while storage or the host is still starting, the sync is asked again this often… */
export const READY_RETRY_MS = 2_000;
/** …for at most this long (a panel restored at launch mounts before storage and the host are up). */
export const READY_WAIT_MS = 60_000;

export interface SyncOptions {
  /** Test seam: the wait between cold-start retries. */
  readonly sleep?: (ms: number) => Promise<void>;
}

/** Storage not open yet, or no host session yet: worth asking again shortly. */
export function isStarting(err: unknown): boolean {
  const { kind, code } = errorOf(err);
  return kind === "not_ready" || (kind === "host" && code === "HOST_UNAVAILABLE");
}

const EXCHANGE_TOKEN = /^[A-Z0-9]{2,8}$/;
const TICKER = /^[A-Za-z0-9_-]{1,32}$/;

/** `PETR4 B3` -> ticker `PETR4`, exchange `B3`; `AAPL` -> exchange null (the host needs one). */
export function parseListing(symbolDisplay: string): { ticker: string; exchange: string | null } | null {
  const parts = symbolDisplay.trim().split(/\s+/);
  const ticker = parts[0] ?? "";
  if (!TICKER.test(ticker)) return null;
  const second = parts[1]?.toUpperCase();
  return { ticker: ticker.toUpperCase(), exchange: second !== undefined && EXCHANGE_TOKEN.test(second) ? second : null };
}

function errorOf(err: unknown): { kind: string; code: string; field: string; reason: string } {
  if (typeof err !== "object" || err === null) return { kind: "unknown", code: "", field: "", reason: "" };
  const e = err as { kind?: unknown; detail?: { code?: unknown; field?: unknown; reason?: unknown } };
  return {
    kind: typeof e.kind === "string" ? e.kind : "unknown",
    code: typeof e.detail?.code === "string" ? e.detail.code : "",
    field: typeof e.detail?.field === "string" ? e.detail.field : "",
    reason: typeof e.detail?.reason === "string" ? e.detail.reason : "",
  };
}

/** Plain words for a raw-price refusal: brapi's plan serves only adjusted prices (`PRODUCER_BASIS`),
 *  or the route remembers that refusal (`PROVIDER_PLAN_UNSUPPORTED`; v0.1 routes only brapi for B3).
 *  Adjusted prices rebuilt into raw ones are never stored (SPEC-0026 §0.5.4, D3). */
export const RAW_PRICES_REFUSED_LEAD = "Your brapi plan does not include unadjusted prices,";
export const RAW_PRICES_REFUSED_REST = "so Brazilian price history cannot be stored. Use a plan with raw prices.";

/** What a sync fetches: daily bars (default), issuer fundamentals (vertical slice 2) or macro
 *  data (vertical slice 3). */
export type SyncKind = "history" | "fundamentals" | "macro";

/** The macro datasets and regions of `request_macro_sync` (closed). */
export type MacroDataset = "macro_series" | "econ_calendar";
export type MacroRegion = "BR" | "US";

/** The US macro source needs the user's FRED key (BYOK, KEYS row `fred_alfred`). */
export const FRED_KEY_LEAD = "Add your FRED key in KEYS.";
export const FRED_KEY_REST = "US macro data uses your own FRED API key.";

/** The one mapping from a failed sync to the typed empty state shown by G, DES and QM (white lead,
 *  dimmed continuation): a short plain sentence for every code a user can hit. Never echoes input. */
export function syncFailure(err: unknown, what: SyncKind = "history"): HostSyncResult {
  const { kind, code, field, reason } = errorOf(err);
  const fail = (c: string, lead: string, rest: string): HostSyncResult => ({ kind: "error", code: c, lead, rest });
  const fundamentals = what === "fundamentals";
  const macro = what === "macro";
  const failed = macro ? "Macro sync failed." : fundamentals ? "Fundamentals sync failed." : "History sync failed.";
  const storedOnly = macro ? "Showing stored data only." : fundamentals ? "Showing stored filings only." : "Showing stored bars only.";
  if (kind === "invalid_argument" && field === "exchange") {
    return fail("EXCHANGE_REQUIRED", "Qualify the symbol.", "Type it with its exchange, for example PETR4 B3.");
  }
  if (kind === "vault_locked") {
    const unlock = macro ? "Unlock it in KEYS to fetch US macro data." : fundamentals ? "Unlock it in KEYS to fetch filings." : "Unlock it in KEYS to fetch history.";
    return fail("VAULT_LOCKED", "Vault locked.", unlock);
  }
  if (kind === "credential_rejected") {
    // The host refused the stored SEC contact and said why (a static phrase, never the value).
    return fail("INVALID_CREDENTIAL", `Your SEC contact was rejected: ${reason === "" ? "it is not valid" : reason}.`, "Fix it in KEYS.");
  }
  if (kind !== "host") return fail(kind.toUpperCase(), failed, storedOnly);
  switch (code) {
    case "HOST_UNAVAILABLE":
    case "HOST_RESTARTED":
      return fail(code, "Data host offline.", storedOnly);
    case "MISSING_CREDENTIAL":
      // The only macro source with a credential is FRED (US); the only fundamentals source
      // with one is SEC EDGAR (its contact User-Agent).
      if (macro) return fail(code, FRED_KEY_LEAD, FRED_KEY_REST);
      return fundamentals
        ? fail(code, "Add your SEC contact in KEYS.", "SEC filings need a contact name and email.")
        : fail(code, "No API key for this market.", "Add one in KEYS.");
    case "IDENTITY_UNVERIFIED":
    case "IDENTITY_UNAVAILABLE":
    case "IDENTITY_MISMATCH":
      return fail(code, "Listing not verified.", "The symbol could not be matched to this instrument.");
    case "NO_ROUTE":
      if (macro) return fail(code, "No macro source for this region yet.", storedOnly);
      return fail(code, "No source for this exchange.", fundamentals ? "Filings are not available here yet." : "Daily history is not available here yet.");
    case "PRODUCER_BASIS":
    case "PROVIDER_PLAN_UNSUPPORTED":
      return fail(code, RAW_PRICES_REFUSED_LEAD, RAW_PRICES_REFUSED_REST);
    case "OPT_IN_REQUIRED":
      return fail(code, "Source needs setup.", "Check the provider in KEYS.");
    case "RATE_LIMITED":
    case "QUOTA_EXHAUSTED":
    case "BUSY":
      return fail(code, "Source busy.", "Try again later.");
    default:
      return fail(code === "" ? "HOST" : code, failed, `Code ${code === "" ? "HOST" : code}.`);
  }
}

/**
 * Asks the host to sync daily bars for `figi` (the listing typed as `symbolDisplay`). `reload` on
 * `completed` or `fresh`; a `running` answer is asked again (the host joins the same job) up to
 * MAX_RUNNING_RETRIES times while `alive()` holds.
 */
export async function syncDailyBars(
  hub: DataHubClient,
  figi: string,
  symbolDisplay: string,
  alive: () => boolean,
  opts: SyncOptions = {},
): Promise<HostSyncResult> {
  const listing = parseListing(symbolDisplay);
  if (listing === null) return { kind: "none" };
  const args = { figi, ticker: listing.ticker, exchange: listing.exchange, startDate: null, endDate: null, force: false };
  return runSync(hub, "request_ohlcv_sync", args, "history", alive, opts);
}

/**
 * Asks the host to sync issuer fundamentals for `figi` (the listing typed as `symbolDisplay`),
 * with the retry, cold-start and failure mapping of `syncDailyBars`. `reload` means the widget
 * re-reads `ref.profile` / `ref.snapshot` / `fa.statements` through `fetch_dataset_arrow`.
 */
export async function syncFundamentals(
  hub: DataHubClient,
  figi: string,
  symbolDisplay: string,
  alive: () => boolean,
  opts: SyncOptions = {},
): Promise<HostSyncResult> {
  const listing = parseListing(symbolDisplay);
  if (listing === null) return { kind: "none" };
  const args = { figi, ticker: listing.ticker, exchange: listing.exchange, force: false };
  return runSync(hub, "request_fundamentals_sync", args, "fundamentals", alive, opts);
}

/**
 * Asks the host to sync one closed macro dataset for a region (the region's whole catalog; the
 * UI never sends series ids), with the retry, cold-start and failure mapping of `syncDailyBars`.
 * `force` bypasses only the host's freshness cooldown (6 h series, 24 h calendar). `reload` means
 * the widget re-reads `fetch_macro_monitor_arrow` / `fetch_macro_vintages_arrow` /
 * `fetch_econ_calendar_arrow`. US `MISSING_CREDENTIAL` maps to "Add your FRED key in KEYS".
 */
export async function syncMacro(
  hub: DataHubClient,
  dataset: MacroDataset,
  region: MacroRegion,
  force: boolean,
  alive: () => boolean,
  opts: SyncOptions = {},
): Promise<HostSyncResult> {
  return runSync(hub, "request_macro_sync", { dataset, region, force }, "macro", alive, opts);
}

async function runSync(
  hub: DataHubClient,
  command: "request_ohlcv_sync" | "request_fundamentals_sync" | "request_macro_sync",
  args: Readonly<Record<string, unknown>>,
  what: SyncKind,
  alive: () => boolean,
  opts: SyncOptions,
): Promise<HostSyncResult> {
  const sleep = opts.sleep ?? ((ms: number) => new Promise<void>((r) => setTimeout(r, ms)));
  let waitedMs = 0;
  for (let attempt = 0; attempt <= MAX_RUNNING_RETRIES; ) {
    if (!alive()) return { kind: "none" };
    let dto: OhlcvSyncDto;
    try {
      dto = await hub.executeControlCommand<OhlcvSyncDto>(command, { args });
    } catch (err) {
      if (!isStarting(err) || waitedMs >= READY_WAIT_MS) return syncFailure(err, what);
      await sleep(READY_RETRY_MS);
      waitedMs += READY_RETRY_MS;
      continue;
    }
    attempt++;
    if (dto.state === "completed" || dto.state === "fresh") return { kind: "reload" };
  }
  return { kind: "none" };
}
