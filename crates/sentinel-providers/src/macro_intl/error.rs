//! Errors of the international macro module (SPEC-0033 §4.0, §4.2.5).
//!
//! This module never adds a [`ProviderError`] variant. Every `String` field is
//! truncated to 64 bytes in `Display`, and no message ever echoes a URL (Rule S5).

use std::fmt;

use sentinel_core::CoreError;
use thiserror::Error;

use crate::error::ProviderError;

/// Bytes of user input or vendor text an error message may echo.
pub const MAX_ECHO_BYTES: usize = 64;

/// The first [`MAX_ECHO_BYTES`] bytes of `s`, cut on a char boundary.
#[must_use]
pub fn truncate_echo(s: &str) -> &str {
    if s.len() <= MAX_ECHO_BYTES {
        return s;
    }
    let mut end = MAX_ECHO_BYTES;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `Display` helper that truncates.
struct T<'a>(&'a str);

impl fmt::Display for T<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(truncate_echo(self.0))
    }
}

/// Parse or routing failure of the global series address layer (§4.2.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressError {
    /// Empty input.
    Empty,
    /// No `:` separator.
    NoPrefix,
    /// Unknown prefix.
    UnknownPrefix {
        /// The prefix as typed (truncated in messages).
        prefix: String,
    },
    /// Known prefix without a connector yet (`BLS`, `BEA`, `EIA`, `FISCAL`, `CFTC`).
    PrefixNotImplemented {
        /// Upper-case prefix.
        prefix: &'static str,
    },
    /// Excluded prefix (`YF`).
    PrefixExcluded {
        /// Upper-case prefix.
        prefix: &'static str,
    },
    /// Grammar violation.
    Syntax {
        /// Per-prefix template, e.g. `ESTAT:<DATASET>/<K1.K2…>`.
        template: &'static str,
        /// What was wrong.
        detail: &'static str,
        /// Optional hint (e.g. `did you mean WS_CBPOL?`).
        hint: Option<String>,
    },
    /// A character outside the grammar.
    InvalidChar {
        /// The offending character.
        ch: char,
    },
    /// Empty SDMX key part (wildcard).
    Wildcard,
    /// `+` in an SDMX key of a built-in prefix.
    MultiValue,
    /// Canonical id or code over 128 bytes.
    TooLong {
        /// Length in bytes.
        len: usize,
    },
    /// 2-character World Bank area without a loaded table, or not in it.
    WbAreaNeedsIso3 {
        /// The area as typed.
        area: String,
    },
    /// 2-character World Bank area that is an aggregate's `iso2Code`.
    WbAggregateIso2 {
        /// The `iso2Code` as typed.
        iso2: String,
        /// The 3-letter aggregate id to use instead.
        id: String,
    },
    /// No registered handler owns the id.
    UnknownNamespace,
    /// The single owner's canonical form differs from the id.
    NonCanonical,
    /// Two or more handlers own the id.
    AmbiguousOwner,
    /// Registration of an already handled prefix or namespace.
    DuplicateHandler {
        /// The prefix being registered.
        prefix: String,
    },
    /// Registration of a prefix outside `REGISTRABLE_PREFIXES`.
    PrefixNotReserved {
        /// The prefix being registered.
        prefix: String,
    },
    /// More than 16 references in one expression.
    TooManyRefs {
        /// The limit.
        max: usize,
    },
    /// Unbalanced `{` or `}` in an expression.
    UnbalancedBrace {
        /// Byte offset of the offending brace.
        at: usize,
    },
}

