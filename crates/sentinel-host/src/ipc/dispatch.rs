//! Operation dispatch (SPEC-0026 §0.5.3, §4.3.4).
//!
//! Order: the op string (unknown → `INVALID_ARGUMENT`), the role check
//! (`FORBIDDEN_ROLE`, before any handler), then the op. `datahub.*` and `llm.*` answer
//! `NOT_AVAILABLE` with no side effect in M1. `vault.unlock` / `vault.put_secret` are
//! accepted only as binary-secret frames; their JSON form is a protocol error.

use sentinel_core::shp1::{
    authorize_op, BarsReq, BinarySecretReq, BreadthReq, CbSnapshotReq, ClientRole, ControlOp,
    ControlRequest, ControlResponse, CryptoSnapshotReq, DataHubRequestSnapshotDto,
    DataHubSubscriptionReq, EmptyDto, ErrorPayload, EventsReq, HeatmapReq, HostEvent,
    IdentityLookupDto, IndexSnapshotReq, IntradayReq, MacroSyncReq, MoversReq, NewsBacklogReq,
    NewsSecurityReq, PredictionReq, ProviderSetEnabledReq, ProviderStatusDto,
    QuotaResetProviderReq, RatesReq, TriggerSyncReq, VaultDeleteSecretReq, VaultMetadataDto,
    FORBIDDEN_ROLE, INVALID_ARGUMENT, INVALID_CREDENTIAL, NOT_AVAILABLE, PROTOCOL_ERROR,
    RATE_LIMITED, STORAGE, VAULT_LOCKED,
};
use sentinel_core::shp1::{AllQuotesReq, FxSnapshotReq, OptionChainReq, PerpDetailReq};
use sentinel_core::ProviderId;
use sentinel_providers::OptInGrant;
use sentinel_storage::{SecretBytes, SecretString};
use serde::de::IgnoredAny;
use serde::Serialize;

use crate::clock::rfc3339;
use crate::error::HostError;
use crate::ingest::fundamentals::{sec_contact_rejection, SEC_EDGAR, SEC_USER_AGENT_KEY};
use crate::ingest::route::RouteProvider;
use crate::runtime::HostInner;

/// The one provider `provider.set_enabled` accepts in M1 (§0.5.3).
pub const OPT_IN_ALLOW_LIST: [&str; 1] = ["b3_cotahist"];
/// Entitlement name of a fetch opt-in.
pub const FETCH_OPT_IN: &str = "fetch_opt_in";

/// A dispatch outcome: the response JSON, or an error payload. `close` asks the
/// connection to close after replying (protocol errors).
pub(crate) struct Reply {
    pub(crate) result: Result<String, ErrorPayload>,
    pub(crate) close: bool,
}

fn ok<T: Serialize>(op: ControlOp, payload: &T) -> Reply {
    let result = serde_json::to_string(&ControlResponse::new(op, payload))
        .map_err(|_| ErrorPayload::new(STORAGE, "response encoding failed"));
    Reply {
        result,
        close: false,
    }
}

fn err(code: &str, message: &str) -> Reply {
    Reply {
        result: Err(ErrorPayload::new(code, message)),
        close: false,
    }
}

fn protocol_error(message: &str) -> Reply {
    Reply {
        result: Err(ErrorPayload::new(PROTOCOL_ERROR, message)),
        close: true,
    }
}

fn payload<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, Reply> {
    serde_json::from_str::<ControlRequest<T>>(json)
        .map(|req| req.payload)
        .map_err(|_| err(INVALID_ARGUMENT, "malformed op payload"))
}

fn vault_error(e: &HostError) -> Reply {
    match e {
        HostError::VaultLocked => err(VAULT_LOCKED, "the vault is locked"),
        HostError::Storage(sentinel_storage::StorageError::VaultWrongKey) => {
            err(INVALID_ARGUMENT, "the vault key is wrong")
        }
        HostError::Storage(sentinel_storage::StorageError::InvalidInput(_)) => {
            err(INVALID_ARGUMENT, "invalid vault input")
        }
        _ => err(STORAGE, "vault operation failed"),
    }
}

