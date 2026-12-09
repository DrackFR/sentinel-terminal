//! Declarative `.CMD` widget runner and the frozen [`DotWidgetSpec`] (§4.4, §4.11).
//!
//! Widgets are declared in Python with `@sq.widget(name="VOLARB", …)` inside a project's
//! `widgets/` directory. [`DotWidgetRunner::discover`] runs a describe job whose single Arrow
//! output carries one JSON spec per widget (control-plane, never rows);
//! [`DotWidgetRunner::run`] validates the parameters against the spec BEFORE any user code is
//! dispatched, and the Python runner validates them again before calling the widget function.
//! Widget outputs come back as Arrow IPC batches (`JobEvent::Output`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use arrow_array::{Array, StringArray};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::jobs::{JobEvent, JobExit, JobHandle, JobKind, JobSpec};
use crate::pool::WorkerPool;
use crate::shm_bridge::read_batch;
use crate::SQuantError;

/// Frozen widget declaration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DotWidgetSpec {
    /// `^[A-Z][A-Z0-9_]{1,15}$`, invoked as `.NAME`.
    pub name: String,
    /// Human title.
    pub title: String,
    /// Parameters (auto-generated control bar).
    pub params: Vec<ParamSpec>,
    /// Outputs.
    pub outputs: Vec<OutputSpec>,
    /// Refresh policy.
    pub refresh: RefreshPolicy,
    /// (A2) Control-bar run button label, <= 12 characters; `None` = "Run".
    #[serde(default)]
    pub run_label: Option<String>,
}

/// One widget parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamSpec {
    /// `^[a-z][a-z0-9_]{0,31}$`.
    pub id: String,
    /// Label.
    pub label: String,
    /// Kind and constraints.
    pub kind: ParamKind,
    /// Default value as JSON text.
    pub default_json: Option<String>,
    /// Whether a value (or default) is mandatory.
    pub required: bool,
    /// (A2) Accordion section title in the control bar; `None` = top row.
    #[serde(default)]
    pub group: Option<String>,
}

/// Parameter kinds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ParamKind {
    /// Free text up to `max_len` characters.
    Text {
        /// Maximum characters.
        max_len: u16,
    },
    /// Finite float.
    Number {
        /// Inclusive minimum.
        min: Option<f64>,
        /// Inclusive maximum.
        max: Option<f64>,
        /// Step from `min` (or 0).
        step: Option<f64>,
    },
    /// Integer.
    Integer {
        /// Inclusive minimum.
        min: Option<i64>,
        /// Inclusive maximum.
        max: Option<i64>,
    },
    /// Boolean.
    Bool,
    /// ISO date `YYYY-MM-DD`.
    Date,
    /// RFC 3339 instant.
    Timestamp,
    /// One of `choices`.
    Enum {
        /// Allowed values.
        choices: Vec<String>,
    },
    /// A FIGI.
    Figi,
    /// A universe identifier.
    Universe,
    /// Knowledge cutoff (date or instant), never beyond the job ceiling.
    AsOf,
}

/// One widget output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSpec {
    /// `^[a-z][a-z0-9_]{0,31}$`.
    pub id: String,
    /// Rendering kind.
    pub kind: OutputKind,
    /// (A2) Output title.
    #[serde(default)]
    pub title: Option<String>,
    /// (A2) Outputs sharing a tab label render in one function tab; `None` = main view.
    #[serde(default)]
    pub tab: Option<String>,
    /// (A2) A row/cell/point click sets this declared param and re-runs the widget.
    #[serde(default)]
    pub select_param: Option<String>,
}

/// Output rendering kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    /// Grid.
    Table,
    /// Line/area chart.
    TimeSeries,
    /// Scatter.
    Scatter,
    /// Heatmap.
    Heatmap,
    /// Histogram.
    Histogram,
    /// Box plot.
    BoxPlot,
    /// Single KPI.
    Kpi,
    /// Text block.
    Text,
    /// (A2) Categorical bars (grouped/stacked, optionally signed).
    Bar,
    /// (A2) Numeric-x lines (e.g. KDE curves).
    Line,
    /// (A2) Radar: <= 12 axes x <= 8 series.
    Radar,
    /// (A2) ISO-3166 alpha-3 keyed values.
    Choropleth,
}

