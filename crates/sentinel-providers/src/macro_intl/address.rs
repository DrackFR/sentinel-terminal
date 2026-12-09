//! Global series address layer (SPEC-0033 §4.2): the `PREFIX:CODE` grammar,
//! [`GlobalSeriesResolver`], the [`PrefixHandler`] seam and the expression reference
//! scanner.
//!
//! The resolver only calls the trait methods of a registered handler; this file never
//! names another provider module (§4.2.6).

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use sentinel_core::SeriesId;

use super::error::AddressError;
use super::sdmx::key::SeriesKey;

/// The only prefixes [`GlobalSeriesResolver::register`] accepts (closed list).
pub const REGISTRABLE_PREFIXES: [&str; 5] = ["BLS", "BEA", "EIA", "FISCAL", "CFTC"];

/// Prefixes that are excluded for good.
pub const EXCLUDED_PREFIXES: [&str; 1] = ["YF"];

/// Maximum references in one expression (bounds request fan-out, §4.2.7).
pub const MAX_REFS_PER_EXPRESSION: usize = 16;

/// Maximum entries of the handler table.
pub const MAX_HANDLERS: usize = 16;

/// Maximum canonical id / external code length in bytes (the `SeriesId` limit).
pub const MAX_ID_LEN: usize = 128;

/// DBnomics release pin of one address (§4.2.2).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DbnReleasePin {
    /// No release: plain path first, then one `:latest` fallback on 404 (§4.7 item 2).
    None,
    /// `:latest`.
    Latest,
    /// A concrete release, e.g. `2025-04`.
    Release(String),
}

/// A resolved address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GlobalAddress {
    /// Canonical id.
    pub series_id: SeriesId,
    /// Upper-case prefix (`WB`, `DBN`, `ESTAT`, `OECD`, `BIS` or a registered one).
    pub prefix: &'static str,
    /// Provider id.
    pub provider_id: &'static str,
    /// Typed target.
    pub target: AddressTarget,
}

/// What to fetch.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AddressTarget {
    /// World Bank indicator and 3-character area.
    Wb {
        /// Indicator code (upper case).
        indicator: String,
        /// Area (ISO3 or aggregate id, upper case).
        area: String,
    },
    /// DBnomics series.
    Dbn {
        /// Upstream provider code.
        provider: String,
        /// Dataset code (without release).
        dataset: String,
        /// Series code.
        series: String,
        /// Release pin.
        release: DbnReleasePin,
    },
    /// SDMX series. Eurostat agency = `ESTAT`, BIS agency = `BIS`.
    Sdmx {
        /// Agency id.
        agency: String,
        /// Dataflow id.
        flow: String,
        /// Key parts.
        key: Vec<String>,
    },
    /// Registered handler: the code part of `handler.alias(id)`, after `PREFIX:`.
    External {
        /// Code.
        code: String,
    },
}

/// The seam. The handler owns canonicalization and ownership of its ids; the resolver
/// never derives or inspects the id shape of a registered handler.
pub trait PrefixHandler: Send + Sync {
    /// Upper-case ASCII prefix, 1–8 chars.
    fn prefix(&self) -> &'static str;
    /// Provider id.
    fn provider_id(&self) -> &'static str;
    /// User code (text after `PREFIX:`, trimmed) → canonical id. Never fetches.
    fn canonical(&self, code: &str) -> Result<SeriesId, AddressError>;
    /// True iff `id` has the shape of an id this handler produces. Pure, O(len).
    fn owns(&self, id: &SeriesId) -> bool;
    /// `"PREFIX:code"` for an owned id, `None` otherwise. Contract:
    /// `canonical(code_of(alias(id))) == id` for every id `canonical` produced.
    fn alias(&self, id: &SeriesId) -> Option<String>;
    /// Optional namespace label, used only to reject duplicate registrations.
    fn namespace_hint(&self) -> Option<&'static str> {
        None
    }
}

/// Convenience for handlers whose ids are `"<ns>:<normalized code>"`. A blanket impl
/// derives the [`PrefixHandler`] methods.
pub trait NamespacedPrefix: Send + Sync {
    /// Upper-case ASCII prefix, 1–8 chars.
    fn prefix(&self) -> &'static str;
    /// Lower-case `[a-z0-9_-]`, 1–16 chars (no `.`, no `:`).
    fn namespace(&self) -> &'static str;
    /// Provider id.
    fn provider_id(&self) -> &'static str;
    /// Normalized code.
    fn normalize(&self, code: &str) -> Result<String, AddressError>;
}