/// `mcp.read`: one MCP bridge tool. A Squant caller needs the bridge on; the tool runs
/// its read-only op as the desktop would (closed list, `sentinel_core::mcp_wire`), or,
/// for a data tool, reads the Parquet store through the read-only reader
/// (`crate::mcp_data`). Every call is logged with the SHA-256 of its arguments only.
async fn mcp_read(
    host: &HostInner,
    role: ClientRole,
    req: &sentinel_core::mcp_wire::McpReadReq,
) -> Reply {
    use sentinel_core::mcp_wire::{
        is_mcp_data_tool, McpReadResp, MAX_MCP_RESULT_BYTES, MCP_COMPANY_KINDS,
        MCP_CONTENT_TRUST, MCP_NOTICE, MCP_TOOLS,
    };
    if role == ClientRole::Squant && !host.mcp.enabled() {
        return err(
            NOT_AVAILABLE,
            "the MCP bridge is off: turn it on in Sentinel (MCP)",
        );
    }
    let Ok(tool) = req.validate() else {
        return err(INVALID_ARGUMENT, "unknown tool or arguments too large");
    };
    let started = std::time::Instant::now();
    let elapsed = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let parsed = if req.args_json.trim().is_empty() {
        Some(serde_json::Map::new())
    } else {
        match serde_json::from_str::<serde_json::Value>(&req.args_json) {
            Ok(serde_json::Value::Object(map)) => Some(map),
            _ => None,
        }
    };
    let hash = parsed
        .as_ref()
        .map(crate::mcp_data::args_sha256)
        .unwrap_or_default();
    if let Err(retry) = host.mcp.admit() {
        host.mcp.record(tool.name, RATE_LIMITED, 0, 0, &hash).await;
        return err(
            RATE_LIMITED,
            if retry > 60 {
                "MCP daily call cap reached; try again later"
            } else {
                "MCP call cap reached; wait a minute"
            },
        );
    }
    let now = host.mcp.now();
    let served_at = rfc3339(now);
    let Some(mut args) = parsed else {
        host.mcp
            .record(tool.name, INVALID_ARGUMENT, elapsed(), 0, &hash)
            .await;
        return err(INVALID_ARGUMENT, "arguments must be a JSON object");
    };
    let respond = |as_of: Option<String>, result_json: String| {
        ok(
            ControlOp::McpRead,
            &McpReadResp {
                tool: tool.name.to_owned(),
                served_at: served_at.clone(),
                as_of,
                content_trust: MCP_CONTENT_TRUST.to_owned(),
                notice: MCP_NOTICE.to_owned(),
                result_json,
            },
        )
    };
    if is_mcp_data_tool(tool.name) {
        return match crate::mcp_data::run(&host.mcp, tool.name, &args).await {
            Ok((data, as_of)) => {
                let text = data.to_string();
                if text.len() > MAX_MCP_RESULT_BYTES {
                    host.mcp
                        .record(tool.name, "RESULT_TOO_LARGE", elapsed(), 0, &hash)
                        .await;
                    return err(
                        INVALID_ARGUMENT,
                        "the answer is too large for MCP; use a smaller page_size",
                    );
                }
                host.mcp
                    .record(
                        tool.name,
                        "ok",
                        elapsed(),
                        u64::try_from(text.len()).unwrap_or(0),
                        &hash,
                    )
                    .await;
                respond(Some(rfc3339(as_of)), text)
            }
            Err(e) => {
                host.mcp
                    .record(tool.name, e.code, elapsed(), 0, &hash)
                    .await;
                err(e.code, &e.message)
            }
        };
    }
    let Some(inner_op) = tool.op else {
        let info = serde_json::json!({
            "server": "sentinel",
            "host_version": env!("CARGO_PKG_VERSION"),
            "now": served_at,
            "read_only": true,
            "per_minute": sentinel_core::mcp_wire::MCP_CALLS_PER_MIN,
            "per_day": sentinel_core::mcp_wire::MCP_CALLS_PER_DAY,
            "max_json_rows": sentinel_core::mcp_wire::MCP_MAX_JSON_ROWS,
            "max_result_bytes": MAX_MCP_RESULT_BYTES,
            "tools": MCP_TOOLS.iter().map(|t| t.name).collect::<Vec<_>>(),
        });
        let text = info.to_string();
        host.mcp
            .record(
                tool.name,
                "ok",
                elapsed(),
                u64::try_from(text.len()).unwrap_or(0),
                &hash,
            )
            .await;
        return respond(None, text);
    };
    if tool.takes_as_of && !args.contains_key("as_of") {
        args.insert("as_of".into(), serde_json::Value::String(served_at.clone()));
    }
    match inner_op {
        ControlOp::CompanyData => {
            let kind = args.get("kind").and_then(serde_json::Value::as_str);
            if !kind.is_some_and(|k| MCP_COMPANY_KINDS.contains(&k)) {
                host.mcp
                    .record(tool.name, INVALID_ARGUMENT, elapsed(), 0, &hash)
                    .await;
                return err(INVALID_ARGUMENT, "company kind not served over MCP");
            }
        }
        ControlOp::NewsSecurity => {
            args.entry("limit").or_insert(serde_json::Value::from(20));
        }
        ControlOp::MarketBoard => {
            args.entry("key")
                .or_insert(serde_json::Value::String("*".into()));
        }
        _ => {}
    }
    let as_of = args
        .get("as_of")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let inner = serde_json::json!({ "op": inner_op.as_str(), "payload": args }).to_string();
    // The elevation is deliberate and closed: only the read-only ops of `MCP_TOOLS` run
    // here, with the desktop's role so they answer exactly what the desktop sees.
    let reply = Box::pin(dispatch_json(host, ClientRole::Desktop, &inner)).await;
    let text = match reply.result {
        Ok(text) => text,
        Err(e) => {
            host.mcp
                .record(tool.name, &e.code, elapsed(), 0, &hash)
                .await;
            return Reply {
                result: Err(e),
                close: false,
            };
        }
    };
    let result_json = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("payload").cloned())
        .map(|v| v.to_string())
        .unwrap_or_default();
    if result_json.len() > MAX_MCP_RESULT_BYTES {
        host.mcp
            .record(tool.name, "RESULT_TOO_LARGE", elapsed(), 0, &hash)
            .await;
        return err(
            INVALID_ARGUMENT,
            "the answer is too large for MCP; narrow the request",
        );
    }
    host.mcp
        .record(
            tool.name,
            "ok",
            elapsed(),
            u64::try_from(result_json.len()).unwrap_or(0),
            &hash,
        )
        .await;
    respond(as_of, result_json)
}

