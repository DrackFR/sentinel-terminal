// SPEC-0006 A4: typed TypeScript wrappers for the host bridge control commands. A rejected call
// rejects with the `IpcError` value ({ kind, detail }); a secret argument is never logged, stored
// or echoed here (Rule S5): it goes straight into `invoke` and the caller clears its input.
import { invoke } from "@tauri-apps/api/core";
import type {
  FundamentalsSyncArgs,
  HostStatusDto,
  OhlcvSyncArgs,
  OhlcvSyncDto,
  PersonalBbEntryDto,
  PersonalBbImportDto,
  PersonalBbScanDto,
  SecretMetadataDto,
} from "./bindings";

export type {
  FundamentalsSyncArgs,
  HostStatusDto,
  OhlcvSyncArgs,
  OhlcvSyncDto,
  PersonalBbEntryDto,
  PersonalBbImportDto,
  PersonalBbScanDto,
  SecretMetadataDto,
};

/** The host bridge surface the KEYS panel uses (injectable for tests). */
export interface HostApi {
  status(): Promise<HostStatusDto>;
  restart(): Promise<void>;
  unlockVault(passphrase: string): Promise<void>;
  lockVault(): Promise<void>;
  listKeys(): Promise<SecretMetadataDto[]>;
  putKey(providerId: string, keyName: string, secret: string): Promise<void>;
  deleteKey(providerId: string, keyName: string): Promise<void>;
  /** "Import from PersonalBB": which of its credentials exist (names only; Windows only). */
  personalbbScan(): Promise<PersonalBbScanDto>;
  /** Copies the named PersonalBB credentials into the vault inside Rust; no value crosses here.
   *  A row whose Sentinel key is already set is skipped unless its name is also in `overwrite`. */
  personalbbImport(names: string[], overwrite: string[]): Promise<PersonalBbImportDto>;
}

type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

export function createHostApi(call: Invoke = invoke): HostApi {
  return {
    status: () => call<HostStatusDto>("host_status"),
    restart: () => call<null>("host_restart").then(() => undefined),
    unlockVault: (passphrase) => call<null>("vault_unlock", { passphrase }).then(() => undefined),
    lockVault: () => call<null>("vault_lock").then(() => undefined),
    listKeys: () => call<SecretMetadataDto[]>("list_byok_metadata"),
    putKey: (providerId, keyName, secret) =>
      call<null>("byok_put_secret", { args: { providerId, keyName, secret } }).then(() => undefined),
    deleteKey: (providerId, keyName) => call<null>("byok_delete_secret", { providerId, keyName }).then(() => undefined),
    personalbbScan: () => call<PersonalBbScanDto>("personalbb_scan"),
    personalbbImport: (names, overwrite) => call<PersonalBbImportDto>("personalbb_import", { names, overwrite }),
  };
}

export function requestOhlcvSync(args: OhlcvSyncArgs): Promise<OhlcvSyncDto> {
  return invoke<OhlcvSyncDto>("request_ohlcv_sync", { args });
}

/** Vertical slice 2: syncs one listing's issuer fundamentals (same outcome shape as bars). */
export function requestFundamentalsSync(args: FundamentalsSyncArgs): Promise<OhlcvSyncDto> {
  return invoke<OhlcvSyncDto>("request_fundamentals_sync", { args });
}

/** The `kind` / `detail.code` of a rejected call (never the payload). */
export function ipcErrorCode(err: unknown): string {
  if (typeof err !== "object" || err === null) return "unknown";
  const e = err as { kind?: unknown; detail?: { code?: unknown } };
  const kind = typeof e.kind === "string" ? e.kind : "unknown";
  return kind === "host" && typeof e.detail?.code === "string" ? e.detail.code : kind;
}
