//! Portfolio and research (PersonalBB parity batch R): the Desktop-only `portfolio.write`
//! and `portfolio.board` ops.
//!
//! Rule S4: the host owns the user's documents. The ledger lines, custom field
//! definitions and values (with their history), journal notes and allocation sleeves live
//! in the SQLite `user_state` table under the reserved `pf_*` namespaces, written only
//! here; `user.state` refuses those namespaces. The ledger is append-only: a correction is
//! a `REVERSAL` line plus a new line.
//!
//! Rule D3: every line and every value point carries the instant the host recorded it; a
//! board asked `as_of` an instant only sees what was recorded by then. No brokerage
//! connection exists: the user types or imports the lines.

pub mod boards;
pub mod prices;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{
    builtin_udf_fields, parse_ledger_csv, udf_key, JournalDoc, LedgerEntry, LedgerKind,
    PortfolioBoardReq, PortfolioBoardResp, PortfolioWriteReq, PortfolioWriteResp, SleeveDoc,
    UdfFieldDef, UdfHistory, UdfPoint, INVALID_ARGUMENT, JOURNAL_NS, LEDGER_NS, MAX_JOURNAL,
    MAX_LEDGER_ENTRIES, MAX_SLEEVES, MAX_UDF_DEFS, MAX_UDF_HISTORY, MAX_UDF_VALUES, SLEEVES_NS,
    STORAGE, UDF_DEFS_NS, UDF_VALUES_NS,
};
use sentinel_storage::StateStore;

use crate::clock::{rfc3339, HostClock};
use crate::vault::VaultHost;
use prices::{PriceBook, PriceSources};

pub(crate) type OpResult<T> = Result<T, (&'static str, &'static str)>;

fn storage_err<E>(_: E) -> (&'static str, &'static str) {
    (STORAGE, "portfolio storage failed")
}

/// `true` when `at` (RFC 3339) is at or before `as_of`.
#[must_use]
pub fn known(at: &str, as_of: Timestamp) -> bool {
    at.parse::<Timestamp>().is_ok_and(|t| t <= as_of)
}

/// The portfolio service.
pub struct PortfolioService {
    pub(crate) clock: Arc<dyn HostClock>,
    pub(crate) state: StateStore,
    pub(crate) prices: Arc<PriceBook>,
    /// One writer at a time (ids are `max + 1`).
    write_lock: tokio::sync::Mutex<()>,
    seq: AtomicU64,
}

impl std::fmt::Debug for PortfolioService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PortfolioService")
            .field("prices", &self.prices)
            .finish_non_exhaustive()
    }
}

