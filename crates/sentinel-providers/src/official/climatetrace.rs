//! Climate TRACE (`CO2`; PersonalBB `sources/climatetrace.py`): emitting assets with
//! their owners and estimated emissions, owner search and country totals. Keyless beta
//! API under CC BY 4.0 (cite "Climate TRACE"), `https://api.climatetrace.org/v6`.
//! Owners are Global Energy Monitor entity ids (`E100000000084`).

use std::sync::Arc;

use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};
use crate::official::wikimedia::encode_segment;

/// Provider id.
pub const CLIMATE_TRACE: &str = "climate_trace";
/// API root.
pub const CLIMATE_TRACE_API: &str = "https://api.climatetrace.org/v6";
/// The gas summed (CO2 equivalent, 100-year GWP).
pub const GAS: &str = "co2e_100yr";
/// Most asset records read per company.
pub const MAX_ASSETS: usize = 25;

/// One emitting asset.
#[derive(Debug, Clone, PartialEq)]
pub struct CtAsset {
    pub id: i64,
    pub name: Option<String>,
    pub country: Option<String>,
    pub sector: Option<String>,
    pub asset_type: Option<String>,
    /// t CO2e of `year` (all records of the latest year summed).
    pub co2e_t: Option<f64>,
    pub year: Option<i64>,
    /// `(owner id, owner name)`.
    pub owners: Vec<(Option<String>, Option<String>)>,
}

/// A country's totals.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CtCountry {
    pub country: Option<String>,
    pub rank: Option<f64>,
    pub previous_rank: Option<f64>,
    pub co2e_t: Option<f64>,
    pub co2_t: Option<f64>,
    pub ch4_t: Option<f64>,
    pub n2o_t: Option<f64>,
    pub world_co2e_t: Option<f64>,
    pub change_co2e_t: Option<f64>,
    /// `(sector, t CO2e, asset count)`.
    pub sectors: Vec<(String, Option<f64>, Option<f64>)>,
}

/// Undoes UTF-8 read as Latin-1 (`PetrÃ³leo` → `Petróleo`) when that is what happened.
#[must_use]
pub fn fix_text(s: &str) -> String {
    if !s.contains('Ã') && !s.contains('Â') {
        return s.to_owned();
    }
    let bytes: Option<Vec<u8>> = s.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect();
    bytes
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_else(|| s.to_owned())
}

fn ftext(v: Option<&Value>) -> Option<String> {
    text(v).map(|s| fix_text(&s))
}

/// Parses `/assets/{id}`.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_asset(body: &[u8], id: i64) -> Result<CtAsset, ProviderError> {
    let d = doc(body, CLIMATE_TRACE)?;
    let details: Vec<&Value> = d
        .get("EmissionsDetails")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter(|e| e.get("Gas").and_then(|g| g.as_str()) == Some(GAS))
                .filter(|e| num(e.get("EmissionsQuantity")).is_some())
                .collect()
        })
        .unwrap_or_default();
    let (co2e_t, year) = if details.is_empty() {
        let summary = d
            .get("EmissionsSummary")
            .and_then(|v| v.as_array())
            .and_then(|a| {
                a.iter()
                    .find(|e| e.get("Gas").and_then(|g| g.as_str()) == Some(GAS))
                    .and_then(|e| num(e.get("EmissionsQuantity")))
            });
        (summary, None)
    } else {
        let year = details
            .iter()
            .filter_map(|e| num(e.get("Year")))
            .fold(0.0_f64, f64::max);
        let sum = details
            .iter()
            .filter(|e| num(e.get("Year")).unwrap_or(0.0) == year)
            .filter_map(|e| num(e.get("EmissionsQuantity")))
            .sum::<f64>();
        (Some(sum), (year > 0.0).then_some(year as i64))
    };
    let owners = d
        .get("Owners")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|o| (text(o.get("CompanyId")), ftext(o.get("CompanyName"))))
                .collect()
        })
        .unwrap_or_default();
    Ok(CtAsset {
        id: num(d.get("Id")).map_or(id, |x| x as i64),
        name: ftext(d.get("Name")),
        country: text(d.get("Country")),
        sector: text(d.get("Sector")),
        asset_type: text(d.get("AssetType")),
        co2e_t,
        year,
        owners,
    })
}

