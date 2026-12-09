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
        namespaced_id(self.namespace(), &self.normalize(code)?)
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

/// `"<ns>:<normalized>"` as a `SeriesId` (at most [`MAX_ID_LEN`] bytes).
fn namespaced_id(namespace: &str, normalized: &str) -> Result<SeriesId, AddressError> {
    let id = format!("{namespace}:{normalized}");
    if id.len() > MAX_ID_LEN {
        return Err(AddressError::TooLong { len: id.len() });
    }
    SeriesId::new(id).map_err(|_| AddressError::Syntax {
        template: "<PREFIX>:<CODE>",
        detail: "normalized code is not a valid series id",
        hint: None,
    })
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
                    key: key.into_parts(),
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
                    key: key.into_parts(),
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
                    key: key.into_parts(),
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
                // Same id as `handler.canonical(code)`, without parsing twice.
                let parsed = parse_builtin(kind, code, self.wb_areas())?;
                let series_id = namespaced_id(kind.namespace(), &parsed.normalized)?;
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::BTreeSet;

    use super::*;
    use crate::macro_intl::test_support::{fixture, sid};
    use crate::macro_intl::worldbank::parse_area_table;

    const ALL_CODES: [&str; 19] = [
        "address.empty",
        "address.no_prefix",
        "address.unknown_prefix",
        "address.prefix_not_implemented",
        "address.prefix_excluded",
        "address.syntax",
        "address.invalid_char",
        "address.wildcard",
        "address.multi_value",
        "address.too_long",
        "address.wb_area_needs_iso3",
        "address.wb_aggregate_iso2",
        "address.unknown_namespace",
        "address.non_canonical",
        "address.ambiguous_owner",
        "address.duplicate_handler",
        "address.prefix_not_reserved",
        "address.too_many_refs",
        "address.unbalanced_brace",
    ];

    fn builtin() -> GlobalSeriesResolver {
        GlobalSeriesResolver::with_builtin()
    }

    fn with_table() -> GlobalSeriesResolver {
        let table = parse_area_table(&fixture("wb_country.json")).unwrap();
        GlobalSeriesResolver::with_builtin().with_wb_areas(table)
    }

    fn code_of_err<T: std::fmt::Debug>(r: Result<T, AddressError>) -> &'static str {
        r.unwrap_err().code()
    }

    /// `<ns>:<code>` handler with identity normalization (test-only).
    struct Ns {
        prefix: &'static str,
        ns: &'static str,
        provider: &'static str,
    }

    impl NamespacedPrefix for Ns {
        fn prefix(&self) -> &'static str {
            self.prefix
        }
        fn namespace(&self) -> &'static str {
            self.ns
        }
        fn provider_id(&self) -> &'static str {
            self.provider
        }
        fn normalize(&self, code: &str) -> Result<String, AddressError> {
            Ok(code.to_owned())
        }
    }

    fn ns(
        prefix: &'static str,
        ns: &'static str,
        provider: &'static str,
    ) -> Arc<dyn PrefixHandler> {
        Arc::new(Ns {
            prefix,
            ns,
            provider,
        })
    }

    /// A handler owning ids that start with `stem` (dotted or colon), no namespace hint.
    struct Stem {
        prefix: &'static str,
        stem: &'static str,
        provider: &'static str,
    }

    impl PrefixHandler for Stem {
        fn prefix(&self) -> &'static str {
            self.prefix
        }
        fn provider_id(&self) -> &'static str {
            self.provider
        }
        fn canonical(&self, code: &str) -> Result<SeriesId, AddressError> {
            Ok(SeriesId::new(format!("{}{code}", self.stem)).unwrap())
        }
        fn owns(&self, id: &SeriesId) -> bool {
            id.as_str().starts_with(self.stem)
        }
        fn alias(&self, id: &SeriesId) -> Option<String> {
            let rest = id.as_str().strip_prefix(self.stem)?;
            Some(format!("{}:{rest}", self.prefix))
        }
    }

    #[test]
    fn canonical_table_4_2_2() {
        let r = builtin();
        let rows: [(&str, &str, Option<DbnReleasePin>); 8] = [
            ("wb:ny.gdp.mktp.kd.zg/bra", "wb:NY.GDP.MKTP.KD.ZG/BRA", None),
            (
                "DBN:IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change",
                "dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change",
                Some(DbnReleasePin::Release("2025-04".into())),
            ),
            (
                "DBN:IMF/WEO:latest/BRA.NGDP_RPCH.pcent_change",
                "dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change",
                Some(DbnReleasePin::Latest),
            ),
            (
                "DBN:IMF/WEO/BRA.NGDP_RPCH.pcent_change",
                "dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change",
                Some(DbnReleasePin::None),
            ),
            (
                "DBN:ECB/EXR/M.USD.EUR.SP00.A",
                "dbn:ECB/EXR/M.USD.EUR.SP00.A",
                Some(DbnReleasePin::None),
            ),
            (
                "estat:prc_hicp_minr/M.RCH_A.TOTAL.EA",
                "estat:PRC_HICP_MINR/M.RCH_A.TOTAL.EA",
                None,
            ),
            (
                "OECD:OECD.SDD.STES/DSD_STES@DF_CLI/USA.M.LI.IX._Z.AA.IX._Z.H",
                "oecd:OECD.SDD.STES/DSD_STES@DF_CLI/USA.M.LI.IX._Z.AA.IX._Z.H",
                None,
            ),
            ("BIS:WS_CBPOL/M.US", "bis:WS_CBPOL/M.US", None),
        ];
        for (input, id, pin) in rows {
            let a = r.parse(input).unwrap();
            assert_eq!(a.series_id.as_str(), id, "{input}");
            if let Some(pin) = pin {
                match &a.target {
                    AddressTarget::Dbn { release, .. } => assert_eq!(*release, pin, "{input}"),
                    other => panic!("{input}: {other:?}"),
                }
            }
            // Leading and trailing ASCII spaces are trimmed.
            assert_eq!(
                r.parse(&format!("  {input} ")).unwrap().series_id,
                a.series_id
            );
        }
        let a = r.parse("BIS:WS_CBPOL/M.US").unwrap();
        assert_eq!(a.provider_id, "bis");
        assert_eq!(a.prefix, "BIS");
    }

    #[test]
    fn two_hundred_generated_round_trips() {
        let r = builtin();
        let mut n = 0;
        for i in 0..40 {
            let inputs = [
                format!("WB:IND.{i}.X_Z/A{:02}", i % 100),
                format!("DBN:P{i}/DS_{i}:2025-0{}/S.{i}.x+y", i % 9 + 1),
                format!("ESTAT:ds_{i}/M.K{i}.TOTAL.EA{}", i % 21),
                format!("OECD:Ag.{i}/Flow_{i}@DF/A.B-{i}._Z"),
                format!("bis:WS_F{i}/M.C{i}.x"),
            ];
            for input in inputs {
                let a = r.parse(&input).unwrap();
                let alias = r.alias(&a.series_id).unwrap();
                assert_eq!(r.parse(&alias).unwrap().series_id, a.series_id, "{input}");
                assert_eq!(
                    r.from_series_id(&a.series_id).unwrap().series_id,
                    a.series_id
                );
                assert_eq!(r.provider_for(&a.series_id), Some(a.provider_id));
                n += 1;
            }
        }
        assert_eq!(n, 200);
    }

    #[test]
    fn every_error_code_is_produced() {
        let r = builtin();
        let t = with_table();
        let mut seen = BTreeSet::new();
        let mut see = |code: &'static str| {
            seen.insert(code);
        };
        see(code_of_err(r.parse("")));
        see(code_of_err(r.parse("   ")));
        see(code_of_err(r.parse("WBNYGDP")));
        see(code_of_err(r.parse("ZZ:abc")));
        assert_eq!(
            code_of_err(r.parse("BLS:")),
            "address.prefix_not_implemented"
        );
        see(code_of_err(r.parse("BLS:CUUR0000SA0")));
        assert_eq!(code_of_err(r.parse("YF:")), "address.prefix_excluded");
        see(code_of_err(r.parse("YF:PETR4.SA")));
        let syntax = r.parse("BIS:CBPOL/M.US").unwrap_err();
        assert_eq!(syntax.code(), "address.syntax");
        assert!(
            syntax.message_en().contains("WS_CBPOL"),
            "{}",
            syntax.message_en()
        );
        see(syntax.code());
        let syntax = r.parse("ESTAT:PRC_HICP_MINR").unwrap_err();
        assert!(syntax.message_en().contains("ESTAT:"));
        assert!(!syntax.message_pt().is_empty());
        see(code_of_err(r.parse("WB:NY.GDP!/BRA")));
        see(code_of_err(r.parse("ESTAT:PRC_HICP_MINR/M..TOTAL.EA")));
        see(code_of_err(
            r.parse("ESTAT:PRC_HICP_MINR/M.RCH_A+B.TOTAL.EA"),
        ));

        // 129-byte canonical id (`dbn:` + 60 + "/" + 1 + "/" + 62).
        let long = format!("DBN:{}/D/{}", "A".repeat(60), "S".repeat(62));
        let err = r.parse(&long).unwrap_err();
        assert!(matches!(err, AddressError::TooLong { len: 129 }), "{err:?}");
        see(err.code());
        let ok = format!("DBN:{}/D/{}", "A".repeat(60), "S".repeat(61));
        assert_eq!(r.parse(&ok).unwrap().series_id.as_str().len(), 128);

        see(code_of_err(r.parse("WB:NY.GDP.MKTP.KD.ZG/BR")));
        let agg = t.parse("WB:NY.GDP.MKTP.KD.ZG/1W").unwrap_err();
        assert_eq!(agg.code(), "address.wb_aggregate_iso2");
        assert!(agg.message_en().contains("WLD"), "{}", agg.message_en());
        see(agg.code());
        see(code_of_err(r.from_series_id(&sid("fred.CPIAUCSL"))));
        see(code_of_err(
            r.from_series_id(&sid("wb:ny.gdp.mktp.kd.zg/bra")),
        ));

        let mut amb = builtin();
        amb.register(Arc::new(Stem {
            prefix: "EIA",
            stem: "dup:",
            provider: "eia_test",
        }))
        .unwrap();
        amb.register(Arc::new(Stem {
            prefix: "FISCAL",
            stem: "dup:",
            provider: "fiscal_test",
        }))
        .unwrap();
        see(code_of_err(amb.from_series_id(&sid("dup:X"))));
        let mut reg = builtin();
        see(code_of_err(reg.register(ns("WB", "wbx", "x"))));
        see(code_of_err(reg.register(ns("ZZ", "zz", "x"))));
        let many = "{WB:FP.CPI.TOTL.ZG/WLD}+".repeat(17);
        see(code_of_err(scan_refs(&r, &many)));
        see(code_of_err(scan_refs(&r, "{WB:X/BRA")));

        let expected: BTreeSet<&str> = ALL_CODES.into_iter().collect();
        assert_eq!(seen, expected);
        // Messages never echo more than 64 bytes of input.
        let huge = format!("{}:x", "Q".repeat(500));
        let msg = r.parse(&huge).unwrap_err().message_en();
        assert!(msg.len() < 200, "{msg}");
    }

    #[test]
    fn world_bank_areas() {
        let r = builtin();
        let t = with_table();
        let wb = |res: &GlobalSeriesResolver, area: &str| {
            res.parse(&format!("WB:NY.GDP.MKTP.KD.ZG/{area}"))
        };
        assert_eq!(
            wb(&r, "BR").unwrap_err().code(),
            "address.wb_area_needs_iso3"
        );
        assert_eq!(
            wb(&t, "BR").unwrap().series_id.as_str(),
            "wb:NY.GDP.MKTP.KD.ZG/BRA"
        );
        assert_eq!(
            wb(&t, "br").unwrap().series_id.as_str(),
            "wb:NY.GDP.MKTP.KD.ZG/BRA"
        );
        assert_eq!(
            wb(&t, "1W").unwrap_err().code(),
            "address.wb_aggregate_iso2"
        );
        assert_eq!(
            wb(&r, "1W").unwrap_err().code(),
            "address.wb_area_needs_iso3"
        );
        assert_eq!(
            wb(&t, "QQ").unwrap_err().code(),
            "address.wb_area_needs_iso3"
        );
        assert_eq!(
            wb(&t, "WLD").unwrap().series_id.as_str(),
            "wb:NY.GDP.MKTP.KD.ZG/WLD"
        );
        assert_eq!(
            wb(&r, "WLD").unwrap().series_id.as_str(),
            "wb:NY.GDP.MKTP.KD.ZG/WLD"
        );
        // The table resolves a stored id like any other.
        let id = sid("wb:NY.GDP.MKTP.KD.ZG/BRA");
        assert_eq!(t.provider_for(&id), Some("worldbank"));
    }

    #[test]
    fn expression_references() {
        let r = builtin();
        let expr = "{ESTAT:PRC_HICP_MINR/M.RCH_A.TOTAL.EA} - {WB:FP.CPI.TOTL.ZG/WLD}";
        let refs = scan_refs(&r, expr).unwrap();
        assert_eq!(refs.len(), 2);
        assert!(refs[0].0.end <= refs[1].0.start);
        assert_eq!(
            &expr[refs[0].0.clone()],
            "{ESTAT:PRC_HICP_MINR/M.RCH_A.TOTAL.EA}"
        );
        assert_eq!(&expr[refs[1].0.clone()], "{WB:FP.CPI.TOTL.ZG/WLD}");
        assert_eq!(refs[1].1.series_id.as_str(), "wb:FP.CPI.TOTL.ZG/WLD");
        let sixteen = "{WB:FP.CPI.TOTL.ZG/WLD}".repeat(16);
        assert_eq!(
            scan_refs(&r, &sixteen).unwrap().len(),
            MAX_REFS_PER_EXPRESSION
        );
        let err = scan_refs(&r, &"{WB:FP.CPI.TOTL.ZG/WLD}".repeat(17)).unwrap_err();
        assert_eq!(err.code(), "address.too_many_refs");
        assert_eq!(
            scan_refs(&r, "{WB:X/BRA").unwrap_err().code(),
            "address.unbalanced_brace"
        );
        assert_eq!(
            scan_refs(&r, "{WB:X{/BRA}").unwrap_err().code(),
            "address.unbalanced_brace"
        );
        assert_eq!(
            scan_refs(&r, "a } b").unwrap_err().code(),
            "address.unbalanced_brace"
        );
        assert!(scan_refs(&r, "1 + 2").unwrap().is_empty());
    }

    #[test]
    fn registered_namespaced_handler() {
        assert_eq!(
            REGISTRABLE_PREFIXES,
            ["BLS", "BEA", "EIA", "FISCAL", "CFTC"]
        );
        let mut r = builtin();
        r.register(ns("BLS", "bls", "bls_test")).unwrap();
        let a = r.parse("BLS:X1").unwrap();
        assert_eq!(a.series_id.as_str(), "bls:X1");
        assert_eq!(r.provider_for(&sid("bls:X1")), Some("bls_test"));
        assert_eq!(r.alias(&sid("bls:X1")).unwrap(), "BLS:X1");
        assert_eq!(
            r.parse(&r.alias(&a.series_id).unwrap()).unwrap().series_id,
            a.series_id
        );
        // Check 1 runs before check 2.
        assert_eq!(
            r.register(ns("BLS", "bls2", "x")).unwrap_err().code(),
            "address.duplicate_handler"
        );
        assert_eq!(
            r.register(ns("BEA", "bls", "x")).unwrap_err().code(),
            "address.duplicate_handler"
        );
        assert_eq!(
            r.register(ns("WB", "wbx", "x")).unwrap_err().code(),
            "address.duplicate_handler"
        );
        for p in ["ZZ", "YF"] {
            assert_eq!(
                r.register(ns(p, "zz", "x")).unwrap_err().code(),
                "address.prefix_not_reserved"
            );
        }
        // Built-in routing is unchanged.
        assert_eq!(r.provider_for(&sid("bis:WS_CBPOL/M.US")), Some("bis"));
    }

    #[test]
    fn dotted_and_ambiguous_handlers() {
        let mut r = builtin();
        r.register(Arc::new(Stem {
            prefix: "BEA",
            stem: "beatest.",
            provider: "bea_test",
        }))
        .unwrap();
        assert_eq!(r.parse("BEA:X").unwrap().series_id.as_str(), "beatest.X");
        assert_eq!(r.provider_for(&sid("beatest.X")), Some("bea_test"));
        assert_eq!(r.provider_for(&sid("bls.X")), None);
        assert_eq!(
            r.from_series_id(&sid("bls.X")).unwrap_err().code(),
            "address.unknown_namespace"
        );

        let mut r = builtin();
        r.register(Arc::new(Stem {
            prefix: "EIA",
            stem: "dup:",
            provider: "eia_test",
        }))
        .unwrap();
        r.register(Arc::new(Stem {
            prefix: "FISCAL",
            stem: "dup:",
            provider: "fiscal_test",
        }))
        .unwrap();
        let id = sid("dup:X");
        assert_eq!(r.provider_for(&id), None);
        assert_eq!(
            r.from_series_id(&id).unwrap_err().code(),
            "address.ambiguous_owner"
        );
        assert_eq!(r.alias(&id).unwrap_err().code(), "address.ambiguous_owner");
    }

    #[test]
    fn canonical_check() {
        let r = builtin();
        for id in [
            "estat:prc_hicp_minr/M.RCH_A.TOTAL.EA",
            "wb:ny.gdp.mktp.kd.zg/bra",
            "dbn:IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change",
        ] {
            let id = sid(id);
            assert_eq!(
                r.from_series_id(&id).unwrap_err().code(),
                "address.non_canonical"
            );
            assert_eq!(r.alias(&id).unwrap_err().code(), "address.non_canonical");
            assert_eq!(r.provider_for(&id), None);
        }
        for (id, provider) in [
            ("estat:PRC_HICP_MINR/M.RCH_A.TOTAL.EA", "eurostat"),
            ("wb:NY.GDP.MKTP.KD.ZG/BRA", "worldbank"),
        ] {
            let id = sid(id);
            assert_eq!(r.provider_for(&id), Some(provider));
            assert_eq!(r.from_series_id(&id).unwrap().series_id, id);
        }
    }

    #[test]
    fn external_codes_skip_sdmx_checks() {
        let mut r = builtin();
        r.register(ns("CFTC", "cftctest", "cftc_test")).unwrap();
        assert_eq!(
            r.parse("CFTC:tff/fo/13874+/oi").unwrap().series_id.as_str(),
            "cftctest:tff/fo/13874+/oi"
        );
        assert_eq!(
            r.parse("ESTAT:PRC_HICP_MINR/M.RCH_A+B.TOTAL.EA")
                .unwrap_err()
                .code(),
            "address.multi_value"
        );
        assert_eq!(
            r.parse("CFTC:a{b").unwrap_err().code(),
            "address.invalid_char"
        );
        assert_eq!(
            r.parse("CFTC:a b").unwrap_err().code(),
            "address.invalid_char"
        );
        assert_eq!(r.parse("CFTC:").unwrap_err().code(), "address.syntax");
        let refs = scan_refs(&r, "{CFTC:tff/fo/13874+/oi} + {WB:FP.CPI.TOTL.ZG/WLD}").unwrap();
        assert_eq!(refs.len(), 2);
        assert!(refs[0].1.series_id.as_str().ends_with("13874+/oi"));
        assert_eq!(
            refs[0].1.target,
            AddressTarget::External {
                code: "tff/fo/13874+/oi".into()
            }
        );
    }
}
