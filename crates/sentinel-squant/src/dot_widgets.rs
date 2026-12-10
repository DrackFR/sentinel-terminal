//! Dot-widgets (`.NAME`): user Python scripts that run in the pool and render tables, charts
//! and text in a desktop panel (SPEC-0009 §4.4/§4.11, SPEC-0016 `.CMD`).
//!
//! A widget is one `.py` file. Its declaration is a JSON block in a PEP 723-style comment
//! header, so the host lists and validates widgets without starting Python:
//!
//! ```text
//! # /// squant-widget
//! # {"name": "RVOL", "title": "Rolling volatility",
//! #  "params": [{"id": "figi", "label": "FIGI", "kind": {"type": "figi"}, "required": true}],
//! #  "outputs": [{"id": "chart", "kind": "time_series"}]}
//! # ///
//! import squant as sq
//! def run(params): ...
//! ```
//!
//! The runner validates parameters against the declaration BEFORE any user code runs, then
//! calls `run(params)` in a worker; outputs come back as Arrow tables / chart specs / text.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::SQuantError;

/// Widget declaration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DotWidgetSpec {
    /// `^[A-Z][A-Z0-9_]{1,15}$`, invoked as `.NAME`.
    pub name: String,
    /// Title.
    pub title: String,
    /// One-line description.
    #[serde(default)]
    pub description: Option<String>,
    /// Parameters (the control bar).
    #[serde(default)]
    pub params: Vec<ParamSpec>,
    /// Outputs.
    pub outputs: Vec<OutputSpec>,
    /// Refresh policy.
    #[serde(default)]
    pub refresh: RefreshPolicy,
    /// Run button label (≤ 12 chars); default "Run".
    #[serde(default)]
    pub run_label: Option<String>,
}

/// One parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamSpec {
    /// `^[a-z][a-z0-9_]{0,31}$`.
    pub id: String,
    /// Label.
    pub label: String,
    /// Kind and constraints.
    pub kind: ParamKind,
    /// Default value.
    #[serde(default)]
    pub default: Option<Value>,
    /// Whether a value (or default) is mandatory.
    #[serde(default)]
    pub required: bool,
    /// Control-bar group; `None` = top row.
    #[serde(default)]
    pub group: Option<String>,
}

/// Parameter kinds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ParamKind {
    /// Free text.
    Text {
        /// Most characters (default 256).
        #[serde(default)]
        max_len: Option<u16>,
    },
    /// Finite number.
    Number {
        /// Inclusive minimum.
        #[serde(default)]
        min: Option<f64>,
        /// Inclusive maximum.
        #[serde(default)]
        max: Option<f64>,
        /// Step.
        #[serde(default)]
        step: Option<f64>,
    },
    /// Integer.
    Integer {
        /// Inclusive minimum.
        #[serde(default)]
        min: Option<i64>,
        /// Inclusive maximum.
        #[serde(default)]
        max: Option<i64>,
    },
    /// Boolean.
    Bool,
    /// `YYYY-MM-DD`.
    Date,
    /// RFC 3339 instant.
    Timestamp,
    /// One of `choices`.
    Enum {
        /// Allowed values.
        choices: Vec<String>,
    },
    /// A FIGI (or a ticker the host resolves).
    Figi,
    /// A universe / board key.
    Universe,
    /// Knowledge cutoff; never later than the job ceiling.
    AsOf,
}

/// One output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSpec {
    /// `^[a-z][a-z0-9_]{0,31}$`.
    pub id: String,
    /// Rendering kind.
    pub kind: OutputKind,
    /// Title.
    #[serde(default)]
    pub title: Option<String>,
    /// Outputs sharing a tab label render together; `None` = main view.
    #[serde(default)]
    pub tab: Option<String>,
    /// A row click sets this declared param and re-runs.
    #[serde(default)]
    pub select_param: Option<String>,
}

