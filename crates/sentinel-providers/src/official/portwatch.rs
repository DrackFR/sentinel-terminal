//! IMF PortWatch (`MAP`; PersonalBB `krnsx.py` chokepoints and the `MAPS` chokepoint
//! layer): free, keyless ArcGIS feature services under
//! `https://services9.arcgis.com/weJ1QsnbMYJlCHdG/arcgis/rest/services`.
//!
//! * `PortWatch_chokepoints_database`: the 28 maritime chokepoints with their position.
//! * `Daily_Chokepoints_Data`: vessels crossing each chokepoint a day (AIS-derived) by
//!   type. Published about a week behind; a row has a date and no publication time.
//!
//! ArcGIS reports errors inside a 200 answer (`{"error": {...}}`), raised here.

use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};

/// Provider id.
pub const PORTWATCH: &str = "imf_portwatch";
/// Feature services root.
pub const PORTWATCH_BASE: &str =
    "https://services9.arcgis.com/weJ1QsnbMYJlCHdG/arcgis/rest/services";
/// The services' page size.
const PAGE: usize = 1000;
/// Most pages read for one query.
const MAX_PAGES: usize = 6;

/// One chokepoint.
#[derive(Debug, Clone, PartialEq)]
pub struct Chokepoint {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

/// One day of transits through a chokepoint.
#[derive(Debug, Clone, PartialEq)]
pub struct ChokeDay {
    pub id: String,
    pub name: Option<String>,
    pub date: Date,
    pub total: Option<f64>,
    pub container: Option<f64>,
    pub tanker: Option<f64>,
    pub dry_bulk: Option<f64>,
}

/// The `features[].attributes` of a query answer, and whether more pages exist.
///
/// # Errors
/// [`ProviderError::Parse`], or the service's own error.
pub fn parse_features(body: &[u8]) -> Result<(Vec<Value>, bool), ProviderError> {
    let d = doc(body, PORTWATCH)?;
    if let Some(err) = d.get("error") {
        let code = num(err.get("code")).unwrap_or(0.0);
        return Err(ProviderError::parse(
            PORTWATCH,
            if (code - 499.0).abs() < f64::EPSILON {
                "the service requires a token (public access suspended)"
            } else {
                "service error"
            },
        ));
    }
    let list = d
        .get("features")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(PORTWATCH, "no features"))?;
    let more = d
        .get("exceededTransferLimit")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Ok((
        list.iter()
            .filter_map(|f| f.get("attributes").cloned())
            .collect(),
        more,
    ))
}

fn date_of(v: Option<&Value>) -> Option<Date> {
    let v = v?;
    if let Some(s) = v.as_str() {
        return s.get(..10)?.replace('/', "-").parse().ok();
    }
    // esriFieldTypeDate: epoch milliseconds.
    let ms = v.as_f64()?;
    jiff::Timestamp::from_millisecond(ms as i64)
        .ok()
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::UTC).date())
}

/// Parses chokepoint rows.
#[must_use]
pub fn chokepoints(attrs: &[Value]) -> Vec<Chokepoint> {
    attrs
        .iter()
        .filter_map(|a| {
            let lat = num(a.get("lat")).filter(|x| (-90.0..=90.0).contains(x))?;
            let lon = num(a.get("lon")).filter(|x| (-180.0..=180.0).contains(x))?;
            Some(Chokepoint {
                id: text(a.get("portid"))?,
                name: text(a.get("portname"))?,
                lat,
                lon,
            })
        })
        .collect()
}

/// Parses daily rows.
#[must_use]
pub fn days(attrs: &[Value]) -> Vec<ChokeDay> {
    attrs
        .iter()
        .filter_map(|a| {
            Some(ChokeDay {
                id: text(a.get("portid"))?,
                name: text(a.get("portname")),
                date: date_of(a.get("date"))?,
                total: num(a.get("n_total")),
                container: num(a.get("n_container")),
                tanker: num(a.get("n_tanker")),
                dry_bulk: num(a.get("n_dry_bulk")),
            })
        })
        .collect()
}

