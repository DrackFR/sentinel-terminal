//! URL dialects of the three SDMX sources (SPEC-0033 §4.5.2).
//!
//! Paths are built with `reqwest::Url` path segments (percent-encoding is handled
//! there); query parameters go through `GatewayRequest::with_query`. Period filters are
//! year-granular; rows outside the `ObsWindow` are dropped client-side.

use reqwest::Url;

use crate::http::GatewayRequest;
use crate::macro_intl::error::MacroIntlError;
use crate::macro_intl::model::ObsWindow;

/// Eurostat dissemination API root.
pub const EUROSTAT_BASE: &str = "https://ec.europa.eu/eurostat/api/dissemination/";
/// OECD SDMX REST root.
pub const OECD_BASE: &str = "https://sdmx.oecd.org/public/rest/";
/// BIS API v2 root.
pub const BIS_BASE: &str = "https://stats.bis.org/api/v2/";
/// The BIS media type this Spec sends (Decision §4.5.2).
pub const BIS_ACCEPT: &str = "application/vnd.sdmx.data+csv;version=2.0.0";

fn with_segments(
    provider: &'static str,
    base: &str,
    segments: &[&str],
) -> Result<Url, MacroIntlError> {
    let mut url =
        Url::parse(base).map_err(|_| MacroIntlError::parse(provider, "invalid base URL"))?;
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|()| MacroIntlError::parse(provider, "base URL cannot be a base"))?;
        path.pop_if_empty();
        for s in segments {
            path.push(s);
        }
    }
    Ok(url)
}

fn request(provider: &'static str, url: &Url) -> Result<GatewayRequest, MacroIntlError> {
    GatewayRequest::new(provider, url.as_str()).map_err(MacroIntlError::Provider)
}

fn year(d: jiff::civil::Date) -> String {
    format!("{:04}", d.year())
}

/// `GET …/sdmx/2.1/data/{DATASET}/{key}?format=JSON&lang=EN[&startPeriod=YYYY][&endPeriod=YYYY]`.
pub fn eurostat_request(
    dataset: &str,
    key: &str,
    window: ObsWindow,
) -> Result<GatewayRequest, MacroIntlError> {
    let url = with_segments(
        "eurostat",
        EUROSTAT_BASE,
        &["sdmx", "2.1", "data", dataset, key],
    )?;
    let mut req = request("eurostat", &url)?
        .with_query("format", "JSON")
        .with_query("lang", "EN");
    if let Some(s) = window.start {
        req = req.with_query("startPeriod", year(s));
    }
    if let Some(e) = window.end {
        req = req.with_query("endPeriod", year(e));
    }
    Ok(req)
}

/// `GET …/data/{agency},{flow},/{key}?format=csvfile[&startPeriod=YYYY][&endPeriod=YYYY]`.
pub fn oecd_request(
    agency: &str,
    flow: &str,
    key: &str,
    window: ObsWindow,
) -> Result<GatewayRequest, MacroIntlError> {
    let flow_ref = format!("{agency},{flow},");
    let url = with_segments("oecd", OECD_BASE, &["data", &flow_ref, key])?;
    let mut req = request("oecd", &url)?.with_query("format", "csvfile");
    if let Some(s) = window.start {
        req = req.with_query("startPeriod", year(s));
    }
    if let Some(e) = window.end {
        req = req.with_query("endPeriod", year(e));
    }
    Ok(req)
}

/// `GET …/data/dataflow/BIS/{flow}/+/{key}[?c[TIME_PERIOD]=ge:YYYY+le:YYYY]` with the
/// SDMX-CSV 2.0.0 `Accept` header (PF-5(a)). `+` is the latest **stable** version.
pub fn bis_request(
    flow: &str,
    key: &str,
    window: ObsWindow,
) -> Result<GatewayRequest, MacroIntlError> {
    let url = with_segments(
        "bis",
        BIS_BASE,
        &["data", "dataflow", "BIS", flow, "+", key],
    )?;
    let mut req = request("bis", &url)?
        .with_accept(BIS_ACCEPT)
        .map_err(MacroIntlError::Provider)?;
    let filter = match (window.start, window.end) {
        (Some(s), Some(e)) => Some(format!("ge:{}+le:{}", year(s), year(e))),
        (Some(s), None) => Some(format!("ge:{}", year(s))),
        (None, Some(e)) => Some(format!("le:{}", year(e))),
        (None, None) => None,
    };
    if let Some(f) = filter {
        req = req.with_query("c[TIME_PERIOD]", f);
    }
    Ok(req)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn urls_follow_the_dialects() {
        let r = eurostat_request("PRC_HICP_MINR", "M.RCH_A.TOTAL.EA", ObsWindow::ALL).unwrap();
        assert_eq!(
            r.resolved_url().as_str(),
            "https://ec.europa.eu/eurostat/api/dissemination/sdmx/2.1/data/PRC_HICP_MINR/M.RCH_A.TOTAL.EA?format=JSON&lang=EN"
        );
        let r = oecd_request(
            "OECD.SDD.STES",
            "DSD_STES@DF_CLI",
            "USA.M.LI.IX._Z.AA.IX._Z.H",
            ObsWindow::ALL,
        )
        .unwrap();
        assert_eq!(
            r.resolved_url().as_str(),
            "https://sdmx.oecd.org/public/rest/data/OECD.SDD.STES,DSD_STES@DF_CLI,/USA.M.LI.IX._Z.AA.IX._Z.H?format=csvfile"
        );
        let w = ObsWindow {
            start: Some("2020-03-01".parse().unwrap()),
            end: Some("2024-01-01".parse().unwrap()),
        };
        let r = bis_request("WS_CBPOL", "M.US", w).unwrap();
        assert_eq!(r.url.path(), "/api/v2/data/dataflow/BIS/WS_CBPOL/+/M.US");
        assert_eq!(r.accept(), Some(BIS_ACCEPT));
        assert_eq!(
            r.query,
            vec![("c[TIME_PERIOD]".to_owned(), "ge:2020+le:2024".to_owned())]
        );
    }
}
