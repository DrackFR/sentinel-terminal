//! Header-driven SDMX-CSV decoder for OECD (SDMX-CSV 1.0) and BIS (SDMX-CSV 2.0)
//! (SPEC-0033 §4.5.3).
//!
//! Column order: structure columns, dimensions in DSD order, `TIME_PERIOD`,
//! `OBS_VALUE`, then attributes. Attributes are read **by name**, never by position.
//! The body is read from the byte slice; it is never copied into a second `String`.

use crate::macro_intl::error::MacroIntlError;
use crate::macro_intl::model::CaptureDiagnostics;
use crate::macro_intl::period::{parse_period, Frequency};
use crate::macro_intl::pit::DraftRow;
use crate::macro_intl::sdmx::status::{sdmx_flags, FlagOutcome};

/// What the caller asked for.
#[derive(Debug, Clone, Copy)]
pub struct CsvRequest<'a> {
    /// Provider id (errors).
    pub provider: &'static str,
    /// Expected structure reference without version, e.g. `OECD.SDD.STES:DSD_STES@DF_CLI`.
    pub expected_structure: &'a str,
    /// `IdentityMismatch` component (`"dataflow"` or `"structure_id"`).
    pub identity_component: &'static str,
    /// Requested key parts.
    pub key: &'a [String],
}

/// Raw `OBS_VALUE` of one observation row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CsvValue {
    /// Empty `OBS_VALUE`.
    Missing,
    /// `NaN` / `inf`.
    NonFinite,
    /// A finite number.
    Num(f64),
}

/// One observation row.
#[derive(Debug, Clone, PartialEq)]
pub struct CsvObs {
    /// `TIME_PERIOD`, verbatim.
    pub time_period: String,
    /// Value.
    pub value: CsvValue,
    /// Flags from `OBS_STATUS`, `OBS_CONF` and `CONF_STATUS`.
    pub flags: FlagOutcome,
}

/// Series-level attributes (first non-empty value wins).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeriesAttrs {
    /// `UNIT_MEASURE`.
    pub unit_measure: Option<String>,
    /// `UNIT_MULT`.
    pub unit_mult: Option<String>,
    /// `DECIMALS`.
    pub decimals: Option<String>,
    /// `TITLE`.
    pub title: Option<String>,
    /// `TITLE_TS`.
    pub title_ts: Option<String>,
    /// `TITLE_GRP`.
    pub title_grp: Option<String>,
    /// `SOURCE_REF`.
    pub source_ref: Option<String>,
    /// `SUPP_INFO_BREAKS`.
    pub supp_info_breaks: Option<String>,
    /// `BREAKS`.
    pub breaks: Option<String>,
    /// `PUBLICATIONS`.
    pub publications: Option<String>,
}

/// The recognized series-level attribute names, in [`SeriesAttrs`] field order.
pub const SERIES_ATTRIBUTES: [&str; 10] = [
    "UNIT_MEASURE",
    "UNIT_MULT",
    "DECIMALS",
    "TITLE",
    "TITLE_TS",
    "TITLE_GRP",
    "SOURCE_REF",
    "SUPP_INFO_BREAKS",
    "BREAKS",
    "PUBLICATIONS",
];

impl SeriesAttrs {
    fn slot(&mut self, i: usize) -> Option<&mut Option<String>> {
        Some(match i {
            0 => &mut self.unit_measure,
            1 => &mut self.unit_mult,
            2 => &mut self.decimals,
            3 => &mut self.title,
            4 => &mut self.title_ts,
            5 => &mut self.title_grp,
            6 => &mut self.source_ref,
            7 => &mut self.supp_info_breaks,
            8 => &mut self.breaks,
            9 => &mut self.publications,
            _ => return None,
        })
    }
}

/// A decoded single series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CsvSeries {
    /// Structure reference with its version, e.g. `BIS:WS_CBPOL(1.0)`.
    pub structure: Option<String>,
    /// `(dimension id, code)` in key order.
    pub dimensions: Vec<(String, String)>,
    /// Observation rows in file order (not chronological).
    pub observations: Vec<CsvObs>,
    /// Series attributes.
    pub attrs: SeriesAttrs,
    /// Attribute-only rows merged into `attrs`.
    pub attribute_rows: u32,
    /// Series attributes that varied across rows (first value kept).
    pub attribute_conflicts: u32,
    /// Some row has a non-empty `CONF_STATUS` other than `F`.
    pub conf_restricted: bool,
}

impl CsvSeries {
    /// Code of the `FREQ` dimension, when the flow has one.
    #[must_use]
    pub fn dimension(&self, id: &str) -> Option<&str> {
        self.dimensions
            .iter()
            .find(|(d, _)| d == id)
            .map(|(_, c)| c.as_str())
    }

