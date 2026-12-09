// SPEC-0006 §4.5: identity-resolution hook (Rule D1). Read-only: maps an `IdentityQuery` to
// `resolve_identity`, which never fabricates a FIGI. Null fields are omitted so the result
// satisfies `exactOptionalPropertyTypes`. No undo entry is created here (SPEC-0011 applies it).
import { invoke } from "@tauri-apps/api/core";
import type { CanonicalIdentity, IdentityQuery, ResolveIdentityFn } from "../registry/contracts";
import type { IdentityQueryDto, ResolvedIdentityDto } from "./bindings";

export function toIdentityQueryDto(query: IdentityQuery): IdentityQueryDto {
  return {
    symbol: query.symbol,
    exchange: query.exchange ?? null,
    assetClass: query.assetClass ?? null,
  };
}

export function toCanonicalIdentity(dto: ResolvedIdentityDto): CanonicalIdentity {
  return {
    figi: dto.figi,
    symbolDisplay: dto.symbolDisplay,
    ...(dto.exchange !== null ? { exchange: dto.exchange } : {}),
    ...(dto.assetClass !== null ? { assetClass: dto.assetClass } : {}),
    resolution: dto.resolution,
    ...(dto.lei !== null ? { lei: dto.lei } : {}),
    ...(dto.openDataId !== null ? { openDataId: dto.openDataId } : {}),
  };
}

export const resolveIdentity: ResolveIdentityFn = async (query) => {
  const resolved = await invoke<ResolvedIdentityDto | null>("resolve_identity", {
    query: toIdentityQueryDto(query),
  });
  return resolved === null ? undefined : toCanonicalIdentity(resolved);
};