/// Output kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    /// Grid.
    Table,
    /// Line chart over time.
    TimeSeries,
    /// Bars.
    Bar,
    /// Numeric-x lines.
    Line,
    /// Scatter.
    Scatter,
    /// Histogram.
    Histogram,
    /// Heatmap.
    Heatmap,
    /// Box plot.
    BoxPlot,
    /// One KPI.
    Kpi,
    /// Text block.
    Text,
    /// Radar.
    Radar,
    /// ISO-3166 keyed values.
    Choropleth,
}

/// Refresh policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", content = "seconds", rename_all = "snake_case")]
pub enum RefreshPolicy {
    /// On demand only.
    #[default]
    Manual,
    /// When a parameter changes.
    OnParamChange,
    /// Every N seconds (≥ 60).
    IntervalSeconds(u32),
}

/// Validates `^[A-Z][A-Z0-9_]{1,15}$` (without the dot).
///
/// # Errors
///
/// [`SQuantError::Invalid`].
pub fn validate_widget_name(name: &str) -> Result<(), SQuantError> {
    let b = name.as_bytes();
    let ok = (2..=16).contains(&b.len())
        && b[0].is_ascii_uppercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_');
    if ok {
        Ok(())
    } else {
        Err(SQuantError::Invalid(format!(
            "widget name `{name}` must match [A-Z][A-Z0-9_]{{1,15}}"
        )))
    }
}

/// `.NAME` (dot optional) → validated `NAME`.
///
/// # Errors
///
/// [`SQuantError::Invalid`].
pub fn parse_dot_command(command: &str) -> Result<String, SQuantError> {
    let t = command.trim();
    let name = t.strip_prefix('.').unwrap_or(t).to_ascii_uppercase();
    validate_widget_name(&name)?;
    Ok(name)
}

fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

const HEADER_OPEN: &str = "# /// squant-widget";
const HEADER_CLOSE: &str = "# ///";

/// Extracts and validates the declaration header of a widget source.
///
/// # Errors
///
/// [`SQuantError::Invalid`] when the header is missing, not JSON, or invalid.
pub fn parse_header(source: &str) -> Result<DotWidgetSpec, SQuantError> {
    let mut lines = source.lines().map(str::trim_end);
    if !lines.by_ref().any(|l| l.trim() == HEADER_OPEN) {
        return Err(SQuantError::Invalid(format!(
            "missing `{HEADER_OPEN}` header block"
        )));
    }
    let mut json = String::new();
    let mut closed = false;
    for line in lines {
        if line.trim() == HEADER_CLOSE {
            closed = true;
            break;
        }
        let body = line
            .trim_start()
            .strip_prefix('#')
            .ok_or_else(|| SQuantError::Invalid("header lines must start with `#`".into()))?;
        json.push_str(body.strip_prefix(' ').unwrap_or(body));
        json.push('\n');
    }
    if !closed {
        return Err(SQuantError::Invalid(format!(
            "header block is not closed with `{HEADER_CLOSE}`"
        )));
    }
    let spec: DotWidgetSpec = serde_json::from_str(&json)
        .map_err(|e| SQuantError::Invalid(format!("widget header: {e}")))?;
    spec.validate()?;
    Ok(spec)
}

impl DotWidgetSpec {
    fn err(&self, reason: impl std::fmt::Display) -> SQuantError {
        SQuantError::Invalid(format!(".{}: {reason}", self.name))
    }