/// Refresh policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "seconds", rename_all = "snake_case")]
pub enum RefreshPolicy {
    /// Only on demand.
    Manual,
    /// Whenever a parameter changes.
    OnParamChange,
    /// Every N seconds (>= 60).
    IntervalSeconds(u32),
}

/// Validates `^[A-Z][A-Z0-9_]{1,15}$` (without the leading dot).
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
        Err(SQuantError::InvalidWidgetName(name.to_owned()))
    }
}

/// Parses a `.NAME` dot-command (leading dot optional) into its validated name.
pub fn parse_dot_command(command: &str) -> Result<String, SQuantError> {
    let name = command.trim().strip_prefix('.').unwrap_or(command.trim());
    validate_widget_name(name).map_err(|_| SQuantError::InvalidWidgetName(command.to_owned()))?;
    Ok(name.to_owned())
}

fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

impl DotWidgetSpec {
    /// Parses and validates a spec serialized by `squant.widgets`.
    pub fn from_json(text: &str) -> Result<Self, SQuantError> {
        let spec: Self = serde_json::from_str(text).map_err(|e| SQuantError::InvalidWidget {
            widget: "?".into(),
            reason: e.to_string(),
        })?;
        spec.validate()?;
        Ok(spec)
    }

    /// Canonical JSON.
    pub fn to_json(&self) -> Result<String, SQuantError> {
        serde_json::to_string(self).map_err(|e| self.err(e.to_string()))
    }

    fn err(&self, reason: impl Into<String>) -> SQuantError {
        SQuantError::InvalidWidget {
            widget: self.name.clone(),
            reason: reason.into(),
        }
    }

    /// Structural validation of the declaration.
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
                ParamKind::Number { step: Some(s), .. } if !(s.is_finite() && *s > 0.0) => {
                    return Err(self.err(format!("param `{}`: step must be positive", p.id)))
                }
                ParamKind::Integer {
                    min: Some(lo),
                    max: Some(hi),
                } if lo > hi => return Err(self.err(format!("param `{}`: min > max", p.id))),
                ParamKind::Enum { choices } if choices.is_empty() => {
                    return Err(self.err(format!("param `{}`: enum without choices", p.id)))
                }
                _ => {}
            }
            if let Some(default) = &p.default_json {
                let value: Value = serde_json::from_str(default)
                    .map_err(|e| self.err(format!("param `{}` default: {e}", p.id)))?;
                check_value(&p.kind, &value, None)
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
        }
        for o in &self.outputs {
            if let Some(param) = &o.select_param {
                if !ids.contains(param.as_str()) {
                    return Err(self.err(format!(
                        "output `{}` select_param `{param}` is not a declared param",
                        o.id
                    )));
                }
            }
            for (field, value) in [("title", &o.title), ("tab", &o.tab)] {
                if value
                    .as_ref()
                    .is_some_and(|v| v.trim().is_empty() || v.chars().count() > 64)
                {
                    return Err(self.err(format!(
                        "output `{}` {field} must be 1..=64 characters",
                        o.id
                    )));
                }
            }
        }
        if self.params.iter().any(|p| {
            p.group
                .as_ref()
                .is_some_and(|g| g.trim().is_empty() || g.chars().count() > 64)
        }) {
            return Err(self.err("param group must be 1..=64 characters"));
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

    /// Validates user parameters and returns them with defaults applied.
    ///
    /// Unknown ids, missing required values and out-of-range values are rejected; `as_of`
    /// parameters may not exceed `as_of_ceiling`.
    pub fn validate_params(
        &self,
        params: &Map<String, Value>,
        as_of_ceiling: Option<jiff::Timestamp>,
    ) -> Result<Map<String, Value>, SQuantError> {
        let known: BTreeSet<&str> = self.params.iter().map(|p| p.id.as_str()).collect();
        if let Some(unknown) = params.keys().find(|k| !known.contains(k.as_str())) {
            return Err(self.err(format!("unknown parameter `{unknown}`")));
        }
        let mut out = Map::new();
        for p in &self.params {
            let value = match params.get(&p.id) {
                Some(v) if !v.is_null() => v.clone(),
                _ => match &p.default_json {
                    Some(d) => serde_json::from_str(d).map_err(|e| self.err(e.to_string()))?,
                    None if p.required => {
                        return Err(self.err(format!("missing required parameter `{}`", p.id)))
                    }
                    None => Value::Null,
                },
            };
            if !value.is_null() {
                check_value(&p.kind, &value, as_of_ceiling)
                    .map_err(|e| self.err(format!("parameter `{}`: {e}", p.id)))?;
            }
            out.insert(p.id.clone(), value);
        }
        Ok(out)
    }
}