/// Dispatches a JSON `ControlReq`.
pub(crate) async fn dispatch_json(host: &HostInner, role: ClientRole, json: &str) -> Reply {
    // S5: parse only the op first; never log an untyped payload.
    let Ok(envelope) = serde_json::from_str::<ControlRequest<IgnoredAny>>(json) else {
        return protocol_error("not a control request");
    };
    let Some(op) = envelope.control_op() else {
        return err(INVALID_ARGUMENT, "unknown op");
    };
    if op.requires_binary_secret() {
        return protocol_error("secret ops need a binary-secret frame");
    }
    if authorize_op(role, op).is_err() {
        return err(FORBIDDEN_ROLE, "op not allowed for this role");
    }
    if host.is_shutting_down() && op != ControlOp::HealthPing {
        return err(
            sentinel_core::shp1::HOST_SHUTTING_DOWN,
            "the host is shutting down",
        );
    }
    match op {
        ControlOp::HealthPing => match payload::<EmptyDto>(json) {
            Ok(_) => ok(op, &host.heartbeat()),
            Err(reply) => reply,
        },
        ControlOp::DataHubSubscribe | ControlOp::DataHubUnsubscribe => {
            // Validated so a malformed payload is still INVALID_ARGUMENT; no side effect.
            match payload::<DataHubSubscriptionReq>(json) {
                Ok(_) => err(NOT_AVAILABLE, "datahub ops arrive with SPEC-0026 M2"),
                Err(reply) => reply,
            }
        }
        ControlOp::DataHubRequestSnapshot => match payload::<DataHubRequestSnapshotDto>(json) {
            Ok(_) => err(NOT_AVAILABLE, "datahub ops arrive with SPEC-0026 M2"),
            Err(reply) => reply,
        },
        ControlOp::LlmListProfiles
        | ControlOp::LlmPlan
        | ControlOp::LlmStream
        | ControlOp::LlmCompleteStructured
        | ControlOp::LlmCancel
        | ControlOp::LlmUpdateConfig => err(NOT_AVAILABLE, "llm ops arrive with SPEC-0026 M2"),
        ControlOp::ProviderTriggerSync => match payload::<TriggerSyncReq>(json) {
            Ok(req) => match host.ingest.trigger_sync(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::ProviderTriggerMacroSync => match payload::<MacroSyncReq>(json) {
            Ok(req) => match host.ingest.trigger_macro_sync(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::ProviderListStatus => match payload::<EmptyDto>(json) {
            Ok(_) => ok(op, &host.list_status()),
            Err(reply) => reply,
        },
        ControlOp::ProviderSetEnabled => match payload::<ProviderSetEnabledReq>(json) {
            Ok(req) => set_enabled(host, op, &req).await,
            Err(reply) => reply,
        },
        ControlOp::IdentityResolve => match payload::<IdentityLookupDto>(json) {
            Ok(lookup) => {
                if lookup.validate().is_err() {
                    return err(INVALID_ARGUMENT, "invalid identity lookup");
                }
                ok(op, &host.identity.resolve(&lookup).await)
            }
            Err(reply) => reply,
        },
        ControlOp::VaultLock => match payload::<EmptyDto>(json) {
            Ok(_) => {
                host.vault.lock().await;
                host.push_vault_state();
                host.rekey_identity(true);
                ok(op, &EmptyDto {})
            }
            Err(reply) => reply,
        },
        ControlOp::VaultDeleteSecret => match payload::<VaultDeleteSecretReq>(json) {
            Ok(req) => {
                let Ok(provider) = req.validate() else {
                    return err(INVALID_ARGUMENT, "invalid provider id or key name");
                };
                match host.vault.delete_secret(&provider, &req.key_name).await {
                    Ok(()) => {
                        if is_identity_key(&provider) {
                            host.rekey_identity(false);
                        }
                        ok(op, &EmptyDto {})
                    }
                    Err(e) => vault_error(&e),
                }
            }
            Err(reply) => reply,
        },
        ControlOp::VaultListMetadata => match payload::<EmptyDto>(json) {
            Ok(_) => match host.vault.list_metadata().await {
                Ok(rows) => {
                    let rows: Vec<VaultMetadataDto> = rows
                        .into_iter()
                        .map(|m| VaultMetadataDto {
                            provider_id: m.provider_id.as_str().to_owned(),
                            key_name: m.key_name,
                            updated_at: rfc3339(m.updated_at),
                        })
                        .collect();
                    ok(op, &rows)
                }
                Err(e) => vault_error(&e),
            },
            Err(reply) => reply,
        },
        ControlOp::HostShutdown => match payload::<EmptyDto>(json) {
            Ok(_) => {
                host.request_shutdown();
                ok(op, &EmptyDto {})
            }
            Err(reply) => reply,
        },
        ControlOp::MarketIndexSnapshot => match payload::<IndexSnapshotReq>(json) {
            Ok(req) => {
                let service = if req.universe == sentinel_core::shp1::UNIVERSE_GLCO_DEFAULT {
                    &host.market_glco
                } else if req.universe == sentinel_core::shp1::UNIVERSE_GMM_DEFAULT {
                    &host.market_gmm
                } else {
                    &host.market
                };
                match service.snapshot(req).await {
                    Ok(resp) => ok(op, &resp),
                    Err((code, message)) => err(code, message),
                }
            }
            Err(reply) => reply,
        },
        ControlOp::MarketMovers => match payload::<MoversReq>(json) {
            Ok(req) => match host.screener.movers(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketHeatmap => match payload::<HeatmapReq>(json) {
            Ok(req) => match host.screener.heatmap(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketBars => match payload::<BarsReq>(json) {
            Ok(req) => match host.market_bars.bars(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketCryptoSnapshot => match payload::<CryptoSnapshotReq>(json) {
            Ok(req) => match host.crypto.snapshot(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::NewsBacklog => match payload::<NewsBacklogReq>(json) {
            Ok(req) => match host.news.backlog(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketPrediction => match payload::<PredictionReq>(json) {
            Ok(req) => match host.prediction.query(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::NewsSecurity => match payload::<NewsSecurityReq>(json) {
            Ok(req) => match host.security_news.security(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketFunds => match payload::<sentinel_core::shp1::FundsReq>(json) {
            Ok(req) => match host.funds.funds(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketBoard => match payload::<sentinel_core::shp1::BoardReq>(json) {
            Ok(req) if sentinel_core::shp1::BOARDS_W.contains(&req.board.as_str()) => {
                match host.research.board(req).await {
                    Ok(resp) => ok(op, &resp),
                    Err((code, message)) => err(code, message),
                }
            }
            Ok(req) => match host.board.board(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketBreadth => match payload::<BreadthReq>(json) {
            Ok(req) => match host.screener.breadth(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketEvents => match payload::<EventsReq>(json) {
            Ok(req) => match host.events_svc.events(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::CbSnapshot => match payload::<CbSnapshotReq>(json) {
            Ok(req) => match host.cb.snapshot(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketIntraday => match payload::<IntradayReq>(json) {
            Ok(req) => match host.intraday.intraday(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketRates => match payload::<RatesReq>(json) {
            Ok(req) => match host.rates.rates(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketOptionChain => match payload::<OptionChainReq>(json) {
            // B3 underlyings (`.SA`) come from brapi Pro (batch K); the rest from Yahoo.
            Ok(req) if req.symbol.ends_with(".SA") => match host.board.b3_option_chain(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Ok(req) => match host.options.chain(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketFxSnapshot => match payload::<FxSnapshotReq>(json) {
            Ok(req) => match host.fx.snapshot(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketPerpDetail => match payload::<PerpDetailReq>(json) {
            Ok(req) => match host.perp.detail(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketAllQuotes => match payload::<AllQuotesReq>(json) {
            Ok(req) => match host.all_quotes.quotes(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::EquitySummary => {
            match payload::<sentinel_core::equity::EquitySummaryReq>(json) {
                Ok(req) => match host.equity.summary(req).await {
                    Ok(resp) => ok(op, &resp),
                    Err((code, message)) => err(code, message),
                },
                Err(reply) => reply,
            }
        }
        ControlOp::EquityScreen => match payload::<sentinel_core::equity::EquityScreenReq>(json) {
            Ok(req) => match host.equity.screen(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::QuotaResetProvider => match payload::<QuotaResetProviderReq>(json) {
            Ok(req) => {
                let provider = req
                    .validate()
                    .ok()
                    .and_then(|id| RouteProvider::from_id(id.as_str()));
                let Some(provider) = provider else {
                    return err(INVALID_ARGUMENT, "unknown or non-route provider");
                };
                let now = host.clock.now();
                match host.ingest.quota.reset(provider, now).await {
                    Ok(()) => {
                        tracing::info!(provider_id = provider.id(), at = %rfc3339(now), "quota ledger reset");
                        host.events.force_health(
                            provider.id(),
                            sentinel_core::shp1::ProviderHealthState::Degraded,
                            Some("quota_ledger_reset"),
                        );
                        ok(op, &EmptyDto {})
                    }
                    Err(code) => err(code, "quota reset refused"),
                }
            }
            Err(reply) => reply,
        },
        ControlOp::AppInfo => match payload::<sentinel_core::utility::AppInfoReq>(json) {
            Ok(req) => ok(op, &host.utility.app_info(req)),
            Err(reply) => reply,
        },
        ControlOp::AppSettings => match payload::<sentinel_core::utility::AppSettingsReq>(json) {
            Ok(req) => match host.utility.settings(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::UserState => match payload::<sentinel_core::utility::UserStateReq>(json) {
            Ok(req) => match host.utility.user_state(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::AlertsManage => match payload::<sentinel_core::utility::AlertsReq>(json) {
            Ok(req) => match host.utility.alerts(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::SecuritySearch => {
            match payload::<sentinel_core::utility::SecuritySearchReq>(json) {
                Ok(req) => match host.utility.search(req).await {
                    Ok(resp) => ok(op, &resp),
                    Err((code, message)) => err(code, message),
                },
                Err(reply) => reply,
            }
        }
        ControlOp::FieldsCatalog => match payload::<sentinel_core::tools::FieldsReq>(json) {
            Ok(req) => match host.tools.fields(&req) {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::MarketClock => match payload::<sentinel_core::tools::MarketClockReq>(json) {
            Ok(req) => match host.tools.clock(&req) {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::SnapshotManage => match payload::<sentinel_core::tools::SnapshotReq>(json) {
            Ok(req) => match host.tools.snapshot(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::TableExport => match payload::<sentinel_core::tools::TableExportReq>(json) {
            Ok(req) => match host.tools.export(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::PricesImport => match payload::<sentinel_core::tools::PricesImportReq>(json) {
            Ok(req) => match host.tools.import(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        #[cfg(all(sentinel_has_global, sentinel_has_rosetta))]
        ControlOp::CompanyData => match payload::<sentinel_core::shp1::CompanyDataReq>(json) {
            Ok(req) => match host.company.data(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        #[cfg(not(all(sentinel_has_global, sentinel_has_rosetta)))]
        ControlOp::CompanyData => err(
            sentinel_core::shp1::INVALID_ARGUMENT,
            "company data is not compiled in",
        ),
        ControlOp::PortfolioWrite => {
            match payload::<sentinel_core::shp1::PortfolioWriteReq>(json) {
                Ok(req) => match host.portfolio.write(req).await {
                    Ok(resp) => ok(op, &resp),
                    Err((code, message)) => err(code, message),
                },
                Err(reply) => reply,
            }
        }
        ControlOp::AiAsk => match payload::<sentinel_core::shp1::AiAskReq>(json) {
            Ok(req) => match host.research.ask(req).await {
                Ok(resp) => ok(op, &resp),
                Err((code, message)) => err(code, message),
            },
            Err(reply) => reply,
        },
        ControlOp::PortfolioBoard => {
            match payload::<sentinel_core::shp1::PortfolioBoardReq>(json) {
                Ok(req) => match host.portfolio.board(req).await {
                    Ok(resp) => ok(op, &resp),
                    Err((code, message)) => err(code, message),
                },
                Err(reply) => reply,
            }
        }
        ControlOp::McpRead => match payload::<sentinel_core::mcp_wire::McpReadReq>(json) {
            Ok(req) => mcp_read(host, role, &req).await,
            Err(reply) => reply,
        },
        ControlOp::McpManage => match payload::<sentinel_core::mcp_wire::McpManageReq>(json) {
            Ok(req) => {
                if req.validate().is_err() {
                    return err(INVALID_ARGUMENT, "unknown mcp.manage action");
                }
                match req.action.as_str() {
                    "enable" => host.mcp.set_enabled(true).await,
                    "disable" => host.mcp.set_enabled(false).await,
                    _ => {}
                }
                ok(op, &host.mcp.status())
            }
            Err(reply) => reply,
        },
        ControlOp::VaultUnlock | ControlOp::VaultPutSecret => {
            protocol_error("secret ops need a binary-secret frame")
        }
    }
}

async fn set_enabled(host: &HostInner, op: ControlOp, req: &ProviderSetEnabledReq) -> Reply {
    let Ok(provider) = req.validate() else {
        return err(INVALID_ARGUMENT, "invalid provider id");
    };
    if !OPT_IN_ALLOW_LIST.contains(&provider.as_str()) {
        return err(INVALID_ARGUMENT, "provider is not on the opt-in allow-list");
    }
    if host
        .state
        .put_provider_entitlement(&provider, FETCH_OPT_IN, req.enabled)
        .await
        .is_err()
    {
        return err(STORAGE, "entitlement write failed");
    }
    if req.enabled {
        host.registry.grant_opt_in(OptInGrant {
            provider,
            granted_at: host.clock.now(),
        });
    } else {
        host.registry.revoke_opt_in(&provider);
    }
    ok(op, &EmptyDto {})
}

/// Dispatches a binary-secret `ControlReq` (`vault.unlock`, `vault.put_secret`).
pub(crate) async fn dispatch_secret(host: &HostInner, role: ClientRole, payload: &[u8]) -> Reply {
    let Ok(req) = sentinel_core::shp1::decode_binary_secret_req(payload) else {
        return protocol_error("malformed binary-secret frame");
    };
    let op = req.op();
    if authorize_op(role, op).is_err() {
        return err(FORBIDDEN_ROLE, "op not allowed for this role");
    }
    if host.is_shutting_down() {
        return err(
            sentinel_core::shp1::HOST_SHUTTING_DOWN,
            "the host is shutting down",
        );
    }
    match req {
        BinarySecretReq::UnlockPassphrase { passphrase } => {
            match host
                .vault
                .unlock_passphrase(SecretString::new(passphrase))
                .await
            {
                Ok(()) => {
                    host.push_vault_state();
                    host.rekey_identity(false);
                    ok(op, &EmptyDto {})
                }
                Err(e) => vault_error(&e),
            }
        }
        BinarySecretReq::UnlockKeyMaterial { key_material } => {
            match host
                .vault
                .unlock_key_material(SecretBytes::new(key_material.to_vec()))
                .await
            {
                Ok(()) => {
                    host.push_vault_state();
                    host.rekey_identity(false);
                    ok(op, &EmptyDto {})
                }
                Err(e) => vault_error(&e),
            }
        }
        BinarySecretReq::PutSecret {
            provider_id,
            key_name,
            secret,
        } => {
            let Ok(provider) = ProviderId::new(provider_id) else {
                return err(INVALID_ARGUMENT, "invalid provider id");
            };
            let Ok(text) = std::str::from_utf8(secret) else {
                return err(INVALID_ARGUMENT, "secret must be UTF-8");
            };
            // The SEC contact is refused here, with the connector's own reason, rather than
            // stored and rejected at the first sync.
            if provider.as_str() == SEC_EDGAR && key_name == SEC_USER_AGENT_KEY {
                if let Some(reason) = sec_contact_rejection(text) {
                    return err(INVALID_CREDENTIAL, reason);
                }
            }
            match host
                .vault
                .put_secret(&provider, key_name, SecretString::new(text))
                .await
            {
                Ok(()) => {
                    if provider.as_str() == RouteProvider::Brapi.id()
                        && key_name == crate::ingest::jobs::API_KEY
                    {
                        host.ingest.clear_plan_mark().await;
                    }
                    if is_identity_key(&provider) {
                        host.rekey_identity(false);
                    }
                    ok(op, &EmptyDto {})
                }
                Err(e) => vault_error(&e),
            }
        }
    }
}

/// Whether a key change of `provider` re-keys the identity service (M1-R).
fn is_identity_key(provider: &ProviderId) -> bool {
    ["openfigi", "opensanctions"].contains(&provider.as_str())
}

/// An event as a JSON frame payload.
pub(crate) fn event_json(event: &HostEvent) -> Option<String> {
    serde_json::to_string(event).ok()
}

/// A status row (no secret).
pub(crate) fn status_row(
    manifest: &sentinel_core::ProviderManifest,
    state: sentinel_core::shp1::ProviderHealthState,
) -> ProviderStatusDto {
    ProviderStatusDto {
        provider_id: manifest.id.as_str().to_owned(),
        region: manifest.region.clone(),
        asset_classes: manifest.asset_classes.clone(),
        byok_required: manifest.byok_required,
        state,
    }
}