    /// Observation rows as draft rows, counting skipped rows (§4.3.2): confidential,
    /// missing (empty value or missing status) and non-finite.
    pub(crate) fn draft_rows(
        &self,
        hint: Option<Frequency>,
        diag: &mut CaptureDiagnostics,
    ) -> Result<Vec<DraftRow>, MacroIntlError> {
        diag.rows_in = u32::try_from(self.observations.len()).unwrap_or(u32::MAX);
        diag.attribute_rows = self.attribute_rows;
        let mut out = Vec::with_capacity(self.observations.len());
        for o in &self.observations {
            let flags = match (&o.flags, o.value) {
                (FlagOutcome::Confidential, _) => {
                    diag.confidential += 1;
                    continue;
                }
                (_, CsvValue::Missing) | (FlagOutcome::Missing, _) => {
                    diag.missing += 1;
                    continue;
                }
                (_, CsvValue::NonFinite) => {
                    diag.nonfinite += 1;
                    continue;
                }
                (FlagOutcome::Keep(f), CsvValue::Num(_)) => f.clone(),
            };
            let CsvValue::Num(value) = o.value else {
                continue;
            };
            let (frequency, date) = parse_period(&o.time_period, hint)?;
            out.push(DraftRow {
                label: o.time_period.clone(),
                frequency,
                date,
                value,
                flags,
            });
        }
        Ok(out)
    }
}

fn text<'a>(provider: &'static str, b: &'a [u8]) -> Result<&'a str, MacroIntlError> {
    std::str::from_utf8(b).map_err(|_| MacroIntlError::parse(provider, "field is not UTF-8"))
}

fn strip_version(s: &str) -> &str {
    match (s.rfind('('), s.ends_with(')')) {
        (Some(i), true) => &s[..i],
        _ => s,
    }
}

