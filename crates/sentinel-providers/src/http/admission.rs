//! Download admission caps (SPEC-0028 §4.2.4).
//!
//! At most [`ADMISSION_GLOBAL`] requests in flight in total and [`ADMISSION_PER_HOST`]
//! per host, each enforced by a `tokio::sync::Semaphore`. Admission happens after the
//! limiter slot and before the transport call; the permits drop once the buffered
//! response body has been read. A caller that cannot get both permits within
//! [`ADMISSION_WAIT`] receives `Saturated`, which the breaker never counts.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use crate::error::ProviderError;

/// In-flight requests in total.
pub const ADMISSION_GLOBAL: usize = 24;
/// In-flight requests per host.
pub const ADMISSION_PER_HOST: usize = 6;
/// Longest wait for both permits.
pub const ADMISSION_WAIT: Duration = Duration::from_secs(20);

/// Admission controller. The process-wide instance is [`Admission::shared`].
#[derive(Debug)]
pub struct Admission {
    global: Arc<Semaphore>,
    per_host: Mutex<HashMap<String, Arc<Semaphore>>>,
    global_cap: usize,
    per_host_cap: usize,
    wait: Duration,
}

/// Both permits of one admitted request; dropping it frees them.
#[derive(Debug)]
pub struct AdmissionPermit {
    _host: OwnedSemaphorePermit,
    _global: OwnedSemaphorePermit,
}

impl Default for Admission {
    fn default() -> Self {
        Self::with_caps(ADMISSION_GLOBAL, ADMISSION_PER_HOST, ADMISSION_WAIT)
    }
}

impl Admission {
    /// Controller with the spec caps.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Controller with custom caps (tests, benches).
    #[must_use]
    pub fn with_caps(global: usize, per_host: usize, wait: Duration) -> Self {
        Self {
            global: Arc::new(Semaphore::new(global)),
            per_host: Mutex::new(HashMap::new()),
            global_cap: global,
            per_host_cap: per_host,
            wait,
        }
    }

    /// The process-wide controller every gateway uses by default.
    #[must_use]
    pub fn shared() -> Arc<Self> {
        static SHARED: OnceLock<Arc<Admission>> = OnceLock::new();
        Arc::clone(SHARED.get_or_init(|| Arc::new(Self::new())))
    }

    fn host_semaphore(&self, host: &str) -> Arc<Semaphore> {
        let mut map = self.per_host.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            map.entry(host.to_owned())
                .or_insert_with(|| Arc::new(Semaphore::new(self.per_host_cap))),
        )
    }

    /// Waits up to the admission wait for a per-host and a global permit (per-host
    /// first, so a request queued behind a busy host never holds a global slot).
    pub async fn admit(&self, host: &str) -> Result<AdmissionPermit, ProviderError> {
        let started = Instant::now();
        let deadline = started + self.wait;
        let host_sem = self.host_semaphore(host);
        let global = Arc::clone(&self.global);
        let both = async move {
            let h = host_sem.acquire_owned().await;
            let g = global.acquire_owned().await;
            (h, g)
        };
        match tokio::time::timeout_at(deadline, both).await {
            Ok((Ok(h), Ok(g))) => Ok(AdmissionPermit {
                _host: h,
                _global: g,
            }),
            Ok(_) | Err(_) => Err(ProviderError::Saturated {
                host: host.to_owned(),
                waited: Instant::now().saturating_duration_since(started),
            }),
        }
    }

    /// Requests currently admitted (all hosts).
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.global_cap
            .saturating_sub(self.global.available_permits())
    }

    /// Requests currently admitted towards `host`.
    #[must_use]
    pub fn in_flight_for(&self, host: &str) -> usize {
        self.per_host_cap
            .saturating_sub(self.host_semaphore(host).available_permits())
    }
}