fn parse_as_of(s: &str) -> Result<jiff::Timestamp, String> {
    if let Ok(ts) = s.parse::<jiff::Timestamp>() {
        return Ok(ts);
    }
    let date: jiff::civil::Date = s
        .parse()
        .map_err(|_| format!("`{s}` is not a date or instant"))?;
    // A date-only as-of means "end of that day" in UTC.
    date.at(23, 59, 59, 999_999_999)
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .map(|z| z.timestamp())
        .map_err(|e| e.to_string())
}

fn check_value(
    kind: &ParamKind,
    v: &Value,
    ceiling: Option<jiff::Timestamp>,
) -> Result<(), String> {
    let as_str = || v.as_str().ok_or_else(|| "expected a string".to_owned());
    match kind {
        ParamKind::Text { max_len } => {
            let s = as_str()?;
            if s.chars().count() > usize::from(*max_len) {
                return Err(format!("longer than {max_len} characters"));
            }
        }
        ParamKind::Number { min, max, step } => {
            let x = v
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or("expected a finite number")?;
            if min.is_some_and(|m| x < m) || max.is_some_and(|m| x > m) {
                return Err(format!("{x} out of range"));
            }
            if let Some(step) = step {
                let k = (x - min.unwrap_or(0.0)) / step;
                if (k - k.round()).abs() > 1e-9 {
                    return Err(format!("{x} is not on step {step}"));
                }
            }
        }
        ParamKind::Integer { min, max } => {
            let x = v.as_i64().ok_or("expected an integer")?;
            if min.is_some_and(|m| x < m) || max.is_some_and(|m| x > m) {
                return Err(format!("{x} out of range"));
            }
        }
        ParamKind::Bool => {
            v.as_bool().ok_or("expected a boolean")?;
        }
        ParamKind::Date => {
            as_str()?
                .parse::<jiff::civil::Date>()
                .map_err(|_| "expected YYYY-MM-DD".to_owned())?;
        }
        ParamKind::Timestamp => {
            as_str()?
                .parse::<jiff::Timestamp>()
                .map_err(|_| "expected an RFC 3339 instant".to_owned())?;
        }
        ParamKind::Enum { choices } => {
            let s = as_str()?;
            if !choices.iter().any(|c| c == s) {
                return Err(format!("`{s}` is not one of the choices"));
            }
        }
        ParamKind::Figi => {
            sentinel_core::Figi::parse(as_str()?).map_err(|e| e.to_string())?;
        }
        ParamKind::Universe => {
            let s = as_str()?;
            let ok = !s.is_empty()
                && s.len() <= 64
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'));
            if !ok {
                return Err("invalid universe identifier".into());
            }
        }
        ParamKind::AsOf => {
            let ts = parse_as_of(as_str()?)?;
            if ceiling.is_some_and(|c| ts > c) {
                return Err("as_of beyond job ceiling".into());
            }
        }
    }
    Ok(())
}

/// Discovers and runs a project's dot-widgets in a worker pool.
#[derive(Debug)]
pub struct DotWidgetRunner {
    pool: WorkerPool,
    specs: Mutex<BTreeMap<String, DotWidgetSpec>>,
}