/// The ArcGIS where clause on the indexed `year` / `month` fields from `since` to `to`.
#[must_use]
pub fn month_filter(since: Date, to: Date) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut y = since.year();
    while y <= to.year() {
        let first = if y == since.year() { since.month() } else { 1 };
        let last = if y == to.year() { to.month() } else { 12 };
        let months: Vec<String> = (first..=last).map(|m| m.to_string()).collect();
        parts.push(format!("(year = {y} AND month IN ({}))", months.join(",")));
        y += 1;
    }
    if parts.is_empty() {
        "1=0".to_owned()
    } else {
        format!("({})", parts.join(" OR "))
    }
}

/// The client.
#[derive(Debug, Clone)]
pub struct PortWatch {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl PortWatch {
    /// Client over `gateway`; `base` is [`PORTWATCH_BASE`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    async fn query(
        &self,
        service: &str,
        params: &[(&str, String)],
    ) -> Result<Vec<Value>, ProviderError> {
        let url = format!("{}/{service}/FeatureServer/0/query", self.base);
        let mut out = Vec::new();
        for page in 0..MAX_PAGES {
            let mut req = GatewayRequest::new(PORTWATCH, &url)?
                .with_query("f", "json")
                .with_query("returnGeometry", "false")
                .with_query("resultOffset", (page * PAGE).to_string())
                .with_query("resultRecordCount", PAGE.to_string())
                .with_idempotent(true);
            for (k, v) in params {
                req = req.with_query(k, v.clone());
            }
            let (rows, more) = parse_features(&self.gateway.get(&req).await?.body)?;
            let n = rows.len();
            out.extend(rows);
            if !more || n < PAGE {
                break;
            }
        }
        Ok(out)
    }

    /// Every chokepoint with its position.
    ///
    /// # Errors
    /// Gateway, parse or service errors.
    pub async fn chokepoints(&self) -> Result<Vec<Chokepoint>, ProviderError> {
        let rows = self
            .query(
                "PortWatch_chokepoints_database",
                &[
                    ("where", "1=1".to_owned()),
                    ("outFields", "portid,portname,lat,lon".to_owned()),
                ],
            )
            .await?;
        Ok(chokepoints(&rows))
    }

    /// Daily transits of every chokepoint from `since` to `to`.
    ///
    /// # Errors
    /// Gateway, parse or service errors.
    pub async fn daily(&self, since: Date, to: Date) -> Result<Vec<ChokeDay>, ProviderError> {
        let rows = self
            .query(
                "Daily_Chokepoints_Data",
                &[
                    ("where", month_filter(since, to)),
                    (
                        "outFields",
                        "date,portid,portname,n_total,n_container,n_tanker,n_dry_bulk".to_owned(),
                    ),
                    ("orderByFields", "date".to_owned()),
                ],
            )
            .await?;
        Ok(days(&rows)
            .into_iter()
            .filter(|d| d.date >= since)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn features_rows_and_filters() {
        let (rows, more) = parse_features(
            br#"{"features":[{"attributes":{"portid":"chokepoint1","portname":"Canal A","lat":30.5,"lon":32.4}},
            {"attributes":{"portid":"x","portname":"Bad","lat":99,"lon":0}}],"exceededTransferLimit":true}"#,
        )
        .unwrap();
        assert!(more);
        let c = chokepoints(&rows);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].lon, 32.4);
        let (rows, _) = parse_features(
            br#"{"features":[{"attributes":{"date":"2026-12-06","portid":"chokepoint1","portname":"Canal A","n_total":49,"n_tanker":17}},
            {"attributes":{"date":1796515200000,"portid":"chokepoint1","n_total":"50"}}]}"#,
        )
        .unwrap();
        let d = days(&rows);
        assert_eq!(d[0].date.to_string(), "2026-12-06");
        assert_eq!(d[1].total, Some(50.0));
        assert!(parse_features(br#"{"error":{"code":499,"message":"Token Required"}}"#).is_err());
        assert_eq!(
            month_filter("2026-11-15".parse().unwrap(), "2027-01-02".parse().unwrap()),
            "((year = 2026 AND month IN (11,12)) OR (year = 2027 AND month IN (1)))"
        );
    }
}