impl<T: NamespacedPrefix> PrefixHandler for T {
    fn prefix(&self) -> &'static str {
        NamespacedPrefix::prefix(self)
    }

    fn provider_id(&self) -> &'static str {
        NamespacedPrefix::provider_id(self)
    }

    fn canonical(&self, code: &str) -> Result<SeriesId, AddressError> {
        let normalized = self.normalize(code)?;
        let id = format!("{}:{normalized}", self.namespace());
        if id.len() > MAX_ID_LEN {
            return Err(AddressError::TooLong { len: id.len() });
        }
        SeriesId::new(id).map_err(|_| AddressError::Syntax {
            template: "<PREFIX>:<CODE>",
            detail: "normalized code is not a valid series id",
            hint: None,
        })
    }

    fn owns(&self, id: &SeriesId) -> bool {
        id.as_str()
            .strip_prefix(self.namespace())
            .is_some_and(|rest| rest.starts_with(':'))
    }

    fn alias(&self, id: &SeriesId) -> Option<String> {
        let rest = id
            .as_str()
            .strip_prefix(self.namespace())?
            .strip_prefix(':')?;
        Some(format!("{}:{rest}", NamespacedPrefix::prefix(self)))
    }

    fn namespace_hint(&self) -> Option<&'static str> {
        Some(self.namespace())
    }
}

/// World Bank area table built from `/v2/country` (§4.2.4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WbAreaTable {
    /// `iso2Code → id` of non-aggregate rows.
    iso2_to_id: BTreeMap<String, String>,
    /// `iso2Code → id` of aggregate rows (only to name the 3-letter id in a hint).
    aggregate_iso2: BTreeMap<String, String>,
}

impl WbAreaTable {
    /// Empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a non-aggregate row.
    pub fn insert_country(&mut self, iso2: &str, id: &str) {
        self.iso2_to_id
            .insert(iso2.to_ascii_uppercase(), id.to_ascii_uppercase());
    }

    /// Adds an aggregate row.
    pub fn insert_aggregate(&mut self, iso2: &str, id: &str) {
        self.aggregate_iso2
            .insert(iso2.to_ascii_uppercase(), id.to_ascii_uppercase());
    }

    /// Number of rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.iso2_to_id.len() + self.aggregate_iso2.len()
    }

    /// Whether the table is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether `id` is the 3-letter id of an aggregate.
    #[must_use]
    pub fn is_aggregate_id(&self, id: &str) -> bool {
        self.aggregate_iso2.values().any(|v| v == id)
    }

    /// Bytes held: `size_of` of every map entry plus `capacity()` of every `String`.
    #[must_use]
    pub fn footprint(&self) -> usize {
        let entry = std::mem::size_of::<(String, String)>();
        self.iso2_to_id
            .iter()
            .chain(self.aggregate_iso2.iter())
            .map(|(k, v)| entry + k.capacity() + v.capacity())
            .sum()
    }

    fn resolve_iso2(&self, area: &str) -> Result<String, AddressError> {
        let upper = area.to_ascii_uppercase();
        if let Some(id) = self.iso2_to_id.get(&upper) {
            return Ok(id.clone());
        }
        if let Some(id) = self.aggregate_iso2.get(&upper) {
            return Err(AddressError::WbAggregateIso2 {
                iso2: area.to_owned(),
                id: id.clone(),
            });
        }
        Err(AddressError::WbAreaNeedsIso3 {
            area: area.to_owned(),
        })
    }
}

/// The five built-in handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Builtin {
    Wb,
    Dbn,
    Estat,
    Oecd,
    Bis,
}

impl Builtin {
    const ALL: [Self; 5] = [Self::Wb, Self::Dbn, Self::Estat, Self::Oecd, Self::Bis];

