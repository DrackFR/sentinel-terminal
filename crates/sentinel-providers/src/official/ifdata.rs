//! BCB IF.data (`BANKS`; PersonalBB `sources/ifdata.py`): the central bank's quarterly
//! bank reports, keyless, read from the portal's split JSON files (the Olinda IF.data
//! service answers 500 for its data functions):
//!
//! * index `https://www3.bcb.gov.br/ifdata/rest/relatorios{era}` →
//!   `[{dt: YYYYMM, files: [{f: path}]}]`;
//! * data `https://www3.bcb.gov.br/ifdata/rest/arquivos?nomeArquivo={path}` →
//!   `{values: [{e: entity, v: [{i: storage id, v: amount}]}]}` (BRL).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num};

/// Provider id.
pub const IFDATA: &str = "bcb_ifdata";
/// REST root.
pub const IFDATA_REST: &str = "https://www3.bcb.gov.br/ifdata/rest/";
/// Index eras.
pub const ERAS: [&str; 2] = ["2025a2030", "2000a2024"];
/// The first prudential-conglomerate quarter served.
pub const FIRST_PERIOD: u32 = 202_309;

/// `period → (file name → portal path)` of quarter-ends from [`FIRST_PERIOD`].
pub type IfIndex = BTreeMap<u32, HashMap<String, String>>;
/// `entity → storage id → amount`.
pub type IfValues = HashMap<i64, HashMap<i64, f64>>;

/// Parses an index answer.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_index(body: &[u8]) -> Result<IfIndex, ProviderError> {
    let d = doc(body, IFDATA)?;
    let rows = d
        .as_array()
        .ok_or_else(|| ProviderError::parse(IFDATA, "index is not a list"))?;
    let mut out = IfIndex::new();
    for r in rows {
        let Some(dt) = num(r.get("dt")).map(|x| x as u32) else {
            continue;
        };
        if dt < FIRST_PERIOD || ![3, 6, 9, 12].contains(&(dt % 100)) {
            continue;
        }
        let files = r
            .get("files")
            .and_then(|f| f.as_array())
            .map(|fs| {
                fs.iter()
                    .filter_map(|e| e.get("f").and_then(|f| f.as_str()))
                    .map(|p| (p.rsplit('/').next().unwrap_or(p).to_owned(), p.to_owned()))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        out.insert(dt, files);
    }
    Ok(out)
}

/// Parses one data file, keeping only `entities`.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_values(
    body: &[u8],
    entities: &HashSet<i64>,
    into: &mut IfValues,
) -> Result<(), ProviderError> {
    let d = doc(body, IFDATA)?;
    let values = d
        .get("values")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(IFDATA, "no values"))?;
    for ent in values.iter() {
        let Some(e) = ent.get("e").and_then(|e| e.as_i64()) else {
            continue;
        };
        if !entities.contains(&e) {
            continue;
        }
        let slot = into.entry(e).or_default();
        for cell in ent
            .get("v")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            if let (Some(i), Some(v)) = (cell.get("i").and_then(|i| i.as_i64()), num(cell.get("v")))
            {
                slot.insert(i, v);
            }
        }
    }
    Ok(())
}

/// The client.
#[derive(Debug, Clone)]
pub struct IfData {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl IfData {
    /// Client over `gateway`; `base` is [`IFDATA_REST`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        let mut base = base.to_owned();
        if !base.ends_with('/') {
            base.push('/');
        }
        Self { gateway, base }
    }

    /// The quarter index of both eras (an era that fails is skipped unless both fail).
    ///
    /// # Errors
    /// The last gateway or parse error when no era answers.
    pub async fn index(&self) -> Result<IfIndex, ProviderError> {
        let mut out = IfIndex::new();
        let mut err = None;
        let mut ok = false;
        for era in ERAS {
            let req = GatewayRequest::new(IFDATA, &format!("{}relatorios{era}", self.base))?
                .with_idempotent(true);
            match self
                .gateway
                .get(&req)
                .await
                .and_then(|r| parse_index(&r.body))
            {
                Ok(i) => {
                    ok = true;
                    out.extend(i);
                }
                Err(e) => err = Some(e),
            }
        }
        match (ok, err) {
            (false, Some(e)) => Err(e),
            _ => Ok(out),
        }
    }

    /// The amounts of `entities` in quarter `period` (files `dados{period}_{1,3,5}.json`).
    ///
    /// # Errors
    /// Gateway or parse errors, or `Unsupported` when the index lacks a file.
    pub async fn quarter(
        &self,
        period: u32,
        files: &HashMap<String, String>,
        entities: &HashSet<i64>,
    ) -> Result<IfValues, ProviderError> {
        let mut out = IfValues::new();
        for part in [1, 3, 5] {
            let path = files
                .get(&format!("dados{period}_{part}.json"))
                .ok_or_else(|| ProviderError::Unsupported("IF.data file missing".into()))?;
            let req = GatewayRequest::new(IFDATA, &format!("{}arquivos", self.base))?
                .with_query("nomeArquivo", path.clone())
                .with_idempotent(true);
            parse_values(&self.gateway.get(&req).await?.body, entities, &mut out)?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn index_and_values_parse() {
        let i = parse_index(
            br#"[{"dt":202506,"files":[{"f":"a/b/dados202506_1.json"}]},{"dt":202305,"files":[]},{"dt":202212,"files":[]}]"#,
        )
        .unwrap();
        assert_eq!(i.len(), 1);
        assert_eq!(i[&202_506]["dados202506_1.json"], "a/b/dados202506_1.json");
        let mut v = IfValues::new();
        parse_values(
            br#"{"values":[{"e":7,"v":[{"i":1,"v":2.5},{"i":2,"v":null}]},{"e":8,"v":[{"i":1,"v":1}]}]}"#,
            &HashSet::from([7]),
            &mut v,
        )
        .unwrap();
        assert_eq!(v[&7][&1], 2.5);
        assert!(!v[&7].contains_key(&2));
        assert!(!v.contains_key(&8));
    }
}
