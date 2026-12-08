//! Identity resolution (D1, SPEC-0006 §4.5) and Rust-side command parsing parity.
//!
//! `resolve_identity` never fabricates a FIGI: a canonical FIGI input resolves as
//! `canonical_input`; otherwise only a trusted (`DeterministicVerified`) resolver mapping
//! resolves; anything else is `None`. Both commands are read-only: no layout, undo, panel
//! or storage state changes. Neither ever logs or echoes the typed text (Rule S5).

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use sentinel_core::{parse_command_input, CopilotPrefix, Figi, ParsedCommand, ProviderId};

use crate::ipc_error::IpcError;
use crate::state::AppState;

/// Symbol namespace used when asking an `EntityResolver` about command-bar input.
pub const IDENTITY_NAMESPACE: &str = "sentinel";
const MAX_SYMBOL_LEN: usize = 64;
const MAX_QUALIFIER_LEN: usize = 32;

/// Identity lookup request (mirrors the TS `IdentityQuery`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IdentityQueryDto {
    pub symbol: String,
    pub exchange: Option<String>,
    pub asset_class: Option<String>,
}

/// How an identity was resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum IdentityResolutionDto {
    CanonicalInput,
    DeterministicVerified,
}

/// Canonical identity (mirrors the TS `CanonicalIdentity`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedIdentityDto {
    pub figi: String,
    pub symbol_display: String,
    pub exchange: Option<String>,
    pub asset_class: Option<String>,
    pub resolution: IdentityResolutionDto,
}

/// `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SecurityResolutionDto {
    pub command_code: String,
    pub invoked_code: String,
    pub symbol: String,
    pub exchange: Option<String>,
    pub asset_class: Option<String>,
    pub modifier: Option<String>,
    pub identity: Option<ResolvedIdentityDto>,
}

/// Global (no-ticker) command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GlobalResolutionDto {
    pub command_code: String,
    pub invoked_code: String,
    pub modifier: Option<String>,
}

/// `.CMD` SQuant widget command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DotResolutionDto {
    pub name: String,
    pub args: Vec<String>,
}

/// Copilot prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum CopilotPrefixDto {
    Question,
    Slash,
}

/// AI Copilot query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CopilotResolutionDto {
    pub prefix: CopilotPrefixDto,
    pub query: String,
}

/// Parsed and (for securities) identity-resolved command-bar input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CommandResolutionDto {
    Security(SecurityResolutionDto),
    Global(GlobalResolutionDto),
    Dot(DotResolutionDto),
    Copilot(CopilotResolutionDto),
}

fn checked<'a>(field: &str, value: &'a str, max: usize) -> Result<&'a str, IpcError> {
    let value = value.trim();
    if value.is_empty() || value.len() > max || value.chars().any(char::is_control) {
        return Err(IpcError::invalid_argument(
            field,
            "empty, too long or not printable",
        ));
    }
    Ok(value)
}

fn checked_opt(field: &str, value: Option<&str>) -> Result<Option<String>, IpcError> {
    value
        .map(|v| checked(field, v, MAX_QUALIFIER_LEN).map(str::to_owned))
        .transpose()
}

/// Resolution chain of §4.5 (read-only).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for malformed input; [`IpcError::Internal`] when the
/// resolver fails.
pub async fn resolve(
    state: &AppState,
    query: &IdentityQueryDto,
) -> Result<Option<ResolvedIdentityDto>, IpcError> {
    let symbol = checked("symbol", &query.symbol, MAX_SYMBOL_LEN)?;
    let exchange = checked_opt("exchange", query.exchange.as_deref())?;
    let asset_class = checked_opt("assetClass", query.asset_class.as_deref())?;
    let upper = symbol.to_ascii_uppercase();
    if let Ok(figi) = Figi::parse(&upper) {
        return Ok(Some(ResolvedIdentityDto {
            figi: figi.as_str().to_owned(),
            symbol_display: symbol.to_owned(),
            exchange,
            asset_class,
            resolution: IdentityResolutionDto::CanonicalInput,
        }));
    }
    let Some(resolver) = state.entity_resolver.clone() else {
        return Ok(None);
    };
    let namespace = ProviderId::new(IDENTITY_NAMESPACE)
        .map_err(|_| IpcError::internal("identity_namespace"))?;
    let lookup = upper.clone();
    let mapping =
        tokio::task::spawn_blocking(move || resolver.resolve_vendor_ticker(&namespace, &lookup))
            .await
            .map_err(|_| IpcError::internal("identity_resolver_task"))?
            .map_err(|_| IpcError::internal("identity_resolver"))?;
    Ok(mapping
        .filter(sentinel_core::VendorTickerMapping::is_trusted)
        .map(|m| ResolvedIdentityDto {
            figi: m.figi.as_str().to_owned(),
            symbol_display: symbol.to_owned(),
            exchange,
            asset_class,
            resolution: IdentityResolutionDto::DeterministicVerified,
        }))
}

