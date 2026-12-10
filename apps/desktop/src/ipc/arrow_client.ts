// SPEC-0006 §4.4: binary Arrow IPC analytical queries. The `ArrayBuffer` returned by the
// `tauri::ipc::Response` commands is handed back exactly as received: no JSON decoding and no
// copy, so callers can transfer it (`postMessage(buf, [buf])`, SPEC-0008).
import { invoke } from "@tauri-apps/api/core";
import type { ArrowQueryRequest } from "../registry/contracts";
import type {
  DatasetArrowArgs,
  EconCalendarArrowArgs,
  IpcError,
  MacroMonitorArrowArgs,
  MacroPitArrowArgs,
  MacroVintagesArrowArgs,
  OhlcvArrowArgs,
} from "./bindings";

/** Binary commands: hand-typed here, never in `bindings.ts` and never control commands. */
export const BINARY_COMMANDS = [
  "subscribe_topic",
  "fetch_ohlcv_arrow",
  "fetch_macro_pit_arrow",
  "fetch_dataset_arrow",
  "fetch_macro_vintages_arrow",
  "fetch_macro_monitor_arrow",
  "fetch_econ_calendar_arrow",
] as const;

// Vertical slice 3 (macro): every read takes a mandatory `asOfUtc` (Rule D3; the host-side
// command refuses a missing one). The buffers are returned exactly as received.

/** Every stored vintage of one macro series knowable at `asOfUtc` (the revisions table). */
export function fetchMacroVintagesArrow(args: MacroVintagesArrowArgs & { readonly asOfUtc: string }): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("fetch_macro_vintages_arrow", { args });
}

/** The `ECO` monitor (two latest observation dates per catalog series) at `asOfUtc`. */
export function fetchMacroMonitorArrow(args: MacroMonitorArrowArgs & { readonly asOfUtc: string }): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("fetch_macro_monitor_arrow", { args });
}

/** The `ECAL` calendar at `asOfUtc`, with `display_state`, `actual`, `actual_known_at` and `actual_series_id`. */
export function fetchEconCalendarArrow(args: EconCalendarArrowArgs & { readonly asOfUtc: string }): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("fetch_econ_calendar_arrow", { args });
}

/**
 * C1 datasets `fetch_dataset_arrow` serves live (vertical slice 2). Every other dataset id is
 * refused with `not_ready` here, without an IPC call, so the demo fallback keeps serving it.
 */
export const SERVED_DATASETS: ReadonlySet<string> = new Set(["ref.profile", "ref.snapshot", "fa.statements", "mkt.index_snapshot", "mkt.bars_sparse",
  "mkt.movers", "mkt.heatmap", "mkt.grid_bars",
  "crypto.snapshot", "crypto.session_ref", "crypto.bars", "news.backlog", "news.sources",
  "cb.metrics", "cb.decisions", "cb.calendar", "cb.forecasts", "rates.curves",
  "opt.chain", "opt.overview", "fx.snapshot", "perp.book", "perp.trades", "perp.funding", "perp.context", "allq.quotes",
  "eq.analyst", "eq.estimates", "eq.earnings", "eq.dividends", "eq.holders", "eq.short", "eq.screen",
  "eq.model", "eq.events", "eq.sectors", "cf.filings", "cf.view", "ra.ratios", "kpi.summary", "stat.returns",
  "pred.markets", "pred.book", "pred.history", "news.security", "ipo.calendar", "halt.list", "trend.list",
]);

/** Intraday intervals the host serves (`market.intraday`, SPEC-0011 C2 Amendment). */
export const INTRADAY_SERVED: ReadonlySet<string> = new Set(["1m", "5m", "15m"]);

/**
 * The `ECO` / `ECAL` reads (vertical slice 3) ride the frozen A2 `'analytics'` query kind, so the
 * widgets keep reading through their DataHub client (S4). Closed op list; arguments are checked
 * for their type only (the commands validate values and refuse a missing `asOfUtc`, D3).
 */
export const MACRO_ANALYTICS_OPS = ["macro.monitor", "macro.vintages", "macro.pit", "econ.calendar"] as const;

function optStr(v: unknown): string | null {
  return typeof v === "string" && v !== "" ? v : null;
}

function macroAnalytics(op: string, args: Readonly<Record<string, unknown>>, asOfUtc: string): Promise<ArrayBuffer> | null {
  switch (op) {
    case "macro.monitor":
      return fetchMacroMonitorArrow({ region: String(args["region"] ?? ""), focus: args["focus"] === true, asOfUtc });
    case "macro.vintages":
      return fetchMacroVintagesArrow({ seriesId: String(args["seriesId"] ?? ""), obsFrom: optStr(args["obsFrom"]), obsTo: optStr(args["obsTo"]), asOfUtc });
    case "macro.pit": {
      const pit: MacroPitArrowArgs = { seriesId: String(args["seriesId"] ?? ""), asOfUtc, includePreliminary: true, startDate: optStr(args["startDate"]) };
      return invoke<ArrayBuffer>("fetch_macro_pit_arrow", { args: pit });
    }
    case "econ.calendar": {
      const regions = Array.isArray(args["regions"]) ? args["regions"].filter((r): r is string => typeof r === "string") : [];
      return fetchEconCalendarArrow({ fromUtc: String(args["fromUtc"] ?? ""), toUtc: String(args["toUtc"] ?? ""), regions, asOfUtc });
    }
    default:
      return null;
  }
}

function notReady(component: string): Promise<never> {
  const err: IpcError = { kind: "not_ready", detail: { component } };
  return Promise.reject(err);
}

export function queryArrowBatch(request: ArrowQueryRequest): Promise<ArrayBuffer> {
  switch (request.kind) {
    case "ohlcv": {
      const intraday = request.interval !== undefined && request.interval !== "1d";
      // SPEC-0011 C2 Amendment: the host serves 1m/5m/15m bars of a known listing (display-only).
      if (intraday && (request.listing === undefined || !INTRADAY_SERVED.has(request.interval ?? ""))) {
        return notReady("fetch_ohlcv_arrow.interval");
      }
      const args: OhlcvArrowArgs = {
        figi: request.figi,
        startNs: request.startNs.toString(),
        endNs: request.endNs.toString(),
        mode: request.mode,
        asOfUtc: request.asOfUtc,
        ...(intraday && request.listing !== undefined
          ? { interval: request.interval ?? null, ticker: request.listing.ticker, exchange: request.listing.exchange }
          : {}),
      };
      return invoke<ArrayBuffer>("fetch_ohlcv_arrow", { args });
    }
    case "macro_pit": {
      const args: MacroPitArrowArgs = {
        seriesId: request.seriesId,
        asOfUtc: request.asOfUtc,
        includePreliminary: request.includePreliminary,
      };
      return invoke<ArrayBuffer>("fetch_macro_pit_arrow", { args });
    }
    case "dataset": {
      if (!SERVED_DATASETS.has(request.dataset)) return notReady("fetch_dataset_arrow");
      const args: DatasetArrowArgs = {
        dataset: request.dataset,
        key: request.key,
        params: { ...request.params },
        asOfUtc: request.asOfUtc,
      };
      return invoke<ArrayBuffer>("fetch_dataset_arrow", { args });
    }
    case "analytics": {
      return macroAnalytics(request.op, request.args, request.asOfUtc) ?? notReady("fetch_analytics_arrow");
    }
    case "squant_op": {
      return notReady("squant_arrow");
    }
    default: {
      const unknownRequest: never = request;
      void unknownRequest;
      return Promise.reject(new Error("unknown arrow query kind"));
    }
  }
}
