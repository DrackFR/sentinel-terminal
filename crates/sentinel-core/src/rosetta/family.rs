//! Canonical FIGI family and Canonical FIGI Rule (CFR, SPEC-0025 §4.1.1).

use crate::entity::Figi;
use crate::error::CoreError;

/// Related FIGIs for a single tradable instrument.
///
/// Invariant (CFR): `canonical` is always `composite` when present, otherwise
/// `exchange_level`. `share_class` is never canonical.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FigiFamily {
    pub canonical: Figi,
    pub exchange_level: Option<Figi>,
    pub composite: Option<Figi>,
    pub share_class: Option<Figi>,
}

impl FigiFamily {
    /// Applies the Canonical FIGI Rule (CFR) to an OpenFIGI row:
    /// picks `composite` when present, otherwise the exchange-level `figi`.
    /// Never picks `share_class`.
    #[must_use]
    pub fn from_openfigi(figi: Figi, composite: Option<Figi>, share_class: Option<Figi>) -> Self {
        let canonical = composite.clone().unwrap_or_else(|| figi.clone());
        Self {
            canonical,
            exchange_level: Some(figi),
            composite,
            share_class,
        }
    }

    /// Constructs a family from an already-canonical FIGI when no composite/share-class
    /// metadata is known yet.
    #[must_use]
    pub fn canonical_only(figi: Figi) -> Self {
        Self {
            canonical: figi.clone(),
            exchange_level: Some(figi),
            composite: None,
            share_class: None,
        }
    }

    /// Constructs and validates a family from persisted parts, enforcing CFR.
    pub fn from_parts(
        canonical: Figi,
        exchange_level: Option<Figi>,
        composite: Option<Figi>,
        share_class: Option<Figi>,
    ) -> Result<Self, CoreError> {
        let family = Self {
            canonical,
            exchange_level,
            composite,
            share_class,
        };
        family.validate()?;
        Ok(family)
    }

    /// Validates the CFR invariant: at least one of `composite` or `exchange_level`
    /// is present, and `canonical == composite.or(exchange_level)`.
    pub fn validate(&self) -> Result<(), CoreError> {
        let expected = self
            .composite
            .as_ref()
            .or(self.exchange_level.as_ref())
            .ok_or_else(|| {
                CoreError::identifier(
                    "FigiFamily",
                    "at least one of composite or exchange_level FIGI must be present",
                )
            })?;
        if expected != &self.canonical {
            return Err(CoreError::identifier(
                "FigiFamily",
                "canonical FIGI violates CFR (must equal composite.or(exchange_level))",
            ));
        }
        Ok(())
    }

    /// Non-canonical FIGIs in this family that should alias to `canonical`.
    pub fn alias_figis(&self) -> Vec<&Figi> {
        let mut out = Vec::with_capacity(3);
        for candidate in [
            self.exchange_level.as_ref(),
            self.composite.as_ref(),
            self.share_class.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if candidate != &self.canonical && !out.contains(&candidate) {
                out.push(candidate);
            }
        }
        out
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        self.canonical.as_str().capacity_bytes()
            + self
                .exchange_level
                .as_ref()
                .map_or(0, |f| f.as_str().capacity_bytes())
            + self
                .composite
                .as_ref()
                .map_or(0, |f| f.as_str().capacity_bytes())
            + self
                .share_class
                .as_ref()
                .map_or(0, |f| f.as_str().capacity_bytes())
    }
}

trait StrHeapBytes {
    fn capacity_bytes(&self) -> usize;
}

impl StrHeapBytes for str {
    fn capacity_bytes(&self) -> usize {
        self.len()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn figi(s: &str) -> Figi {
        Figi::parse(s).unwrap()
    }

    #[test]
    fn cfr_picks_composite_when_present_else_exchange_never_share_class() {
        let exch = figi("BBG000B9XRY4");
        let comp = figi("BBG000BLNNH6");
        let share = figi("BBG001S5N8V8");

        let with_comp =
            FigiFamily::from_openfigi(exch.clone(), Some(comp.clone()), Some(share.clone()));
        assert_eq!(with_comp.canonical, comp);
        assert_ne!(with_comp.canonical, share);
        assert!(with_comp.validate().is_ok());
        assert_eq!(with_comp.alias_figis(), vec![&exch, &share]);

        let without_comp = FigiFamily::from_openfigi(exch.clone(), None, Some(share.clone()));
        assert_eq!(without_comp.canonical, exch);
        assert_ne!(without_comp.canonical, share);
        assert!(without_comp.validate().is_ok());
        assert_eq!(without_comp.alias_figis(), vec![&share]);
    }

    #[test]
    fn from_parts_rejects_cfr_violations() {
        let exch = figi("BBG000B9XRY4");
        let comp = figi("BBG000BLNNH6");
        let share = figi("BBG001S5N8V8");

        assert!(FigiFamily::from_parts(exch.clone(), None, None, Some(share.clone())).is_err());
        assert!(FigiFamily::from_parts(
            share.clone(),
            Some(exch.clone()),
            Some(comp.clone()),
            Some(share)
        )
        .is_err());
        assert!(FigiFamily::from_parts(exch.clone(), Some(exch), Some(comp), None).is_err());
    }
}
