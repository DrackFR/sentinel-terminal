//! Per-credential limit selection (SPEC-0028 §4.2.7).
//!
//! The limiter of a provider is built from the policy rows whose `credential` matches
//! the current [`CredentialState`] (supplied by the host, X-26), in union with the
//! `provider.toml` `[rate_limit]` window.

use std::time::Duration;

use super::{CredentialKind, LimitRow, LimitUnitName, PolicyRow};
use crate::error::ProviderError;
use crate::rate_limit::{LimitUnit, Window};

/// Credential state of a provider, as supplied by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CredentialState {
    /// No credential.
    None,
    /// A (free) key.
    Key,
    /// A paid plan.
    Paid,
}

impl CredentialState {
    fn kind(self) -> CredentialKind {
        match self {
            Self::None => CredentialKind::None,
            Self::Key => CredentialKind::Key,
            Self::Paid => CredentialKind::Paid,
        }
    }
}

fn unit(name: LimitUnitName) -> LimitUnit {
    match name {
        LimitUnitName::Request => LimitUnit::Request,
        LimitUnitName::Weight => LimitUnit::Weight,
        LimitUnitName::Symbol => LimitUnit::Symbol,
        LimitUnitName::Job => LimitUnit::Job,
    }
}

/// The window of one limit row.
pub fn window(row: &LimitRow) -> Result<Window, ProviderError> {
    if row.max == 0 || row.per_s == 0 || row.burst == 0 {
        return Err(ProviderError::Policy(
            "limit row needs positive max, per_s and burst".into(),
        ));
    }
    Ok(Window {
        max: row.max,
        per: Duration::from_secs(u64::from(row.per_s)),
        burst: row.burst,
        unit: unit(row.unit),
    })
}

/// The windows of the rows matching `state`, in file order.
pub fn windows_for(row: &PolicyRow, state: CredentialState) -> Result<Vec<Window>, ProviderError> {
    row.limits
        .iter()
        .filter(|l| l.credential == state.kind())
        .map(window)
        .collect()
}

/// Largest cost one request may carry in `unit`, when a matching row declares it
/// through its `burst` (e.g. OpenFIGI jobs per request: 10 keyless, 100 keyed).
#[must_use]
pub fn max_cost_per_request(
    row: &PolicyRow,
    state: CredentialState,
    unit: LimitUnitName,
) -> Option<u32> {
    row.limits
        .iter()
        .filter(|l| l.credential == state.kind() && l.unit == unit)
        .map(|l| l.burst)
        .min()
}
