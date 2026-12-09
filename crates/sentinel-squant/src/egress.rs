//! Per-job network egress policy (§4.8).
//!
//! Defense in depth: (1) the sandbox clears the environment (no proxy variables); (2) the
//! worker bootstrap installs a PEP 578 audit hook (`squant._runtime.sitecustomize`) before any
//! user code, enforcing the frozen `SQUANT_EGRESS_POLICY` value built here; (3) on Linux, under
//! [`NetworkPolicy::Denied`], the bootstrap also moves the worker into a fresh network
//! namespace when unprivileged user namespaces are available.

use serde_json::json;

use crate::SQuantError;

/// Environment variable carrying the frozen policy into the worker.
pub const EGRESS_ENV: &str = "SQUANT_EGRESS_POLICY";

/// Network policy of one job (or notebook kernel).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum NetworkPolicy {
    /// Default: no non-loopback egress at all.
    #[default]
    Denied,
    /// Explicit per-project allowlist (set by the SPEC-0016 project manifest).
    AllowList(Vec<EgressRule>),
}

/// One allowed destination.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EgressRule {
    /// Exact host (DNS name or IP literal) or `*.suffix`; no IP ranges.
    pub host: String,
    /// Destination port.
    pub port: u16,
}

impl EgressRule {
    /// Validates the host pattern: lowercase DNS labels, an IP literal, or `*.` + DNS name.
    pub fn validate(&self) -> Result<(), SQuantError> {
        let host = self.host.as_str();
        let bad = |why: &str| Err(SQuantError::InvalidEgressRule(format!("{host}: {why}")));
        if self.port == 0 {
            return bad("port 0");
        }
        if host.is_empty() || host.len() > 253 {
            return bad("empty or too long");
        }
        if host.parse::<std::net::IpAddr>().is_ok() {
            return Ok(());
        }
        if host.contains('/') {
            return bad("IP ranges are not allowed");
        }
        let name = host.strip_prefix("*.").unwrap_or(host);
        if name.contains('*') {
            return bad("wildcard only allowed as a leading `*.`");
        }
        let label_ok = |l: &str| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if !name.split('.').all(label_ok) {
            return bad("not a lowercase DNS name");
        }
        if host.starts_with("*.") && !name.contains('.') {
            return bad("wildcard suffix must have at least two labels");
        }
        Ok(())
    }
}

impl NetworkPolicy {
    /// Validates every rule.
    pub fn validate(&self) -> Result<(), SQuantError> {
        match self {
            Self::Denied => Ok(()),
            Self::AllowList(rules) => rules.iter().try_for_each(EgressRule::validate),
        }
    }

    /// Frozen JSON value of `SQUANT_EGRESS_POLICY`.
    pub fn to_env_value(&self) -> Result<String, SQuantError> {
        self.validate()?;
        let value = match self {
            Self::Denied => json!({"mode": "denied"}),
            Self::AllowList(rules) => json!({
                "mode": "allowlist",
                "rules": rules
                    .iter()
                    .map(|r| json!({"host": r.host, "port": r.port}))
                    .collect::<Vec<_>>(),
            }),
        };
        Ok(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn rule(host: &str, port: u16) -> EgressRule {
        EgressRule {
            host: host.into(),
            port,
        }
    }

    #[test]
    fn rules_validate() {
        for ok in ["api.example.com", "*.example.com", "127.0.0.1", "::1"] {
            rule(ok, 443).validate().unwrap();
        }
        for bad in ["", "10.0.0.0/8", "*", "*.com", "a.*.com", "Example.com", "-a.com"] {
            assert!(rule(bad, 443).validate().is_err(), "{bad}");
        }
        assert!(rule("a.com", 0).validate().is_err());
    }

    #[test]
    fn env_value_is_frozen_json() {
        assert_eq!(
            NetworkPolicy::Denied.to_env_value().unwrap(),
            r#"{"mode":"denied"}"#
        );
        let p = NetworkPolicy::AllowList(vec![rule("127.0.0.1", 8080)]);
        assert_eq!(
            p.to_env_value().unwrap(),
            r#"{"mode":"allowlist","rules":[{"host":"127.0.0.1","port":8080}]}"#
        );
    }
}