impl AddressError {
    /// Stable machine code (`address.*`).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Empty => "address.empty",
            Self::NoPrefix => "address.no_prefix",
            Self::UnknownPrefix { .. } => "address.unknown_prefix",
            Self::PrefixNotImplemented { .. } => "address.prefix_not_implemented",
            Self::PrefixExcluded { .. } => "address.prefix_excluded",
            Self::Syntax { .. } => "address.syntax",
            Self::InvalidChar { .. } => "address.invalid_char",
            Self::Wildcard => "address.wildcard",
            Self::MultiValue => "address.multi_value",
            Self::TooLong { .. } => "address.too_long",
            Self::WbAreaNeedsIso3 { .. } => "address.wb_area_needs_iso3",
            Self::WbAggregateIso2 { .. } => "address.wb_aggregate_iso2",
            Self::UnknownNamespace => "address.unknown_namespace",
            Self::NonCanonical => "address.non_canonical",
            Self::AmbiguousOwner => "address.ambiguous_owner",
            Self::DuplicateHandler { .. } => "address.duplicate_handler",
            Self::PrefixNotReserved { .. } => "address.prefix_not_reserved",
            Self::TooManyRefs { .. } => "address.too_many_refs",
            Self::UnbalancedBrace { .. } => "address.unbalanced_brace",
        }
    }

    /// English message (echoes at most 64 bytes of input).
    #[must_use]
    pub fn message_en(&self) -> String {
        match self {
            Self::Empty => "empty series address".into(),
            Self::NoPrefix => "series address has no `PREFIX:` part".into(),
            Self::UnknownPrefix { prefix } => format!("unknown prefix `{}`", T(prefix)),
            Self::PrefixNotImplemented { prefix } => {
                format!("prefix `{prefix}` is known but has no connector yet")
            }
            Self::PrefixExcluded { prefix } => format!("prefix `{prefix}` is not supported"),
            Self::Syntax {
                template,
                detail,
                hint,
            } => match hint {
                Some(h) => format!("{detail}; expected {template}; {}", T(h)),
                None => format!("{detail}; expected {template}"),
            },
            Self::InvalidChar { ch } => format!("character {ch:?} is not allowed here"),
            Self::Wildcard => "empty key part (wildcards are not supported)".into(),
            Self::MultiValue => "`+` (several values) is not supported in a series key".into(),
            Self::TooLong { len } => format!("canonical id is {len} bytes; the limit is 128"),
            Self::WbAreaNeedsIso3 { area } => format!(
                "World Bank area `{}` needs a 3-letter ISO code or aggregate id",
                T(area)
            ),
            Self::WbAggregateIso2 { iso2, id } => {
                format!("`{}` is an aggregate's iso2Code; use {}", T(iso2), T(id))
            }
            Self::UnknownNamespace => "no handler owns this series id".into(),
            Self::NonCanonical => "series id is not in its canonical form".into(),
            Self::AmbiguousOwner => "several handlers own this series id".into(),
            Self::DuplicateHandler { prefix } => {
                format!("prefix or namespace `{}` is already handled", T(prefix))
            }
            Self::PrefixNotReserved { prefix } => {
                format!("prefix `{}` is not registrable", T(prefix))
            }
            Self::TooManyRefs { max } => format!("more than {max} series references"),
            Self::UnbalancedBrace { at } => format!("unbalanced brace at byte {at}"),
        }
    }

    /// Portuguese (pt-BR) message (echoes at most 64 bytes of input).
    #[must_use]
    pub fn message_pt(&self) -> String {
        match self {
            Self::Empty => "endereço de série vazio".into(),
            Self::NoPrefix => "endereço de série sem a parte `PREFIXO:`".into(),
            Self::UnknownPrefix { prefix } => format!("prefixo desconhecido `{}`", T(prefix)),
            Self::PrefixNotImplemented { prefix } => {
                format!("o prefixo `{prefix}` é conhecido mas ainda não tem conector")
            }
            Self::PrefixExcluded { prefix } => format!("o prefixo `{prefix}` não é suportado"),
            Self::Syntax {
                template,
                detail,
                hint,
            } => match hint {
                Some(h) => format!("sintaxe inválida ({detail}); esperado {template}; {}", T(h)),
                None => format!("sintaxe inválida ({detail}); esperado {template}"),
            },
            Self::InvalidChar { ch } => format!("o caractere {ch:?} não é permitido aqui"),
            Self::Wildcard => "parte vazia na chave (curingas não são suportados)".into(),
            Self::MultiValue => "`+` (vários valores) não é suportado na chave".into(),
            Self::TooLong { len } => format!("o id canônico tem {len} bytes; o limite é 128"),
            Self::WbAreaNeedsIso3 { area } => format!(
                "a área `{}` do Banco Mundial exige código ISO de 3 letras ou id de agregado",
                T(area)
            ),
            Self::WbAggregateIso2 { iso2, id } => {
                format!("`{}` é o iso2Code de um agregado; use {}", T(iso2), T(id))
            }
            Self::UnknownNamespace => "nenhum handler é dono deste id de série".into(),
            Self::NonCanonical => "o id de série não está na forma canônica".into(),
            Self::AmbiguousOwner => "vários handlers são donos deste id de série".into(),
            Self::DuplicateHandler { prefix } => {
                format!("o prefixo ou namespace `{}` já está registrado", T(prefix))
            }
            Self::PrefixNotReserved { prefix } => {
                format!("o prefixo `{}` não pode ser registrado", T(prefix))
            }
            Self::TooManyRefs { max } => format!("mais de {max} referências a séries"),
            Self::UnbalancedBrace { at } => format!("chave desbalanceada no byte {at}"),
        }
    }
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code(), self.message_en())
    }
}