    /// Structural validation.
    ///
    /// # Errors
    ///
    /// [`SQuantError::Invalid`].
    pub fn validate(&self) -> Result<(), SQuantError> {
        validate_widget_name(&self.name)?;
        if self.title.trim().is_empty() || self.title.chars().count() > 128 {
            return Err(self.err("title must be 1..=128 characters"));
        }
        let mut ids = BTreeSet::new();
        for p in &self.params {
            if !valid_id(&p.id) || !ids.insert(p.id.as_str()) {
                return Err(self.err(format!("invalid or duplicate param id `{}`", p.id)));
            }
            match &p.kind {
                ParamKind::Number {
                    min: Some(lo),
                    max: Some(hi),
                    ..
                } if lo > hi => return Err(self.err(format!("param `{}`: min > max", p.id))),
                ParamKind::Integer {
                    min: Some(lo),
                    max: Some(hi),
                } if lo > hi => return Err(self.err(format!("param `{}`: min > max", p.id))),
                ParamKind::Enum { choices } if choices.is_empty() => {
                    return Err(self.err(format!("param `{}`: enum without choices", p.id)))
                }
                _ => {}
            }
            if let Some(default) = &p.default {
                check_value(&p.kind, default, None)
                    .map_err(|e| self.err(format!("param `{}` default: {e}", p.id)))?;
            }
        }
        if self.outputs.is_empty() {
            return Err(self.err("at least one output is required"));
        }
        let mut outs = BTreeSet::new();
        for o in &self.outputs {
            if !valid_id(&o.id) || !outs.insert(o.id.as_str()) {
                return Err(self.err(format!("invalid or duplicate output id `{}`", o.id)));
            }
            if let Some(param) = &o.select_param {
                if !ids.contains(param.as_str()) {
                    return Err(self.err(format!(
                        "output `{}` select_param `{param}` is not a declared param",
                        o.id
                    )));
                }
            }
        }
        if let Some(label) = &self.run_label {
            if label.trim().is_empty() || label.chars().count() > 12 {
                return Err(self.err("run_label must be 1..=12 characters"));
            }
        }
        if let RefreshPolicy::IntervalSeconds(s) = self.refresh {
            if s < 60 {
                return Err(self.err("refresh interval must be >= 60 seconds"));
            }
        }
        Ok(())
    }

    /// Validates user parameters and returns them with defaults applied. Unknown ids, missing
    /// required values and out-of-range values are rejected; an `as_of` param may not exceed
    /// `ceiling`.
    ///
    /// # Errors
    ///
    /// [`SQuantError::Invalid`].
    pub fn validate_params(
        &self,
        params: &Map<String, Value>,
        ceiling: Option<jiff::Timestamp>,
    ) -> Result<Map<String, Value>, SQuantError> {
        let known: BTreeSet<&str> = self.params.iter().map(|p| p.id.as_str()).collect();
        if let Some(unknown) = params.keys().find(|k| !known.contains(k.as_str())) {
            return Err(self.err(format!("unknown parameter `{unknown}`")));
        }
        let mut out = Map::new();
        for p in &self.params {
            let given = params
                .get(&p.id)
                .filter(|v| !v.is_null() && v.as_str() != Some(""));
            let value = match (given, &p.default) {
                (Some(v), _) => v.clone(),
                (None, Some(d)) => d.clone(),
                (None, None) if p.required => {
                    return Err(self.err(format!("missing required parameter `{}`", p.label)))
                }
                (None, None) => Value::Null,
            };
            let value = if value.is_null() {
                value
            } else {
                check_value(&p.kind, &value, ceiling)
                    .map_err(|e| self.err(format!("{}: {e}", p.label)))?
            };
            out.insert(p.id.clone(), value);
        }
        Ok(out)
    }
}