/// Resolves a typed symbol to a canonical identity, or `None` (never invents a FIGI).
///
/// # Errors
///
/// See [`resolve`].
#[tauri::command]
#[specta::specta]
pub async fn resolve_identity(
    state: State<'_, AppState>,
    query: IdentityQueryDto,
) -> Result<Option<ResolvedIdentityDto>, IpcError> {
    resolve(&state, &query).await
}

/// Parses command-bar input with the core grammar and resolves the identity of security
/// commands. No state change and no undo interaction.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] (fixed reason, never the typed text) when the input does
/// not parse; see [`resolve`] for identity errors.
pub async fn parse_and_resolve(
    state: &AppState,
    raw_input: &str,
) -> Result<CommandResolutionDto, IpcError> {
    let parsed = parse_command_input(raw_input)
        .map_err(|_| IpcError::invalid_argument("rawInput", "unparseable command"))?;
    let resolution = match parsed {
        ParsedCommand::Security {
            symbol,
            exchange,
            asset_class,
            command,
            invoked_code,
            modifier,
        } => {
            let asset_class = asset_class.map(|a| a.code().to_owned());
            let identity = resolve(
                state,
                &IdentityQueryDto {
                    symbol: symbol.clone(),
                    exchange: exchange.clone(),
                    asset_class: asset_class.clone(),
                },
            )
            .await?;
            CommandResolutionDto::Security(SecurityResolutionDto {
                command_code: command.code.to_owned(),
                invoked_code,
                symbol,
                exchange,
                asset_class,
                modifier,
                identity,
            })
        }
        ParsedCommand::Global {
            command,
            invoked_code,
            modifier,
        } => CommandResolutionDto::Global(GlobalResolutionDto {
            command_code: command.code.to_owned(),
            invoked_code,
            modifier,
        }),
        ParsedCommand::Dot { name, args } => {
            CommandResolutionDto::Dot(DotResolutionDto { name, args })
        }
        ParsedCommand::Copilot { prefix, query } => {
            CommandResolutionDto::Copilot(CopilotResolutionDto {
                prefix: match prefix {
                    CopilotPrefix::Question => CopilotPrefixDto::Question,
                    CopilotPrefix::Slash => CopilotPrefixDto::Slash,
                },
                query,
            })
        }
    };
    let kind = match &resolution {
        CommandResolutionDto::Security(s) => {
            if s.identity.is_some() {
                "security_resolved"
            } else {
                "security_unresolved"
            }
        }
        CommandResolutionDto::Global(_) => "global",
        CommandResolutionDto::Dot(_) => "dot",
        CommandResolutionDto::Copilot(_) => "copilot",
    };
    tracing::debug!(target: "sentinel::ipc", kind, "command input resolved");
    Ok(resolution)
}

/// Typed command: see [`parse_and_resolve`].
///
/// # Errors
///
/// See [`parse_and_resolve`].
#[tauri::command]
#[specta::specta]
pub async fn parse_and_resolve_command(
    state: State<'_, AppState>,
    raw_input: String,
) -> Result<CommandResolutionDto, IpcError> {
    parse_and_resolve(&state, &raw_input).await
}