    const fn prefix(self) -> &'static str {
        match self {
            Self::Wb => "WB",
            Self::Dbn => "DBN",
            Self::Estat => "ESTAT",
            Self::Oecd => "OECD",
            Self::Bis => "BIS",
        }
    }

    const fn namespace(self) -> &'static str {
        match self {
            Self::Wb => "wb",
            Self::Dbn => "dbn",
            Self::Estat => "estat",
            Self::Oecd => "oecd",
            Self::Bis => "bis",
        }
    }

    const fn provider_id(self) -> &'static str {
        match self {
            Self::Wb => "worldbank",
            Self::Dbn => "dbnomics",
            Self::Estat => "eurostat",
            Self::Oecd => "oecd",
            Self::Bis => "bis",
        }
    }

    const fn template(self) -> &'static str {
        match self {
            Self::Wb => "WB:<INDICATOR>/<AREA>",
            Self::Dbn => "DBN:<PROVIDER>/<DATASET>[:<RELEASE>]/<SERIES>",
            Self::Estat => "ESTAT:<DATASET>/<K1.K2…>",
            Self::Oecd => "OECD:<AGENCY>/<FLOW>/<K1.K2…>",
            Self::Bis => "BIS:WS_<FLOW>/<K1.K2…>",
        }
    }
}

/// A built-in handler (a [`NamespacedPrefix`]).
struct BuiltinHandler {
    kind: Builtin,
    wb_areas: Option<Arc<WbAreaTable>>,
}

impl NamespacedPrefix for BuiltinHandler {
    fn prefix(&self) -> &'static str {
        self.kind.prefix()
    }

    fn namespace(&self) -> &'static str {
        self.kind.namespace()
    }

    fn provider_id(&self) -> &'static str {
        self.kind.provider_id()
    }

    fn normalize(&self, code: &str) -> Result<String, AddressError> {
        parse_builtin(self.kind, code, self.wb_areas.as_deref()).map(|p| p.normalized)
    }
}

struct ParsedBuiltin {
    normalized: String,
    target: AddressTarget,
}

fn syntax(kind: Builtin, detail: &'static str) -> AddressError {
    AddressError::Syntax {
        template: kind.template(),
        detail,
        hint: None,
    }
}

/// Characters no built-in grammar allows anywhere.
fn reject_foreign(code: &str) -> Result<(), AddressError> {
    match code
        .chars()
        .find(|c| c.is_whitespace() || c.is_control() || *c == '{' || *c == '}')
    {
        Some(ch) => Err(AddressError::InvalidChar { ch }),
        None => Ok(()),
    }
}

/// Validates a token of `1..=max` chars from `allowed`.
fn token(
    kind: Builtin,
    s: &str,
    max: usize,
    allowed: impl Fn(char) -> bool,
    detail: &'static str,
) -> Result<(), AddressError> {
    if let Some(ch) = s.chars().find(|c| !allowed(*c)) {
        return Err(AddressError::InvalidChar { ch });
    }
    if s.is_empty() || s.len() > max {
        return Err(syntax(kind, detail));
    }
    Ok(())
}

fn sdmx_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn dbn_part_char(c: char) -> bool {
    ('\x21'..='\x7e').contains(&c) && !matches!(c, '/' | ':' | '{' | '}' | '%')
}

