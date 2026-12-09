//! JSON-stat 2.0 decoder for Eurostat single-series responses (SPEC-0033 §4.5.4,
//! <https://json-stat.org/format/>).
//!
//! `value` and `status` are accepted as arrays or sparse `"index": …` objects
//! (`status` also as one string). The flat index is row-major. The body is parsed by
//! `sonic-rs` straight from the byte slice.

use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::macro_intl::error::MacroIntlError;

const P: &str = "eurostat";

/// One observation position of the time dimension.
#[derive(Debug, Clone, PartialEq)]
pub struct JsonStatObs {
    /// Time label, verbatim.
    pub time_period: String,
    /// `None` when the value is `null` or absent (missing).
    pub value: Option<f64>,
    /// Status text (`""` when none).
    pub status: String,
}

/// A decoded single series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JsonStatSeries {
    /// Top-level `label`.
    pub label: Option<String>,
    /// Top-level `updated` (the stamp of §4.4.1).
    pub updated: Option<String>,
    /// `extension.version` (dataflow version).
    pub version: Option<String>,
    /// `(dimension id, code)` of the non-time dimensions, in order.
    pub dimensions: Vec<(String, String)>,
    /// Category label of the `unit` dimension's code, when present.
    pub unit_label: Option<String>,
    /// Code of the `freq` dimension, when present.
    pub freq: Option<String>,
    /// One entry per time position.
    pub observations: Vec<JsonStatObs>,
    /// Annotation `UPDATE_DATA` (metadata only, never `known_at`).
    pub update_data: Option<String>,
    /// Annotation `OBS_PERIOD_OVERALL_LATEST`.
    pub latest_period: Option<String>,
    /// The `DISSEMINATION_DOI_XML` annotation contains `10.2908/{DATASET}`.
    pub doi_confirmed: bool,
}

fn bad(reason: &str) -> MacroIntlError {
    MacroIntlError::parse(P, reason)
}

fn str_of(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| v.as_str()).map(str::to_owned)
}

/// Codes of a dimension ordered by position (`category.index` as object or array).
fn ordered_codes(dim: &Value, size: usize) -> Result<Vec<String>, MacroIntlError> {
    let index = dim
        .get("category")
        .and_then(|c| c.get("index"))
        .ok_or_else(|| bad("dimension without category.index"))?;
    let mut codes = vec![String::new(); size];
    if let Some(arr) = index.as_array() {
        if arr.len() != size {
            return Err(bad("category.index length differs from size"));
        }
        for (i, c) in arr.iter().enumerate() {
            codes[i] = c.as_str().ok_or_else(|| bad("non-string code"))?.to_owned();
        }
    } else if let Some(obj) = index.as_object() {
        if obj.len() != size {
            return Err(bad("category.index length differs from size"));
        }
        for (code, pos) in obj.iter() {
            let pos = pos
                .as_u64()
                .and_then(|p| usize::try_from(p).ok())
                .filter(|p| *p < size)
                .ok_or_else(|| bad("bad category position"))?;
            code.clone_into(&mut codes[pos]);
        }
    } else {
        return Err(bad("category.index is neither array nor object"));
    }
    Ok(codes)
}

fn number(v: &Value) -> Result<Option<f64>, MacroIntlError> {
    if v.is_null() {
        return Ok(None);
    }
    v.as_f64().map(Some).ok_or_else(|| bad("non-numeric value"))
}