/// Checks (and normalises: numeric strings → numbers) one value against its kind.
fn check_value(
    kind: &ParamKind,
    value: &Value,
    ceiling: Option<jiff::Timestamp>,
) -> Result<Value, String> {
    let text = || value.as_str().map(str::trim);
    match kind {
        ParamKind::Text { max_len } => {
            let s = text().ok_or("expected text")?;
            if s.chars().count() > usize::from(max_len.unwrap_or(256)) {
                return Err("text too long".into());
            }
            Ok(Value::String(s.to_owned()))
        }
        ParamKind::Number { min, max, .. } => {
            let n = value
                .as_f64()
                .or_else(|| text().and_then(|s| s.parse().ok()))
                .filter(|n: &f64| n.is_finite())
                .ok_or("expected a number")?;
            if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                return Err("out of range".into());
            }
            Ok(serde_json::json!(n))
        }
        ParamKind::Integer { min, max } => {
            let n = value
                .as_i64()
                .or_else(|| text().and_then(|s| s.parse().ok()))
                .ok_or("expected an integer")?;
            if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                return Err("out of range".into());
            }
            Ok(Value::from(n))
        }
        ParamKind::Bool => value
            .as_bool()
            .or_else(|| text().and_then(|s| s.parse().ok()))
            .map(Value::Bool)
            .ok_or_else(|| "expected true or false".into()),
        ParamKind::Date => {
            let s = text().ok_or("expected YYYY-MM-DD")?;
            s.parse::<jiff::civil::Date>()
                .map_err(|_| "expected YYYY-MM-DD".to_owned())?;
            Ok(Value::String(s.to_owned()))
        }
        ParamKind::Timestamp => {
            let s = text().ok_or("expected an RFC 3339 instant")?;
            s.parse::<jiff::Timestamp>()
                .map_err(|_| "expected an RFC 3339 instant".to_owned())?;
            Ok(Value::String(s.to_owned()))
        }
        ParamKind::AsOf => {
            let s = text().ok_or("expected a date or instant")?;
            // A date-only cutoff means the end of that day (UTC).
            let instant = if s.len() == 10 {
                s.parse::<jiff::civil::Date>()
                    .map_err(|_| "expected YYYY-MM-DD".to_owned())?;
                format!("{s}T23:59:59.999999999Z")
            } else {
                s.to_owned()
            };
            let t = instant
                .parse::<jiff::Timestamp>()
                .map_err(|_| "expected a date or instant".to_owned())?;
            if ceiling.is_some_and(|c| t > c) {
                return Err("as_of is after the job's knowledge ceiling".into());
            }
            Ok(Value::String(t.to_string()))
        }
        ParamKind::Enum { choices } => {
            let s = text().ok_or("expected a choice")?;
            if !choices.iter().any(|c| c == s) {
                return Err(format!("expected one of {}", choices.join(", ")));
            }
            Ok(Value::String(s.to_owned()))
        }
        ParamKind::Figi | ParamKind::Universe => {
            let s = text().ok_or("expected an identifier")?;
            if s.is_empty() || s.len() > 64 || s.chars().any(char::is_control) {
                return Err("expected an identifier".into());
            }
            Ok(Value::String(s.to_owned()))
        }
    }
}

/// Built-in sample widgets (sources embedded in the binary).
pub const BUILTIN_WIDGETS: [(&str, &str); 4] = [
    ("MOVERS", include_str!("../widgets/movers.py")),
    ("RVOL", include_str!("../widgets/rvol.py")),
    ("MACROZ", include_str!("../widgets/macroz.py")),
    ("HELLO", include_str!("../widgets/hello.py")),
];

/// One listed widget.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WidgetEntry {
    /// `NAME`.
    pub name: String,
    /// Shipped with Sentinel (read-only; a user widget of the same name shadows it).
    pub builtin: bool,
    /// File on disk.
    pub path: PathBuf,
    /// Parsed declaration, when valid.
    pub spec: Option<DotWidgetSpec>,
    /// Why the declaration is invalid.
    pub error: Option<String>,
}

/// User widgets in `<dir>/<NAME>.py`; built-ins materialised in `<dir>/_builtin/`.
#[derive(Debug, Clone)]
pub struct WidgetStore {
    dir: PathBuf,
}

