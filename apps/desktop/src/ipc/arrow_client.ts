// SPEC-0006 §4.4: binary Arrow IPC analytical queries. The `ArrayBuffer` returned by the
// `tauri::ipc::Response` commands is handed back exactly as received: no JSON decoding and no
// copy, so callers can transfer it (`postMessage(buf, [buf])`, SPEC-0008).
import { invoke } from "@tauri-apps/api/core";
import type { ArrowQueryRequest } from "../registry/contracts";
import type { MacroPitArrowArgs, OhlcvArrowArgs } from "./bindings";

/** Binary commands: hand-typed here, never in `bindings.ts` and never control commands. */
export const BINARY_COMMANDS = ["subscribe_topic", "fetch_ohlcv_arrow", "fetch_macro_pit_arrow"] as const;

export function queryArrowBatch(request: ArrowQueryRequest): Promise<ArrayBuffer> {
  switch (request.kind) {
    case "ohlcv": {
      const args: OhlcvArrowArgs = {
        figi: request.figi,
        startNs: request.startNs.toString(),
        endNs: request.endNs.toString(),
        mode: request.mode,
        asOfUtc: request.asOfUtc,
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
    default: {
      const unknownRequest: never = request;
      void unknownRequest;
      return Promise.reject(new Error("unknown arrow query kind"));
    }
  }
}