/// Decodes one SDMX-CSV body (BOM already stripped by the caller or here).
pub fn decode_sdmx_csv(body: &[u8], req: &CsvRequest<'_>) -> Result<CsvSeries, MacroIntlError> {
    let p = req.provider;
    let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(false)
        .from_reader(body);
    let headers = reader
        .byte_headers()
        .map_err(|_| MacroIntlError::parse(p, "unreadable CSV header"))?
        .clone();
    let names: Vec<&str> = headers
        .iter()
        .map(|h| text(p, h))
        .collect::<Result<_, _>>()?;

    let (struct_idx, action_idx, first_dim) = match names.as_slice() {
        ["DATAFLOW", ..] => (0, None, 1),
        ["STRUCTURE", "STRUCTURE_ID", "ACTION", ..] => (1, Some(2), 3),
        ["STRUCTURE", "STRUCTURE_ID", ..] => (1, None, 2),
        _ => {
            return Err(MacroIntlError::parse(
                p,
                "unknown SDMX-CSV structure columns",
            ))
        }
    };
    let time_idx = names
        .iter()
        .position(|n| *n == "TIME_PERIOD")
        .ok_or_else(|| MacroIntlError::parse(p, "no TIME_PERIOD column"))?;
    let value_idx = time_idx + 1;
    if names.get(value_idx) != Some(&"OBS_VALUE") || time_idx < first_dim {
        return Err(MacroIntlError::parse(
            p,
            "OBS_VALUE must follow TIME_PERIOD",
        ));
    }
    let dim_names = &names[first_dim..time_idx];
    if dim_names.len() != req.key.len() {
        return Err(MacroIntlError::DimensionCount {
            expected: req.key.len(),
            returned: dim_names.len(),
        });
    }
    let attr_pos = |name: &str| {
        names
            .iter()
            .enumerate()
            .skip(value_idx + 1)
            .find(|(_, n)| **n == name)
            .map(|(i, _)| i)
    };
    let obs_status_idx = attr_pos("OBS_STATUS");
    let obs_conf_idx = attr_pos("OBS_CONF");
    let conf_status_idx = attr_pos("CONF_STATUS");
    let series_attr_idx: Vec<(usize, usize)> = SERIES_ATTRIBUTES
        .iter()
        .enumerate()
        .filter_map(|(slot, name)| attr_pos(name).map(|col| (slot, col)))
        .collect();

    let mut out = CsvSeries {
        dimensions: dim_names
            .iter()
            .zip(req.key)
            .map(|(n, k)| ((*n).to_owned(), k.clone()))
            .collect(),
        ..CsvSeries::default()
    };
    let mut first_tuple: Option<Vec<String>> = None;
    let mut record = csv::ByteRecord::new();
    loop {
        match reader.read_byte_record(&mut record) {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) => return Err(MacroIntlError::parse(p, "malformed CSV row")),
        }
        let field = |i: usize| -> Result<&str, MacroIntlError> {
            text(p, record.get(i).unwrap_or_default())
        };
        if let Some(a) = action_idx {
            if !matches!(field(a)?, "" | "I" | "A") {
                return Err(MacroIntlError::parse(p, "unsupported ACTION"));
            }
        }
        let structure = field(struct_idx)?;
        let bare = strip_version(structure);
        if bare != req.expected_structure {
            return Err(MacroIntlError::IdentityMismatch {
                component: req.identity_component,
                requested: req.expected_structure.to_owned(),
                returned: bare.to_owned(),
            });
        }
        if out.structure.is_none() {
            out.structure = Some(structure.to_owned());
        }
        let time = field(time_idx)?;
        let value = field(value_idx)?;
        for (slot, col) in &series_attr_idx {
            let v = field(*col)?;
            if v.is_empty() {
                continue;
            }
            if let Some(dst) = out.attrs.slot(*slot) {
                match dst {
                    None => *dst = Some(v.to_owned()),
                    Some(prev) if prev != v => out.attribute_conflicts += 1,
                    Some(_) => {}
                }
            }
        }
        if time.is_empty() && value.is_empty() {
            // Attribute-only row: an empty dimension value is a wildcard for this row.
            for (k, part) in req.key.iter().enumerate() {
                let v = field(first_dim + k)?;
                if !v.is_empty() && v != part {
                    return Err(MacroIntlError::KeyMismatch {
                        position: k + 1,
                        requested: part.clone(),
                        returned: v.to_owned(),
                    });
                }
            }
            out.attribute_rows += 1;
            continue;
        }
        if time.is_empty() {
            return Err(MacroIntlError::parse(p, "empty TIME_PERIOD with a value"));
        }
        match &first_tuple {
            None => {
                let tuple = (0..req.key.len())
                    .map(|k| field(first_dim + k).map(str::to_owned))
                    .collect::<Result<Vec<_>, _>>()?;
                first_tuple = Some(tuple);
            }
            Some(t) => {
                for (k, prev) in t.iter().enumerate() {
                    if field(first_dim + k)? != prev {
                        return Err(MacroIntlError::NotASingleSeries);
                    }
                }
            }
        }
        let opt =
            |idx: Option<usize>| -> Result<&str, MacroIntlError> { idx.map_or(Ok(""), field) };
        let conf_status = opt(conf_status_idx)?;
        if !conf_status.is_empty() && conf_status != "F" {
            out.conf_restricted = true;
        }
        let flags = sdmx_flags(opt(obs_status_idx)?, opt(obs_conf_idx)?, conf_status);
        let value = if value.is_empty() {
            CsvValue::Missing
        } else {
            match value.parse::<f64>() {
                Ok(v) if v.is_finite() => CsvValue::Num(v),
                Ok(_) => CsvValue::NonFinite,
                Err(_) => return Err(MacroIntlError::parse(p, "non-numeric OBS_VALUE")),
            }
        };
        out.observations.push(CsvObs {
            time_period: time.to_owned(),
            value,
            flags,
        });
    }
    if let Some(t) = &first_tuple {
        for (k, (got, want)) in t.iter().zip(req.key).enumerate() {
            if got != want {
                return Err(MacroIntlError::KeyMismatch {
                    position: k + 1,
                    requested: want.clone(),
                    returned: got.clone(),
                });
            }
        }
    }
    let mut labels: Vec<&str> = out
        .observations
        .iter()
        .map(|o| o.time_period.as_str())
        .collect();
    labels.sort_unstable();
    if labels.windows(2).any(|w| w[0] == w[1]) {
        return Err(MacroIntlError::parse(p, "duplicate TIME_PERIOD"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn key(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn decodes_v2_with_attribute_row_and_quoting() {
        let body = "STRUCTURE,STRUCTURE_ID,ACTION,FREQ,REF_AREA,TIME_PERIOD,OBS_VALUE,TITLE,OBS_STATUS,OBS_CONF\n\
                    dataflow,BIS:WS_X(1.0),I,,,,,\"A, quoted\",,\n\
                    dataflow,BIS:WS_X(1.0),I,M,US,2025-01,1.5,,A,F\n\
                    dataflow,BIS:WS_X(1.0),I,M,US,2025-02,,,,F\n";
        let k = key(&["M", "US"]);
        let req = CsvRequest {
            provider: "bis",
            expected_structure: "BIS:WS_X",
            identity_component: "structure_id",
            key: &k,
        };
        let s = decode_sdmx_csv(body.as_bytes(), &req).unwrap();
        assert_eq!(s.attribute_rows, 1);
        assert_eq!(s.observations.len(), 2);
        assert_eq!(s.attrs.title.as_deref(), Some("A, quoted"));
        assert_eq!(s.observations[1].value, CsvValue::Missing);
        assert_eq!(s.structure.as_deref(), Some("BIS:WS_X(1.0)"));
    }

    #[test]
    fn key_mismatch_and_identity() {
        let body = "DATAFLOW,REF_AREA,FREQ,TIME_PERIOD,OBS_VALUE\nA:F(1.0),USA,M,2025-01,1\n";
        let k = key(&["USA", "Q"]);
        let req = CsvRequest {
            provider: "oecd",
            expected_structure: "A:F",
            identity_component: "dataflow",
            key: &k,
        };
        assert!(matches!(
            decode_sdmx_csv(body.as_bytes(), &req),
            Err(MacroIntlError::KeyMismatch { position: 2, .. })
        ));
        let req = CsvRequest {
            expected_structure: "a:f",
            ..req
        };
        assert!(matches!(
            decode_sdmx_csv(body.as_bytes(), &req),
            Err(MacroIntlError::IdentityMismatch {
                component: "dataflow",
                ..
            })
        ));
    }
}