impl PortfolioService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        state: StateStore,
        sources: PriceSources,
        vault: Arc<VaultHost>,
    ) -> Self {
        Self {
            prices: Arc::new(PriceBook::new(Arc::clone(&clock), sources, vault)),
            clock,
            state,
            write_lock: tokio::sync::Mutex::new(()),
            seq: AtomicU64::new(0),
        }
    }

    // ------------------------------------------------------------------ store

    async fn rows<T: serde::de::DeserializeOwned>(&self, ns: &str) -> OpResult<Vec<T>> {
        Ok(self
            .state
            .list_user_state(ns)
            .await
            .map_err(storage_err)?
            .into_iter()
            .filter_map(|(_, json, _)| serde_json::from_str::<T>(&json).ok())
            .collect())
    }

    async fn put<T: serde::Serialize>(&self, ns: &str, key: &str, value: &T) -> OpResult<()> {
        let json = serde_json::to_string(value).map_err(storage_err)?;
        self.state
            .put_user_state(ns, key, &json, self.clock.now())
            .await
            .map_err(storage_err)
    }

    /// Every ledger line, by id.
    pub(crate) async fn ledger(&self) -> OpResult<Vec<LedgerEntry>> {
        let mut v: Vec<LedgerEntry> = self.rows(LEDGER_NS).await?;
        v.sort_by_key(|e| e.id);
        Ok(v)
    }

    /// The ledger lines recorded by `as_of`.
    pub(crate) async fn ledger_at(&self, as_of: Timestamp) -> OpResult<Vec<LedgerEntry>> {
        Ok(self
            .ledger()
            .await?
            .into_iter()
            .filter(|e| known(&e.recorded_at, as_of))
            .collect())
    }

    /// Built-in then user field definitions.
    pub(crate) async fn udf_defs(&self) -> OpResult<Vec<UdfFieldDef>> {
        let mut defs = builtin_udf_fields();
        let mut user: Vec<UdfFieldDef> = self.rows(UDF_DEFS_NS).await?;
        user.retain(|d| !defs.iter().any(|b| b.field == d.field));
        user.sort_by(|a, b| a.field.cmp(&b.field));
        defs.extend(user);
        Ok(defs)
    }

    /// Every stored (ticker, field) history.
    pub(crate) async fn udf_values(&self) -> OpResult<Vec<UdfHistory>> {
        self.rows(UDF_VALUES_NS).await
    }

    /// Journal notes created by `as_of`, newest day first.
    pub(crate) async fn journal_at(&self, as_of: Timestamp) -> OpResult<Vec<JournalDoc>> {
        let mut v: Vec<JournalDoc> = self.rows(JOURNAL_NS).await?;
        v.retain(|d| d.created_at.as_deref().is_some_and(|c| known(c, as_of)));
        v.sort_by(|a, b| b.date.cmp(&a.date).then(b.created_at.cmp(&a.created_at)));
        Ok(v)
    }

    /// Allocation sleeves, by name.
    pub(crate) async fn sleeves(&self) -> OpResult<Vec<SleeveDoc>> {
        let mut v: Vec<SleeveDoc> = self.rows(SLEEVES_NS).await?;
        v.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(v)
    }

    fn new_id(&self, prefix: &str) -> String {
        let n = self.seq.fetch_add(1, Ordering::Relaxed);
        format!("{prefix}-{}-{n}", self.clock.now().as_millisecond())
    }

    // ------------------------------------------------------------------ write

    /// Runs a `portfolio.write` action.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT` (validation, unknown id, a full store) or `STORAGE`.
    pub async fn write(&self, req: PortfolioWriteReq) -> OpResult<PortfolioWriteResp> {
        if req.validate().is_err() {
            return Err((INVALID_ARGUMENT, "invalid portfolio.write request"));
        }
        let _guard = self.write_lock.lock().await;
        let now = rfc3339(self.clock.now());
        match req {
            PortfolioWriteReq::LedgerAdd { entry } => {
                let line = entry
                    .normalize()
                    .map_err(|_| (INVALID_ARGUMENT, "invalid ledger line"))?;
                let ids = self.append(vec![line], &now).await?;
                Ok(PortfolioWriteResp {
                    id: ids.first().map(ToString::to_string),
                    count: 1,
                })
            }
            PortfolioWriteReq::LedgerImport { csv } => {
                let lines =
                    parse_ledger_csv(&csv).map_err(|(_, reason)| (INVALID_ARGUMENT, reason))?;
                let count = u32::try_from(lines.len()).unwrap_or(u32::MAX);
                let ids = self.append(lines, &now).await?;
                Ok(PortfolioWriteResp {
                    id: ids.last().map(ToString::to_string),
                    count,
                })
            }
            PortfolioWriteReq::LedgerReverse { id, note } => {
                let all = self.ledger().await?;
                let orig = all
                    .iter()
                    .find(|e| e.id == id && e.kind != LedgerKind::Reversal)
                    .ok_or((INVALID_ARGUMENT, "no such reversible line"))?;
                if all.iter().any(|e| e.reverses_id == Some(id)) {
                    return Err((INVALID_ARGUMENT, "the line is already reversed"));
                }
                let line = LedgerEntry {
                    id: 0,
                    kind: LedgerKind::Reversal,
                    trade_date: now.get(..10).unwrap_or_default().to_owned(),
                    account: orig.account.clone(),
                    ticker: orig.ticker.clone(),
                    qty: 0.0,
                    price: 0.0,
                    amount: -orig.amount,
                    currency: orig.currency.clone(),
                    note: Some(
                        note.map(|n| n.trim().to_owned())
                            .filter(|n| !n.is_empty())
                            .unwrap_or_else(|| format!("reverses #{id}")),
                    ),
                    reverses_id: Some(id),
                    recorded_at: String::new(),
                };
                let ids = self.append(vec![line], &now).await?;
                Ok(PortfolioWriteResp {
                    id: ids.first().map(ToString::to_string),
                    count: 1,
                })
            }
            PortfolioWriteReq::UdfDefine { def } => {
                if builtin_udf_fields().iter().any(|b| b.field == def.field) {
                    return Err((INVALID_ARGUMENT, "a built-in field cannot be redefined"));
                }
                let user: Vec<UdfFieldDef> = self.rows(UDF_DEFS_NS).await?;
                if !user.iter().any(|d| d.field == def.field) && user.len() >= MAX_UDF_DEFS {
                    return Err((INVALID_ARGUMENT, "too many fields"));
                }
                let def = UdfFieldDef {
                    builtin: false,
                    ..def
                };
                self.put(UDF_DEFS_NS, &def.field, &def).await?;
                Ok(PortfolioWriteResp {
                    id: Some(def.field),
                    count: 1,
                })
            }
            PortfolioWriteReq::UdfUndefine { field } => {
                if builtin_udf_fields().iter().any(|b| b.field == field) {
                    return Err((INVALID_ARGUMENT, "a built-in field cannot be deleted"));
                }
                let gone = self
                    .state
                    .delete_user_state(UDF_DEFS_NS, &field)
                    .await
                    .map_err(storage_err)?;
                Ok(PortfolioWriteResp {
                    id: Some(field),
                    count: u32::from(gone),
                })
            }
            PortfolioWriteReq::UdfSet {
                ticker,
                field,
                value,
            } => {
                let defs = self.udf_defs().await?;
                let def = defs
                    .iter()
                    .find(|d| d.field == field)
                    .ok_or((INVALID_ARGUMENT, "unknown field"))?;
                let value = match value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    Some(v) => Some(def.check_value(v).map_err(|r| (INVALID_ARGUMENT, r))?),
                    None => None,
                };
                let key = udf_key(&ticker, &field);
                let stored = self
                    .state
                    .user_state(UDF_VALUES_NS, &key)
                    .await
                    .map_err(storage_err)?;
                let mut h = match stored {
                    Some(json) => serde_json::from_str::<UdfHistory>(&json).map_err(storage_err)?,
                    None => {
                        let count = self
                            .state
                            .list_user_state(UDF_VALUES_NS)
                            .await
                            .map_err(storage_err)?
                            .len();
                        if count >= MAX_UDF_VALUES {
                            return Err((INVALID_ARGUMENT, "too many custom values"));
                        }
                        UdfHistory {
                            ticker: ticker.clone(),
                            field: field.clone(),
                            history: Vec::new(),
                        }
                    }
                };
                if h.history.last().map(|p| &p.value) == Some(&value)
                    || (h.history.is_empty() && value.is_none())
                {
                    return Ok(PortfolioWriteResp {
                        id: Some(key),
                        count: 0,
                    });
                }
                h.history.push(UdfPoint { value, at: now });
                if h.history.len() > MAX_UDF_HISTORY {
                    let drop = h.history.len() - MAX_UDF_HISTORY;
                    h.history.drain(..drop);
                }
                self.put(UDF_VALUES_NS, &key, &h).await?;
                Ok(PortfolioWriteResp {
                    id: Some(key),
                    count: 1,
                })
            }
            PortfolioWriteReq::JournalPut { doc } => {
                let mut doc = doc
                    .normalized()
                    .map_err(|_| (INVALID_ARGUMENT, "invalid journal note"))?;
                let existing: Vec<JournalDoc> = self.rows(JOURNAL_NS).await?;
                let id = match doc.id.clone() {
                    Some(id) => {
                        let old = existing
                            .iter()
                            .find(|d| d.id.as_deref() == Some(id.as_str()))
                            .ok_or((INVALID_ARGUMENT, "no such note"))?;
                        doc.created_at.clone_from(&old.created_at);
                        id
                    }
                    None => {
                        if existing.len() >= MAX_JOURNAL {
                            return Err((INVALID_ARGUMENT, "the journal is full"));
                        }
                        doc.created_at = Some(now.clone());
                        self.new_id("j")
                    }
                };
                doc.id = Some(id.clone());
                doc.updated_at = Some(now);
                self.put(JOURNAL_NS, &id, &doc).await?;
                Ok(PortfolioWriteResp {
                    id: Some(id),
                    count: 1,
                })
            }
            PortfolioWriteReq::SleevePut { doc } => {
                let mut doc = doc
                    .normalized()
                    .map_err(|_| (INVALID_ARGUMENT, "invalid sleeve"))?;
                let existing = self.sleeves().await?;
                let id = match doc.id.clone() {
                    Some(id) => {
                        if !existing
                            .iter()
                            .any(|d| d.id.as_deref() == Some(id.as_str()))
                        {
                            return Err((INVALID_ARGUMENT, "no such sleeve"));
                        }
                        id
                    }
                    None => {
                        if existing.len() >= MAX_SLEEVES {
                            return Err((INVALID_ARGUMENT, "too many sleeves"));
                        }
                        self.new_id("s")
                    }
                };
                doc.id = Some(id.clone());
                self.put(SLEEVES_NS, &id, &doc).await?;
                Ok(PortfolioWriteResp {
                    id: Some(id),
                    count: 1,
                })
            }
            PortfolioWriteReq::JournalDelete { id } => {
                let gone = self
                    .state
                    .delete_user_state(JOURNAL_NS, &id)
                    .await
                    .map_err(storage_err)?;
                Ok(PortfolioWriteResp {
                    id: Some(id),
                    count: u32::from(gone),
                })
            }
            PortfolioWriteReq::SleeveDelete { id } => {
                let gone = self
                    .state
                    .delete_user_state(SLEEVES_NS, &id)
                    .await
                    .map_err(storage_err)?;
                Ok(PortfolioWriteResp {
                    id: Some(id),
                    count: u32::from(gone),
                })
            }
        }
    }

    /// Appends lines with consecutive ids (all or nothing for the caller: the count check
    /// runs before the first write).
    async fn append(&self, lines: Vec<LedgerEntry>, now: &str) -> OpResult<Vec<u64>> {
        let all = self.ledger().await?;
        if all.len() + lines.len() > MAX_LEDGER_ENTRIES {
            return Err((INVALID_ARGUMENT, "the ledger is full"));
        }
        let first = all.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let mut ids = Vec::with_capacity(lines.len());
        for (next, mut line) in (first..).zip(lines) {
            line.id = next;
            line.recorded_at = now.to_owned();
            self.put(LEDGER_NS, &format!("{next:012}"), &line).await?;
            ids.push(next);
        }
        Ok(ids)
    }

    // ------------------------------------------------------------------ board

    /// Answers `portfolio.board`.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT` for a bad request, `STORAGE` when the documents cannot be read.
    pub async fn board(self: &Arc<Self>, req: PortfolioBoardReq) -> OpResult<PortfolioBoardResp> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported board, key, params or as_of"))?;
        let resp = boards::answer(self, &req, as_of).await?;
        resp.validate()
            .map_err(|_| (STORAGE, "the board could not be shaped"))?;
        Ok(resp)
    }
}