impl WidgetStore {
    /// A store rooted at `dir` (created on first write). Blocking I/O.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Store directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn builtin_dir(&self) -> PathBuf {
        self.dir.join("_builtin")
    }

    /// Writes the built-in sources (refreshing them when the binary changed).
    ///
    /// # Errors
    ///
    /// I/O errors.
    pub fn ensure_builtins(&self) -> Result<(), SQuantError> {
        let dir = self.builtin_dir();
        std::fs::create_dir_all(&dir).map_err(|e| SQuantError::io("create widget dir", e))?;
        for (name, source) in BUILTIN_WIDGETS {
            let path = dir.join(format!("{name}.py"));
            if std::fs::read_to_string(&path).ok().as_deref() != Some(source) {
                std::fs::write(&path, source).map_err(|e| SQuantError::io("write widget", e))?;
            }
        }
        Ok(())
    }

    fn entry(name: String, builtin: bool, path: PathBuf, source: Option<&str>) -> WidgetEntry {
        let parsed = source.map_or_else(
            || Err(SQuantError::Invalid("unreadable".into())),
            parse_header,
        );
        let (spec, error) = match parsed {
            Ok(spec) if spec.name == name => (Some(spec), None),
            Ok(spec) => (
                None,
                Some(format!(
                    "header name `{}` does not match the file name",
                    spec.name
                )),
            ),
            Err(e) => (None, Some(e.to_string())),
        };
        WidgetEntry {
            name,
            builtin,
            path,
            spec,
            error,
        }
    }

    /// Every widget, sorted by name; a user widget shadows a built-in of the same name.
    ///
    /// # Errors
    ///
    /// I/O errors writing the built-ins.
    pub fn list(&self) -> Result<Vec<WidgetEntry>, SQuantError> {
        self.ensure_builtins()?;
        let mut out: std::collections::BTreeMap<String, WidgetEntry> = BUILTIN_WIDGETS
            .iter()
            .map(|(name, source)| {
                let path = self.builtin_dir().join(format!("{name}.py"));
                (
                    (*name).to_owned(),
                    Self::entry((*name).to_owned(), true, path, Some(source)),
                )
            })
            .collect();
        if let Ok(dir) = std::fs::read_dir(&self.dir) {
            for item in dir.flatten() {
                let path = item.path();
                let Some(stem) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|_| path.extension().is_some_and(|e| e == "py"))
                else {
                    continue;
                };
                if validate_widget_name(stem).is_err() {
                    continue;
                }
                let source = std::fs::read_to_string(&path).ok();
                out.insert(
                    stem.to_owned(),
                    Self::entry(stem.to_owned(), false, path, source.as_deref()),
                );
            }
        }
        Ok(out.into_values().collect())
    }

    /// One widget and its source.
    ///
    /// # Errors
    ///
    /// [`SQuantError::Invalid`] for an unknown name.
    pub fn get(&self, name: &str) -> Result<(WidgetEntry, String), SQuantError> {
        let name = parse_dot_command(name)?;
        let user = self.dir.join(format!("{name}.py"));
        if let Ok(source) = std::fs::read_to_string(&user) {
            return Ok((Self::entry(name, false, user, Some(&source)), source));
        }
        let (_, source) = BUILTIN_WIDGETS
            .iter()
            .find(|(n, _)| *n == name)
            .ok_or_else(|| SQuantError::Invalid(format!("no widget .{name}")))?;
        self.ensure_builtins()?;
        let path = self.builtin_dir().join(format!("{name}.py"));
        Ok((
            Self::entry(name, true, path, Some(source)),
            (*source).to_owned(),
        ))
    }

    /// Saves a user widget (the name comes from the header). Returns the entry.
    ///
    /// # Errors
    ///
    /// [`SQuantError::Invalid`] for an invalid header or an oversized source.
    pub fn save(&self, source: &str) -> Result<WidgetEntry, SQuantError> {
        if source.len() > 256 * 1024 {
            return Err(SQuantError::Invalid(
                "widget source larger than 256 KiB".into(),
            ));
        }
        let spec = parse_header(source)?;
        std::fs::create_dir_all(&self.dir).map_err(|e| SQuantError::io("create widget dir", e))?;
        let path = self.dir.join(format!("{}.py", spec.name));
        std::fs::write(&path, source).map_err(|e| SQuantError::io("write widget", e))?;
        Ok(WidgetEntry {
            name: spec.name.clone(),
            builtin: false,
            path,
            spec: Some(spec),
            error: None,
        })
    }

    /// Deletes a user widget (built-ins cannot be deleted).
    ///
    /// # Errors
    ///
    /// [`SQuantError::Invalid`] when there is no such user widget.
    pub fn delete(&self, name: &str) -> Result<(), SQuantError> {
        let name = parse_dot_command(name)?;
        let path = self.dir.join(format!("{name}.py"));
        std::fs::remove_file(&path)
            .map_err(|_| SQuantError::Invalid(format!("no user widget .{name}")))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn builtins_parse() {
        for (name, source) in BUILTIN_WIDGETS {
            let spec = parse_header(source).unwrap();
            assert_eq!(spec.name, name);
        }
    }

    #[test]
    fn headers_and_params_are_validated() {
        let src = "# /// squant-widget\n# {\"name\": \"VOLX\", \"title\": \"Vol\",\n#  \"params\": [{\"id\": \"window\", \"label\": \"Window\", \"kind\": {\"type\": \"integer\", \"min\": 5, \"max\": 250}, \"default\": 21},\n#   {\"id\": \"figi\", \"label\": \"FIGI\", \"kind\": {\"type\": \"figi\"}, \"required\": true},\n#   {\"id\": \"as_of\", \"label\": \"As of\", \"kind\": {\"type\": \"as_of\"}}],\n#  \"outputs\": [{\"id\": \"chart\", \"kind\": \"time_series\"}]}\n# ///\ndef run(p):\n    return None\n";
        let spec = parse_header(src).unwrap();
        let mut given = Map::new();
        given.insert("figi".into(), "BBG000B9XRY4".into());
        given.insert("window".into(), "63".into());
        let ok = spec.validate_params(&given, None).unwrap();
        assert_eq!(ok["window"], 63);
        assert!(ok["as_of"].is_null());
        given.insert("window".into(), 3.into());
        assert!(spec.validate_params(&given, None).is_err());
        given.insert("window".into(), 21.into());
        given.insert("nope".into(), 1.into());
        assert!(spec.validate_params(&given, None).is_err());
        given.remove("nope");
        given.insert("as_of".into(), "2030-01-01".into());
        let ceiling: jiff::Timestamp = "2026-12-10T00:00:00Z".parse().unwrap();
        assert!(spec.validate_params(&given, Some(ceiling)).is_err());
        given.insert("as_of".into(), "2026-12-01".into());
        let ok = spec.validate_params(&given, Some(ceiling)).unwrap();
        assert!(ok["as_of"]
            .as_str()
            .unwrap()
            .starts_with("2026-12-01T23:59:59"));
        given.remove("figi");
        assert!(spec.validate_params(&given, None).is_err());

        assert!(parse_header("def run(p): pass").is_err());
        assert!(parse_header("# /// squant-widget\n# {\"name\": \"x\"}\n# ///").is_err());
        assert_eq!(parse_dot_command(" .rvol ").unwrap(), "RVOL");
        assert!(parse_dot_command(".R").is_err());
    }

    #[test]
    fn the_store_lists_saves_shadows_and_deletes() {
        let tmp = tempfile::tempdir().unwrap();
        let store = WidgetStore::new(tmp.path().join("widgets"));
        let names: Vec<String> = store.list().unwrap().into_iter().map(|w| w.name).collect();
        assert_eq!(names, vec!["HELLO", "MACROZ", "MOVERS", "RVOL"]);
        let src = BUILTIN_WIDGETS[3].1.replace("\"HELLO\"", "\"MINE\"");
        let saved = store.save(&src).unwrap();
        assert_eq!(saved.name, "MINE");
        let listed = store.list().unwrap();
        assert!(listed
            .iter()
            .any(|w| w.name == "MINE" && !w.builtin && w.spec.is_some()));
        let (entry, source) = store.get(".mine").unwrap();
        assert!(!entry.builtin);
        assert_eq!(source, src);
        assert!(store.get("HELLO").unwrap().0.builtin);
        store.save(BUILTIN_WIDGETS[3].1).unwrap();
        assert!(!store.get("HELLO").unwrap().0.builtin);
        store.delete("HELLO").unwrap();
        assert!(store.get("HELLO").unwrap().0.builtin);
        assert!(store.delete("HELLO").is_err());
    }
}