impl std::error::Error for AddressError {}

/// Errors of the five connectors and the shared layers (§4.0, exactly this list).
#[derive(Debug, Clone, Error)]
pub enum MacroIntlError {
    /// Parse or routing failure (§4.2.5).
    #[error("{0}")]
    Address(AddressError),
    /// HTTP 404.
    #[error("{provider}: series not found")]
    NotFound {
        /// Provider id.
        provider: &'static str,
    },
    /// The source rejected the request (`http_400`, `http_406`, `wb_<id>`, `dbn_errors`).
    #[error("{provider}: request rejected ({})", T(code))]
    SourceRejected {
        /// Provider id.
        provider: &'static str,
        /// Stable rejection code.
        code: String,
    },
    /// HTTP 413 (no asynchronous polling).
    #[error("{provider}: response too large")]
    TooLarge {
        /// Provider id.
        provider: &'static str,
    },
    /// Malformed body. `reason` never contains a URL.
    #[error("{provider}: malformed payload: {}", T(reason))]
    Parse {
        /// Provider id.
        provider: &'static str,
        /// Reason.
        reason: String,
    },
    /// Unparseable or inconsistent period label.
    #[error("invalid period label `{}`", T(label))]
    Period {
        /// The label.
        label: String,
    },
    /// An SDMX dimension value differs from the requested key part.
    #[error(
        "key part {position} differs: requested `{}`, returned `{}`",
        T(requested),
        T(returned)
    )]
    KeyMismatch {
        /// 1-based key position.
        position: usize,
        /// Requested key part.
        requested: String,
        /// Returned value.
        returned: String,
    },
    /// The identity the response returns differs from the request (D1).
    #[error(
        "{component} differs: requested `{}`, returned `{}`",
        T(requested),
        T(returned)
    )]
    IdentityMismatch {
        /// `area`, `indicator`, `provider`, `dataset`, `series`, `dataflow` or `structure_id`.
        component: &'static str,
        /// Requested value.
        requested: String,
        /// Returned value.
        returned: String,
    },
    /// The number of dimension columns differs from the key length.
    #[error("dimension count {returned} differs from key length {expected}")]
    DimensionCount {
        /// Key length.
        expected: usize,
        /// Dimensions in the response.
        returned: usize,
    },
    /// The response holds more than one series.
    #[error("response is not a single series")]
    NotASingleSeries,
    /// A frequency outside the supported list.
    #[error("unsupported frequency `{}`", T(raw))]
    UnsupportedFrequency {
        /// Raw frequency text.
        raw: String,
    },
    /// World Bank source other than WDI (2).
    #[error("unsupported World Bank source `{}`", T(source_id))]
    UnsupportedWbSource {
        /// The returned `sourceid`.
        source_id: String,
    },
    /// DBnomics `:latest` needs the redirect target, which the gateway does not expose
    /// (PF-5(b) absent).
    #[error("dbnomics: release resolution is unavailable")]
    ReleaseResolutionUnavailable,
    /// Gateway error, passed through.
    #[error("{0}")]
    Provider(ProviderError),
}