fn parse_builtin(
    kind: Builtin,
    code: &str,
    wb_areas: Option<&WbAreaTable>,
) -> Result<ParsedBuiltin, AddressError> {
    reject_foreign(code)?;
    if code.is_empty() {
        return Err(syntax(kind, "empty code"));
    }
    match kind {
        Builtin::Wb => {
            let parts: Vec<&str> = code.split('/').collect();
            let [ind, area] = parts[..] else {
                return Err(syntax(kind, "expected exactly one `/`"));
            };
            token(
                kind,
                ind,
                80,
                |c| c.is_ascii_alphanumeric() || c == '.' || c == '_',
                "indicator must be 1-80 characters",
            )?;
            if let Some(ch) = area.chars().find(|c| !c.is_ascii_alphanumeric()) {
                return Err(AddressError::InvalidChar { ch });
            }
            let area = match area.len() {
                3 => area.to_ascii_uppercase(),
                2 => match wb_areas {
                    None => {
                        return Err(AddressError::WbAreaNeedsIso3 {
                            area: area.to_owned(),
                        })
                    }
                    Some(t) => t.resolve_iso2(area)?,
                },
                _ => return Err(syntax(kind, "area must be a 3-character code")),
            };
            let indicator = ind.to_ascii_uppercase();
            Ok(ParsedBuiltin {
                normalized: format!("{indicator}/{area}"),
                target: AddressTarget::Wb { indicator, area },
            })
        }
        Builtin::Dbn => {
            let parts: Vec<&str> = code.split('/').collect();
            let [provider, dataset_part, series] = parts[..] else {
                return Err(syntax(kind, "expected exactly two `/`"));
            };
            let (dataset, release) = match dataset_part.split_once(':') {
                Some((d, r)) => (d, Some(r)),
                None => (dataset_part, None),
            };
            for p in [provider, dataset, series] {
                token(kind, p, 64, dbn_part_char, "part must be 1-64 characters")?;
            }
            let release = match release {
                None => DbnReleasePin::None,
                Some("latest") => DbnReleasePin::Latest,
                Some(r) => {
                    token(
                        kind,
                        r,
                        30,
                        |c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'),
                        "release must be 1-30 characters",
                    )?;
                    DbnReleasePin::Release(r.to_owned())
                }
            };
            Ok(ParsedBuiltin {
                normalized: format!("{provider}/{dataset}/{series}"),
                target: AddressTarget::Dbn {
                    provider: provider.to_owned(),
                    dataset: dataset.to_owned(),
                    series: series.to_owned(),
                    release,
                },
            })
        }
        Builtin::Estat => {
            let parts: Vec<&str> = code.split('/').collect();
            let [dataset, key] = parts[..] else {
                return Err(syntax(kind, "expected exactly one `/`"));
            };
            token(
                kind,
                dataset,
                40,
                sdmx_id_char,
                "dataset must be 1-40 characters",
            )?;
            let key = SeriesKey::parse(key)?;
            let dataset = dataset.to_ascii_uppercase();
            Ok(ParsedBuiltin {
                normalized: format!("{dataset}/{}", key.as_dotted()),
                target: AddressTarget::Sdmx {
                    agency: "ESTAT".into(),
                    flow: dataset,
                    key: key.parts().to_vec(),
                },
            })
        }
        Builtin::Oecd => {
            let parts: Vec<&str> = code.split('/').collect();
            let [agency, flow, key] = parts[..] else {
                return Err(syntax(kind, "expected exactly two `/`"));
            };
            token(
                kind,
                agency,
                48,
                |c| c.is_ascii_alphanumeric() || c == '.' || c == '_',
                "agency must be 1-48 characters",
            )?;
            token(
                kind,
                flow,
                64,
                |c| c.is_ascii_alphanumeric() || c == '_' || c == '@',
                "flow must be 1-64 characters",
            )?;
            let key = SeriesKey::parse(key)?;
            Ok(ParsedBuiltin {
                normalized: format!("{agency}/{flow}/{}", key.as_dotted()),
                target: AddressTarget::Sdmx {
                    agency: agency.to_owned(),
                    flow: flow.to_owned(),
                    key: key.parts().to_vec(),
                },
            })
        }
        Builtin::Bis => {
            let parts: Vec<&str> = code.split('/').collect();
            let [flow, key] = parts[..] else {
                return Err(syntax(kind, "expected exactly one `/`"));
            };
            let Some(rest) = flow.strip_prefix("WS_") else {
                let hinted = if flow.len() >= 3 && flow[..3].eq_ignore_ascii_case("ws_") {
                    flow.to_ascii_uppercase()
                } else {
                    format!("WS_{}", flow.to_ascii_uppercase())
                };
                return Err(AddressError::Syntax {
                    template: kind.template(),
                    detail: "the BIS flow id must start with `WS_`",
                    hint: Some(format!("did you mean {hinted}?")),
                });
            };
            token(
                kind,
                rest,
                40,
                sdmx_id_char,
                "flow must be WS_ + 1-40 characters",
            )?;
            let key = SeriesKey::parse(key)?;
            Ok(ParsedBuiltin {
                normalized: format!("{flow}/{}", key.as_dotted()),
                target: AddressTarget::Sdmx {
                    agency: "BIS".into(),
                    flow: flow.to_owned(),
                    key: key.parts().to_vec(),
                },
            })
        }
    }
}

/// Generic checks applied to the code of a registered (External) handler (§4.2.1).
fn check_external_code(code: &str) -> Result<(), AddressError> {
    if code.is_empty() {
        return Err(AddressError::Syntax {
            template: "<PREFIX>:<CODE>",
            detail: "empty code",
            hint: None,
        });
    }
    reject_foreign(code)?;
    if code.len() > MAX_ID_LEN {
        return Err(AddressError::TooLong { len: code.len() });
    }
    Ok(())
}