impl DotWidgetRunner {
    /// Creates a runner on `pool`.
    #[must_use]
    pub fn new(pool: WorkerPool) -> Self {
        Self {
            pool,
            specs: Mutex::new(BTreeMap::new()),
        }
    }

    /// Runs the describe job for `base.project_root` and caches the validated specs.
    pub async fn discover(&self, base: JobSpec) -> Result<Vec<DotWidgetSpec>, SQuantError> {
        let mut spec = base;
        spec.kind = JobKind::Callable {
            module: "squant.widgets".into(),
            function: "describe_project".into(),
        };
        spec.args_json = Vec::new();
        let events = self.pool.submit(spec).await?.collect().await;
        let mut table = None;
        for event in events {
            match event {
                JobEvent::Output { id, batch } if id == "widgets" => {
                    table = Some(
                        tokio::task::spawn_blocking(move || read_batch(&batch))
                            .await
                            .map_err(|e| SQuantError::Protocol(e.to_string()))??,
                    );
                }
                JobEvent::Finished { exit, .. } if exit != JobExit::Ok => {
                    return Err(SQuantError::InvalidWidget {
                        widget: "*".into(),
                        reason: format!("widget discovery failed: {exit:?}"),
                    });
                }
                _ => {}
            }
        }
        let table =
            table.ok_or_else(|| SQuantError::Protocol("describe job emitted no table".into()))?;
        let column = table
            .column_by_name("spec_json")
            .and_then(|c| c.as_any().downcast_ref::<StringArray>())
            .ok_or_else(|| SQuantError::Protocol("widgets table lacks spec_json".into()))?;
        let mut specs = Vec::with_capacity(column.len());
        for i in 0..column.len() {
            specs.push(DotWidgetSpec::from_json(column.value(i))?);
        }
        if let Ok(mut cache) = self.specs.lock() {
            cache.clear();
            for s in &specs {
                cache.insert(s.name.clone(), s.clone());
            }
        }
        Ok(specs)
    }

    /// Validates `params` for `.NAME` and submits the widget job (user code never runs when
    /// validation fails).
    pub async fn run(
        &self,
        command: &str,
        params: &Map<String, Value>,
        base: JobSpec,
    ) -> Result<JobHandle, SQuantError> {
        let name = parse_dot_command(command)?;
        let spec = self
            .specs
            .lock()
            .ok()
            .and_then(|c| c.get(&name).cloned())
            .ok_or_else(|| SQuantError::InvalidWidget {
                widget: name.clone(),
                reason: "unknown widget (run discover first)".into(),
            })?;
        let params = spec.validate_params(params, Some(base.as_of_ceiling))?;
        let mut job = base;
        job.kind = JobKind::DotWidget { name };
        job.args_json = serde_json::to_vec(&params).map_err(|e| spec.err(e.to_string()))?;
        self.pool.submit(job).await
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn sample() -> DotWidgetSpec {
        DotWidgetSpec {
            name: "VOLARB".into(),
            title: "Vol arbitrage".into(),
            params: vec![
                ParamSpec {
                    id: "window".into(),
                    label: "Window".into(),
                    kind: ParamKind::Integer {
                        min: Some(5),
                        max: Some(250),
                    },
                    default_json: Some("20".into()),
                    required: true,
                    group: Some("Model".into()),
                },
                ParamSpec {
                    id: "figi".into(),
                    label: "FIGI".into(),
                    kind: ParamKind::Figi,
                    default_json: None,
                    required: true,
                    group: None,
                },
                ParamSpec {
                    id: "z".into(),
                    label: "Z".into(),
                    kind: ParamKind::Number {
                        min: Some(0.0),
                        max: Some(5.0),
                        step: Some(0.5),
                    },
                    default_json: None,
                    required: false,
                    group: None,
                },
                ParamSpec {
                    id: "as_of".into(),
                    label: "As of".into(),
                    kind: ParamKind::AsOf,
                    default_json: None,
                    required: false,
                    group: None,
                },
            ],
            outputs: vec![OutputSpec {
                id: "surface".into(),
                kind: OutputKind::Heatmap,
                title: Some("Surface".into()),
                tab: None,
                select_param: Some("figi".into()),
            }],
            refresh: RefreshPolicy::IntervalSeconds(300),
            run_label: Some("GO".into()),
        }
    }

    #[test]
    fn names_follow_the_frozen_pattern() {
        assert_eq!(parse_dot_command(".VOLARB").unwrap(), "VOLARB");
        assert!(parse_dot_command(".volarb").is_err());
        assert!(parse_dot_command(".TOO_LONG_NAME_12345").is_err());
        assert!(parse_dot_command(".V").is_err());
        assert!(validate_widget_name("SMFT_KPI").is_ok());
    }

    #[test]
    fn json_round_trip_is_lossless() {
        let spec = sample();
        let json = spec.to_json().unwrap();
        assert_eq!(DotWidgetSpec::from_json(&json).unwrap(), spec);
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            v["refresh"],
            serde_json::json!({"type": "interval_seconds", "seconds": 300})
        );
        assert_eq!(
            v["params"][0]["kind"],
            serde_json::json!({"type": "integer", "min": 5, "max": 250})
        );
        assert_eq!(v["outputs"][0]["kind"], "heatmap");
        let manual = serde_json::to_value(RefreshPolicy::Manual).unwrap();
        assert_eq!(manual, serde_json::json!({"type": "manual"}));
    }