impl MacroIntlError {
    pub(crate) fn parse(provider: &'static str, reason: impl Into<String>) -> Self {
        Self::Parse {
            provider,
            reason: reason.into(),
        }
    }

    pub(crate) fn period(label: &str) -> Self {
        Self::Period {
            label: label.to_owned(),
        }
    }
}

impl From<AddressError> for MacroIntlError {
    fn from(e: AddressError) -> Self {
        Self::Address(e)
    }
}

impl From<CoreError> for MacroIntlError {
    fn from(e: CoreError) -> Self {
        Self::Provider(ProviderError::Core(e))
    }
}

impl From<MacroIntlError> for CoreError {
    fn from(e: MacroIntlError) -> Self {
        match e {
            MacroIntlError::Provider(ProviderError::Core(c)) => c,
            other => Self::Provider(other.to_string()),
        }
    }
}

/// §4.5.5: maps a gateway error of `provider` to a [`MacroIntlError`].
#[must_use]
pub fn map_gateway_error(provider: &'static str, err: ProviderError) -> MacroIntlError {
    match err {
        ProviderError::Status { status: 404, .. } => MacroIntlError::NotFound { provider },
        ProviderError::Status { status: 400, .. } => MacroIntlError::SourceRejected {
            provider,
            code: "http_400".into(),
        },
        ProviderError::Status { status: 406, .. } => MacroIntlError::SourceRejected {
            provider,
            code: "http_406".into(),
        },
        ProviderError::Status { status: 413, .. } => MacroIntlError::TooLarge { provider },
        other => MacroIntlError::Provider(other),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn display_truncates_string_fields_to_64_bytes() {
        let long = "x".repeat(200);
        let e = MacroIntlError::Parse {
            provider: "oecd",
            reason: long.clone(),
        };
        assert!(e.to_string().len() < 100, "{e}");
        let a = AddressError::UnknownPrefix { prefix: long };
        assert!(a.message_en().len() < 100);
        assert!(a.message_pt().len() < 100);
        assert_eq!(truncate_echo("é".repeat(40).as_str()).len(), 64);
    }

    #[test]
    fn core_error_mapping() {
        let c = CoreError::Provider("x".into());
        let e = MacroIntlError::from(c.clone());
        assert_eq!(CoreError::from(e), c);
        let e = MacroIntlError::NotASingleSeries;
        assert!(matches!(CoreError::from(e), CoreError::Provider(_)));
    }

    #[test]
    fn gateway_statuses_map_per_table() {
        let st = |status| ProviderError::Status {
            status,
            host: "h".into(),
        };
        assert!(matches!(
            map_gateway_error("bis", st(404)),
            MacroIntlError::NotFound { provider: "bis" }
        ));
        assert!(matches!(
            map_gateway_error("bis", st(400)),
            MacroIntlError::SourceRejected { ref code, .. } if code == "http_400"
        ));
        assert!(matches!(
            map_gateway_error("bis", st(406)),
            MacroIntlError::SourceRejected { ref code, .. } if code == "http_406"
        ));
        assert!(matches!(
            map_gateway_error("bis", st(413)),
            MacroIntlError::TooLarge { .. }
        ));
        assert!(matches!(
            map_gateway_error("bis", st(500)),
            MacroIntlError::Provider(_)
        ));
    }
}