/// Decodes one JSON-stat response for `dataset`, checking it against `key`.
pub fn decode_jsonstat(
    body: &[u8],
    dataset: &str,
    key: &[String],
) -> Result<JsonStatSeries, MacroIntlError> {
    let doc: Value = sonic_rs::from_slice(body).map_err(|_| bad("invalid JSON"))?;
    let ids: Vec<&str> = doc
        .get("id")
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad("missing id"))?
        .iter()
        .map(|v| v.as_str().ok_or_else(|| bad("non-string id")))
        .collect::<Result<_, _>>()?;
    let sizes: Vec<usize> = doc
        .get("size")
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad("missing size"))?
        .iter()
        .map(|v| {
            v.as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| bad("bad size"))
        })
        .collect::<Result<_, _>>()?;
    if ids.len() != sizes.len() {
        return Err(bad("id and size lengths differ"));
    }
    let dims = doc
        .get("dimension")
        .ok_or_else(|| bad("missing dimension"))?;
    let time_pos = ids
        .iter()
        .position(|id| *id == "time")
        .ok_or_else(|| bad("no time dimension"))?;

    let mut out = JsonStatSeries {
        label: str_of(doc.get("label")),
        updated: str_of(doc.get("updated")),
        ..JsonStatSeries::default()
    };
    // Single series: every non-time dimension has size 1.
    if ids
        .iter()
        .zip(&sizes)
        .any(|(id, size)| *id != "time" && *size != 1)
    {
        return Err(MacroIntlError::NotASingleSeries);
    }
    let non_time = ids.len() - 1;
    if non_time != key.len() {
        return Err(MacroIntlError::DimensionCount {
            expected: key.len(),
            returned: non_time,
        });
    }
    let mut k = 0;
    for (id, size) in ids.iter().zip(&sizes) {
        if *id == "time" {
            continue;
        }
        let dim = dims
            .get(*id)
            .ok_or_else(|| bad("dimension object missing"))?;
        let code = ordered_codes(dim, *size)?
            .into_iter()
            .next()
            .ok_or_else(|| bad("empty dimension"))?;
        if code != key[k] {
            return Err(MacroIntlError::KeyMismatch {
                position: k + 1,
                requested: key[k].clone(),
                returned: code,
            });
        }
        if *id == "unit" {
            out.unit_label = str_of(
                dim.get("category")
                    .and_then(|c| c.get("label"))
                    .and_then(|l| l.get(code.as_str())),
            );
        }
        if *id == "freq" {
            out.freq = Some(code.clone());
        }
        out.dimensions.push(((*id).to_owned(), code));
        k += 1;
    }

    let time_size = sizes[time_pos];
    let time_dim = dims
        .get("time")
        .ok_or_else(|| bad("time dimension missing"))?;
    let labels = ordered_codes(time_dim, time_size)?;
    // Row-major stride of the time dimension (all other indices are 0).
    let stride: usize = sizes[time_pos + 1..].iter().product();
    let to_time = |flat: usize| -> Option<usize> {
        (stride > 0 && flat.is_multiple_of(stride))
            .then(|| flat / stride)
            .filter(|t| *t < time_size)
    };

    let mut values: Vec<Option<f64>> = vec![None; time_size];
    let value = doc.get("value").ok_or_else(|| bad("missing value"))?;
    if let Some(arr) = value.as_array() {
        for (flat, v) in arr.iter().enumerate() {
            if let Some(t) = to_time(flat) {
                values[t] = number(v)?;
            }
        }
    } else if let Some(obj) = value.as_object() {
        for (idx, v) in obj.iter() {
            let flat: usize = idx.parse().map_err(|_| bad("bad value index"))?;
            let t = to_time(flat).ok_or_else(|| bad("value index out of range"))?;
            values[t] = number(v)?;
        }
    } else {
        return Err(bad("value is neither array nor object"));
    }

    let mut statuses: Vec<String> = vec![String::new(); time_size];
    match doc.get("status") {
        None => {}
        Some(s) if s.is_null() => {}
        Some(s) => {
            if let Some(one) = s.as_str() {
                for st in &mut statuses {
                    one.clone_into(st);
                }
            } else if let Some(arr) = s.as_array() {
                for (flat, v) in arr.iter().enumerate() {
                    if let (Some(t), Some(text)) = (to_time(flat), v.as_str()) {
                        text.clone_into(&mut statuses[t]);
                    }
                }
            } else if let Some(obj) = s.as_object() {
                for (idx, v) in obj.iter() {
                    let flat: usize = idx.parse().map_err(|_| bad("bad status index"))?;
                    if let (Some(t), Some(text)) = (to_time(flat), v.as_str()) {
                        text.clone_into(&mut statuses[t]);
                    }
                }
            } else {
                return Err(bad("status has an unknown shape"));
            }
        }
    }
    out.observations = labels
        .into_iter()
        .zip(values)
        .zip(statuses)
        .map(|((time_period, value), status)| JsonStatObs {
            time_period,
            value,
            status,
        })
        .collect();

    if let Some(ext) = doc.get("extension") {
        out.version = str_of(ext.get("version"));
        if let Some(anns) = ext.get("annotation").and_then(|a| a.as_array()) {
            let doi = format!("10.2908/{dataset}");
            for a in anns.iter() {
                match a.get("type").and_then(|t| t.as_str()) {
                    Some("UPDATE_DATA") => out.update_data = str_of(a.get("date")),
                    Some("OBS_PERIOD_OVERALL_LATEST") => {
                        out.latest_period = str_of(a.get("title"));
                    }
                    Some("DISSEMINATION_DOI_XML") => {
                        out.doi_confirmed = a
                            .get("title")
                            .and_then(|t| t.as_str())
                            .is_some_and(|t| t.contains(&doi));
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    const DOC: &str = r#"{"version":"2.0","class":"dataset","label":"T","updated":"2026-01-01",
      "id":["freq","geo","time"],"size":[1,1,3],
      "dimension":{"freq":{"category":{"index":{"M":0}}},
                   "geo":{"category":{"index":["EA"]}},
                   "time":{"category":{"index":{"2025-01":0,"2025-02":1,"2025-03":2}}}},
      "value":[1.5,null,2.5],"status":{"2":"p"}}"#;

    #[test]
    fn array_values_and_sparse_status() {
        let k = vec!["M".to_owned(), "EA".to_owned()];
        let s = decode_jsonstat(DOC.as_bytes(), "X", &k).unwrap();
        assert_eq!(s.observations.len(), 3);
        assert_eq!(s.observations[1].value, None);
        assert_eq!(s.observations[2].status, "p");
        assert_eq!(s.freq.as_deref(), Some("M"));
        let k = vec!["M".to_owned(), "ea".to_owned()];
        assert!(matches!(
            decode_jsonstat(DOC.as_bytes(), "X", &k),
            Err(MacroIntlError::KeyMismatch { position: 2, .. })
        ));
        let k = vec!["M".to_owned()];
        assert!(matches!(
            decode_jsonstat(DOC.as_bytes(), "X", &k),
            Err(MacroIntlError::DimensionCount { .. })
        ));
    }
}
