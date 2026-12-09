//! Host-service reverse calls (§4.7).
//!
//! Python `squant._runtime.host.call(service, method, payload, inputs)` is multiplexed on the
//! worker's control channel. Each call carries the job's 256-bit capability nonce; calls with
//! a stale or foreign nonce are rejected and logged (nonce redacted). Services absent from the
//! job's `JobSpec::host_services` are denied (`PermissionError` in Python). Host services are
//! the ONLY path to credentialed resources: secrets stay in the host.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use sentinel_core::AnalyticalBatch;

use crate::jobs::JobId;
use crate::shm_bridge::random_hex;
use crate::SQuantError;

/// Context of one host call.
#[derive(Debug, Clone)]
pub struct HostCallContext {
    /// Calling job.
    pub job_id: JobId,
    /// Project of the job, if any.
    pub project_id: Option<String>,
    /// The job's knowledge ceiling (Rule D3).
    pub as_of_ceiling: jiff::Timestamp,
}

/// Reply of a host service.
#[derive(Debug, Default)]
pub struct HostCallReply {
    /// Control JSON (<= 1 MiB, no analytical arrays).
    pub payload: Vec<u8>,
    /// Arrow outputs, returned through shared memory.
    pub outputs: Vec<AnalyticalBatch>,
}

/// Boxed future returned by [`HostService::call`].
pub type HostFuture = Pin<Box<dyn Future<Output = Result<HostCallReply, SQuantError>> + Send>>;

/// A host-side service callable from worker code.
pub trait HostService: Send + Sync + 'static {
    /// Stable service name: `^[a-z][a-z0-9_.]{0,31}$` (e.g. `query`, `catalog`, `llm`).
    fn name(&self) -> &'static str;
    /// Handles one call.
    fn call(
        &self,
        ctx: HostCallContext,
        method: &str,
        payload: Vec<u8>,
        inputs: Vec<AnalyticalBatch>,
    ) -> HostFuture;
}

/// Validates a host-service name.
#[must_use]
pub fn valid_service_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'.'))
}

/// Registry of host services of one pool.
#[derive(Default)]
pub(crate) struct ServiceRegistry {
    services: RwLock<BTreeMap<&'static str, Arc<dyn HostService>>>,
}

impl std::fmt::Debug for ServiceRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self
            .services
            .read()
            .map(|s| s.keys().copied().collect())
            .unwrap_or_default();
        f.debug_struct("ServiceRegistry")
            .field("services", &names)
            .finish()
    }
}

impl ServiceRegistry {
    pub(crate) fn register(&self, service: Arc<dyn HostService>) -> Result<(), SQuantError> {
        let name = service.name();
        if !valid_service_name(name) {
            return Err(SQuantError::InvalidIdentifier(name.to_owned()));
        }
        let mut services = self
            .services
            .write()
            .map_err(|_| SQuantError::Protocol("service registry poisoned".into()))?;
        if services.contains_key(name) {
            return Err(SQuantError::HostServiceAlreadyRegistered(name.to_owned()));
        }
        services.insert(name, service);
        Ok(())
    }

    pub(crate) fn get(&self, name: &str) -> Option<Arc<dyn HostService>> {
        self.services.read().ok()?.get(name).cloned()
    }
}

/// 256-bit capability nonce bound to one job.
#[derive(Clone)]
pub(crate) struct CapabilityNonce(String);

impl std::fmt::Debug for CapabilityNonce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl CapabilityNonce {
    pub(crate) fn generate() -> Result<Self, SQuantError> {
        random_hex::<32>().map(Self)
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    /// Constant-time comparison.
    pub(crate) fn matches(&self, candidate: &str) -> bool {
        let (a, b) = (self.0.as_bytes(), candidate.as_bytes());
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    struct Named(&'static str);
    impl HostService for Named {
        fn name(&self) -> &'static str {
            self.0
        }
        fn call(
            &self,
            _: HostCallContext,
            _: &str,
            _: Vec<u8>,
            _: Vec<AnalyticalBatch>,
        ) -> HostFuture {
            Box::pin(async { Ok(HostCallReply::default()) })
        }
    }

    #[test]
    fn registry_rejects_duplicates_and_bad_names() {
        let reg = ServiceRegistry::default();
        reg.register(Arc::new(Named("query"))).unwrap();
        assert!(matches!(
            reg.register(Arc::new(Named("query"))),
            Err(SQuantError::HostServiceAlreadyRegistered(_))
        ));
        assert!(reg.register(Arc::new(Named("Bad"))).is_err());
        assert!(reg.get("query").is_some());
        assert!(reg.get("llm").is_none());
    }

    #[test]
    fn nonce_is_256_bit_redacted_and_compared() {
        let n = CapabilityNonce::generate().unwrap();
        assert_eq!(n.expose().len(), 64);
        assert!(n.matches(n.expose()));
        assert!(!n.matches(&"0".repeat(64)));
        assert!(!n.matches("short"));
        assert_eq!(format!("{n:?}"), "[REDACTED]");
        assert_ne!(n.expose(), CapabilityNonce::generate().unwrap().expose());
    }
}