/// Text after the first `:`.
fn code_of(alias: &str) -> Option<&str> {
    alias.split_once(':').map(|(_, c)| c)
}

struct Entry {
    handler: Arc<dyn PrefixHandler>,
    builtin: Option<Builtin>,
}

/// Routes `PREFIX:CODE` input and canonical ids to their handlers.
pub struct GlobalSeriesResolver {
    handlers: BTreeMap<&'static str, Entry>,
    wb_table: Option<Arc<WbAreaTable>>,
}

impl fmt::Debug for GlobalSeriesResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GlobalSeriesResolver")
            .field("prefixes", &self.handlers.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Default for GlobalSeriesResolver {
    fn default() -> Self {
        Self::with_builtin()
    }
}

impl GlobalSeriesResolver {
    /// The five built-in handlers. `BLS`, `BEA`, `EIA`, `FISCAL`, `CFTC` are known as
    /// not implemented; `YF` is excluded.
    #[must_use]
    pub fn with_builtin() -> Self {
        let mut handlers = BTreeMap::new();
        for kind in Builtin::ALL {
            handlers.insert(
                kind.prefix(),
                Entry {
                    handler: Arc::new(BuiltinHandler {
                        kind,
                        wb_areas: None,
                    }) as Arc<dyn PrefixHandler>,
                    builtin: Some(kind),
                },
            );
        }
        Self {
            handlers,
            wb_table: None,
        }
    }

    /// Registers a handler. Check 1: an already handled prefix or namespace →
    /// `address.duplicate_handler`; check 2: a prefix outside
    /// [`REGISTRABLE_PREFIXES`] → `address.prefix_not_reserved`. Never inspects ids.
    pub fn register(&mut self, handler: Arc<dyn PrefixHandler>) -> Result<(), AddressError> {
        let prefix = handler.prefix();
        let dup_ns = handler.namespace_hint().is_some_and(|ns| {
            self.handlers
                .values()
                .any(|e| e.handler.namespace_hint() == Some(ns))
        });
        if self.handlers.contains_key(prefix) || dup_ns {
            return Err(AddressError::DuplicateHandler {
                prefix: prefix.to_owned(),
            });
        }
        if !REGISTRABLE_PREFIXES.contains(&prefix) {
            return Err(AddressError::PrefixNotReserved {
                prefix: prefix.to_owned(),
            });
        }
        if self.handlers.len() >= MAX_HANDLERS {
            return Err(AddressError::PrefixNotReserved {
                prefix: prefix.to_owned(),
            });
        }
        self.handlers.insert(
            prefix,
            Entry {
                handler,
                builtin: None,
            },
        );
        Ok(())
    }

    /// Installs a loaded World Bank area table (2-character area input, §4.2.4).
    #[must_use]
    pub fn with_wb_areas(mut self, table: WbAreaTable) -> Self {
        let table = Arc::new(table);
        self.handlers.insert(
            Builtin::Wb.prefix(),
            Entry {
                handler: Arc::new(BuiltinHandler {
                    kind: Builtin::Wb,
                    wb_areas: Some(Arc::clone(&table)),
                }),
                builtin: Some(Builtin::Wb),
            },
        );
        self.wb_table = Some(table);
        self
    }

    /// Parses user input `PREFIX:CODE`.
    pub fn parse(&self, input: &str) -> Result<GlobalAddress, AddressError> {
        let input = input.trim_matches(' ');
        if input.is_empty() {
            return Err(AddressError::Empty);
        }
        let Some((prefix_raw, code)) = input.split_once(':') else {
            return Err(AddressError::NoPrefix);
        };
        if let Some(ch) = prefix_raw
            .chars()
            .find(|c| c.is_whitespace() || c.is_control())
        {
            return Err(AddressError::InvalidChar { ch });
        }
        let upper = prefix_raw.to_ascii_uppercase();
        let Some(entry) = self.handlers.get(upper.as_str()) else {
            if let Some(p) = REGISTRABLE_PREFIXES.iter().find(|p| **p == upper) {
                return Err(AddressError::PrefixNotImplemented { prefix: p });
            }
            if let Some(p) = EXCLUDED_PREFIXES.iter().find(|p| **p == upper) {
                return Err(AddressError::PrefixExcluded { prefix: p });
            }
            return Err(AddressError::UnknownPrefix {
                prefix: prefix_raw.to_owned(),
            });
        };
        let code = code.trim_matches(' ');
        let handler = &entry.handler;
        match entry.builtin {
            Some(kind) => {
                let wb_areas = self.wb_areas();
                let parsed = parse_builtin(kind, code, wb_areas)?;
                let series_id = handler.canonical(code)?;
                Ok(GlobalAddress {
                    series_id,
                    prefix: kind.prefix(),
                    provider_id: kind.provider_id(),
                    target: parsed.target,
                })
            }
            None => {
                check_external_code(code)?;
                let series_id = handler.canonical(code)?;
                let code = handler
                    .alias(&series_id)
                    .as_deref()
                    .and_then(code_of)
                    .map(str::to_owned)
                    .ok_or(AddressError::NonCanonical)?;
                Ok(GlobalAddress {
                    series_id,
                    prefix: handler.prefix(),
                    provider_id: handler.provider_id(),
                    target: AddressTarget::External { code },
                })
            }
        }
    }

    /// The table installed by [`GlobalSeriesResolver::with_wb_areas`] (the same `Arc`
    /// the WB handler holds).
    fn wb_areas(&self) -> Option<&WbAreaTable> {
        self.wb_table.as_deref()
    }

    /// Exactly one owner, then the canonical check (§4.2.3). Returns the owner entry and
    /// the canonical code (text after `PREFIX:` of the alias).
    fn route(&self, id: &SeriesId) -> Result<(&Entry, String), AddressError> {
        let mut owners = self.handlers.values().filter(|e| e.handler.owns(id));
        let Some(owner) = owners.next() else {
            return Err(AddressError::UnknownNamespace);
        };
        if owners.next().is_some() {
            return Err(AddressError::AmbiguousOwner);
        }
        let alias = owner.handler.alias(id).ok_or(AddressError::NonCanonical)?;
        let code = code_of(&alias).ok_or(AddressError::NonCanonical)?;
        match owner.handler.canonical(code) {
            Ok(c) if c == *id => Ok((owner, code.to_owned())),
            _ => Err(AddressError::NonCanonical),
        }
    }

    /// The address of a stored canonical id (DBnomics pin = `None`).
    pub fn from_series_id(&self, id: &SeriesId) -> Result<GlobalAddress, AddressError> {
        let (entry, code) = self.route(id)?;
        let target = match entry.builtin {
            Some(kind) => parse_builtin(kind, &code, self.wb_areas())?.target,
            None => AddressTarget::External { code },
        };
        Ok(GlobalAddress {
            series_id: id.clone(),
            prefix: entry.handler.prefix(),
            provider_id: entry.handler.provider_id(),
            target,
        })
    }

    /// `PREFIX:code` of a canonical id.
    pub fn alias(&self, id: &SeriesId) -> Result<String, AddressError> {
        let (entry, code) = self.route(id)?;
        Ok(format!("{}:{code}", entry.handler.prefix()))
    }

    /// Provider of a canonical id; `None` for zero owners, two owners or a
    /// non-canonical id.
    #[must_use]
    pub fn provider_for(&self, id: &SeriesId) -> Option<&'static str> {
        self.route(id).ok().map(|(e, _)| e.handler.provider_id())
    }
}

/// `{PREFIX:CODE}` references of an expression, in order, with their byte ranges
/// (braces included). At most [`MAX_REFS_PER_EXPRESSION`].
pub fn scan_refs(
    resolver: &GlobalSeriesResolver,
    expr: &str,
) -> Result<Vec<(Range<usize>, GlobalAddress)>, AddressError> {
    let bytes = expr.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let mut j = i + 1;
                loop {
                    match bytes.get(j) {
                        None => return Err(AddressError::UnbalancedBrace { at: i }),
                        Some(b'{') => return Err(AddressError::UnbalancedBrace { at: j }),
                        Some(b'}') => break,
                        Some(_) => j += 1,
                    }
                }
                if out.len() == MAX_REFS_PER_EXPRESSION {
                    return Err(AddressError::TooManyRefs {
                        max: MAX_REFS_PER_EXPRESSION,
                    });
                }
                let addr = resolver.parse(&expr[i + 1..j])?;
                out.push((i..j + 1, addr));
                i = j + 1;
            }
            b'}' => return Err(AddressError::UnbalancedBrace { at: i }),
            _ => i += 1,
        }
    }
    Ok(out)
}