    #[test]
    fn params_are_validated_with_defaults() {
        let spec = sample();
        let ok: Map<String, Value> =
            serde_json::from_str(r#"{"figi": "BBG000BLNNH6", "z": 1.5}"#).unwrap();
        let out = spec.validate_params(&ok, None).unwrap();
        assert_eq!(out["window"], 20);
        for bad in [
            r#"{"figi": "BBG000BLNNH6", "window": 1000}"#,
            r#"{"figi": "nope"}"#,
            r#"{"window": 20}"#,
            r#"{"figi": "BBG000BLNNH6", "z": 1.25}"#,
            r#"{"figi": "BBG000BLNNH6", "extra": 1}"#,
        ] {
            let m: Map<String, Value> = serde_json::from_str(bad).unwrap();
            assert!(spec.validate_params(&m, None).is_err(), "{bad}");
        }
        let ceiling: jiff::Timestamp = "2024-01-01T00:00:00Z".parse().unwrap();
        let late: Map<String, Value> =
            serde_json::from_str(r#"{"figi": "BBG000BLNNH6", "as_of": "2024-06-01"}"#).unwrap();
        assert!(spec.validate_params(&late, Some(ceiling)).is_err());
    }

    #[test]
    fn a2_fields_default_and_validate() {
        let legacy = r#"{"name":"OLD","title":"Old","params":[],"outputs":[{"id":"t","kind":"table"}],"refresh":{"type":"manual"}}"#;
        let spec = DotWidgetSpec::from_json(legacy).unwrap();
        assert_eq!(spec.run_label, None);
        assert_eq!(spec.outputs[0].select_param, None);
        for kind in [
            OutputKind::Bar,
            OutputKind::Line,
            OutputKind::Radar,
            OutputKind::Choropleth,
        ] {
            let mut s = sample();
            s.outputs[0].kind = kind;
            assert_eq!(DotWidgetSpec::from_json(&s.to_json().unwrap()).unwrap(), s);
        }
        let mut s = sample();
        s.outputs[0].select_param = Some("nope".into());
        assert!(s.validate().is_err());
        let mut s = sample();
        s.run_label = Some("Thirteen chars".into());
        assert!(s.validate().is_err());
    }

    #[test]
    fn invalid_declarations_are_rejected() {
        let mut s = sample();
        s.refresh = RefreshPolicy::IntervalSeconds(10);
        assert!(s.validate().is_err());
        let mut s = sample();
        s.outputs.clear();
        assert!(s.validate().is_err());
        let mut s = sample();
        s.params[0].default_json = Some("1000".into());
        assert!(s.validate().is_err());
        let mut s = sample();
        s.name = "volarb".into();
        assert!(matches!(
            s.validate(),
            Err(SQuantError::InvalidWidgetName(_))
        ));
    }
}
