//! Per-worker resource ceilings (§4.1).

/// Resource ceilings of one worker (and, as pool maxima, of every job in a pool).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorkerResourceLimits {
    /// Hard memory ceiling of the worker process tree. Default 512 MB (target ~220 MB).
    pub max_ram_mb: u64,
    /// CPU ceiling in percent of the whole machine (1..=100).
    pub max_cpu_percent: u8,
    /// Hard per-job timeout; the worker is killed within +250 ms of the deadline.
    pub execution_timeout_ms: u64,
    /// Persistent warm workers of the pool (1..=3 for the interactive pool).
    pub max_workers: usize,
}

impl Default for WorkerResourceLimits {
    fn default() -> Self {
        Self {
            max_ram_mb: 512,
            max_cpu_percent: 100,
            execution_timeout_ms: 60_000,
            max_workers: 3,
        }
    }
}

impl WorkerResourceLimits {
    /// Clamps a job's requested limits to `maxima` (never above), field by field.
    #[must_use]
    pub fn clamp_to(&self, maxima: &Self) -> Self {
        Self {
            max_ram_mb: self.max_ram_mb.clamp(1, maxima.max_ram_mb.max(1)),
            max_cpu_percent: self
                .max_cpu_percent
                .clamp(1, maxima.max_cpu_percent.clamp(1, 100)),
            execution_timeout_ms: self
                .execution_timeout_ms
                .clamp(1, maxima.execution_timeout_ms.max(1)),
            max_workers: self.max_workers.clamp(1, maxima.max_workers.max(1)),
        }
    }

    /// Validates pool maxima.
    pub(crate) fn validate(&self) -> Result<(), crate::SQuantError> {
        if self.max_ram_mb < 64 {
            return Err(crate::SQuantError::InvalidJobSpec(
                "max_ram_mb must be at least 64".into(),
            ));
        }
        if !(1..=100).contains(&self.max_cpu_percent) {
            return Err(crate::SQuantError::InvalidJobSpec(
                "max_cpu_percent must be within 1..=100".into(),
            ));
        }
        if self.execution_timeout_ms == 0 || self.max_workers == 0 {
            return Err(crate::SQuantError::InvalidJobSpec(
                "execution_timeout_ms and max_workers must be positive".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_never_exceeds_maxima() {
        let maxima = WorkerResourceLimits::default();
        let greedy = WorkerResourceLimits {
            max_ram_mb: 64_000,
            max_cpu_percent: 250,
            execution_timeout_ms: u64::MAX,
            max_workers: 99,
        };
        assert_eq!(greedy.clamp_to(&maxima), maxima);
        let modest = WorkerResourceLimits {
            max_ram_mb: 128,
            max_cpu_percent: 50,
            execution_timeout_ms: 500,
            max_workers: 1,
        };
        assert_eq!(modest.clamp_to(&maxima), modest);
    }
}