/// Parses `/search/results/owner/{id}` (asset ids).
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_asset_ids(body: &[u8]) -> Result<Vec<i64>, ProviderError> {
    let d = doc(body, CLIMATE_TRACE)?;
    let list = d
        .as_array()
        .ok_or_else(|| ProviderError::parse(CLIMATE_TRACE, "asset ids are not a list"))?;
    let mut out = Vec::new();
    for v in list.iter() {
        let id = v
            .as_i64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
        if let Some(id) = id.filter(|i| *i > 0) {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    Ok(out)
}

/// Parses `/search?name=` (owner hits only).
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_owner_search(body: &[u8]) -> Result<Vec<(String, Option<String>)>, ProviderError> {
    let d = doc(body, CLIMATE_TRACE)?;
    Ok(d.as_array()
        .map(|a| {
            a.iter()
                .filter(|x| x.get("type").and_then(|t| t.as_str()) == Some("owner"))
                .filter_map(|x| Some((text(x.get("item_id"))?, ftext(x.get("name")))))
                .collect()
        })
        .unwrap_or_default())
}

/// Parses `/country/emissions` and `/assets/emissions` into one [`CtCountry`].
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_country(
    totals: &[u8],
    sectors: Option<&[u8]>,
    iso3: &str,
) -> Result<CtCountry, ProviderError> {
    let d = doc(totals, CLIMATE_TRACE)?;
    let row = d.as_array().and_then(|a| a.iter().next());
    let mut out = CtCountry::default();
    if let Some(r) = row {
        let em = r.get("emissions");
        let g = |o: Option<&Value>, k: &str| num(o.and_then(|o| o.get(k)));
        out.country = text(r.get("country"));
        out.rank = num(r.get("rank"));
        out.previous_rank = num(r.get("previousRank"));
        out.co2e_t = g(em, GAS);
        out.co2_t = g(em, "co2");
        out.ch4_t = g(em, "ch4");
        out.n2o_t = g(em, "n2o");
        out.world_co2e_t = g(r.get("worldEmissions"), GAS);
        out.change_co2e_t = g(r.get("emissionsChange"), GAS);
    }
    if let Some(body) = sectors {
        let s = doc(body, CLIMATE_TRACE)?;
        if let Some(rows) = s.get(iso3).and_then(|v| v.as_array()) {
            out.sectors = rows
                .iter()
                .filter(|r| r.get("Gas").and_then(|g| g.as_str()) == Some(GAS))
                .filter_map(|r| {
                    Some((
                        text(r.get("Sector"))?,
                        num(r.get("Emissions")),
                        num(r.get("AssetCount")),
                    ))
                })
                .collect();
        }
    }
    Ok(out)
}

/// The client.
#[derive(Debug, Clone)]
pub struct ClimateTrace {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl ClimateTrace {
    /// Client over `gateway`; `base` is [`CLIMATE_TRACE_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Vec<u8>, ProviderError> {
        let mut req = GatewayRequest::new(CLIMATE_TRACE, &format!("{}{path}", self.base))?
            .with_idempotent(true);
        for (k, v) in query {
            req = req.with_query(k, v.clone());
        }
        Ok(self.gateway.get(&req).await?.body)
    }

    /// The asset ids of an owner.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn owner_asset_ids(&self, owner: &str) -> Result<Vec<i64>, ProviderError> {
        parse_asset_ids(
            &self
                .get(
                    &format!("/search/results/owner/{}", encode_segment(owner)),
                    &[],
                )
                .await?,
        )
    }

    /// One asset.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn asset(&self, id: i64) -> Result<CtAsset, ProviderError> {
        parse_asset(&self.get(&format!("/assets/{id}"), &[]).await?, id)
    }

    /// Owners whose name matches `name` (candidates only).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn search_owners(
        &self,
        name: &str,
    ) -> Result<Vec<(String, Option<String>)>, ProviderError> {
        parse_owner_search(&self.get("/search", &[("name", name.to_owned())]).await?)
    }

    /// A country's totals over `since..=to` and its sectors in `to`.
    ///
    /// # Errors
    /// Gateway or parse errors (the sector list is optional).
    pub async fn country(
        &self,
        iso3: &str,
        since: i32,
        to: i32,
    ) -> Result<CtCountry, ProviderError> {
        let totals = self
            .get(
                "/country/emissions",
                &[
                    ("countries", iso3.to_owned()),
                    ("since", since.to_string()),
                    ("to", to.to_string()),
                ],
            )
            .await?;
        let sectors = self
            .get(
                "/assets/emissions",
                &[("countries", iso3.to_owned()), ("years", to.to_string())],
            )
            .await
            .ok();
        parse_country(&totals, sectors.as_deref(), iso3)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn assets_sum_the_latest_year_and_fix_names() {
        let a = parse_asset(
            r#"{"Id":7,"Name":"Refinaria SintÃ©tica","Country":"BRA","Sector":"fossil-fuel-operations",
            "EmissionsDetails":[{"Gas":"co2e_100yr","Year":2023,"EmissionsQuantity":5},
            {"Gas":"co2e_100yr","Year":2024,"EmissionsQuantity":7},{"Gas":"co2e_100yr","Year":2024,"EmissionsQuantity":3},
            {"Gas":"ch4","Year":2024,"EmissionsQuantity":99}],
            "Owners":[{"CompanyId":"E1","CompanyName":"A SA"}]}"#
                .as_bytes(),
            7,
        )
        .unwrap();
        assert_eq!(a.co2e_t, Some(10.0));
        assert_eq!(a.year, Some(2024));
        assert_eq!(a.name.as_deref(), Some("Refinaria Sintética"));
        assert_eq!(parse_asset_ids(br#"[1,"2",2,"x"]"#).unwrap(), [1, 2]);
        let s = parse_owner_search(
            br#"[{"type":"owner","item_id":"E9","name":"X"},{"type":"asset","item_id":"5"}]"#,
        )
        .unwrap();
        assert_eq!(s.len(), 1);
    }
}
