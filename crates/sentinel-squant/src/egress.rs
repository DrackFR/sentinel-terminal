//! Per-job network egress policy (§4.8).
//!
//! Defense in depth: (1) the sandbox clears the environment (no proxy variables); (2) the
//! worker bootstrap installs a PEP 578 audit hook (`squant._runtime.sitecustomize`) before any
//! user code, enforcing the frozen `SQUANT_EGRESS_POLICY` value built here, the
//! [`HookProfile`] process-creation rules and the protected-path rules (A2-r1); (3) on Linux,
//! under [`NetworkPolicy::Denied`], the bootstrap also moves the worker into a fresh network
//! namespace when unprivileged user namespaces are available.
//!
//! Hard deny (owner decision #45, Kalshi data is never stored): `kalshi.com` and
//! `*.kalshi.com` are refused by [`validate_rule`] and denied by the hook even when a rule
//! matches them.

use serde_json::json;

use crate::SQuantError;

/// Environment variable carrying the frozen policy into the worker.
pub const EGRESS_ENV: &str = "SQUANT_EGRESS_POLICY";
/// Environment variable naming the audit-hook profile.
pub const HOOK_PROFILE_ENV: &str = "SQUANT_HOOK_PROFILE";
/// Registrable domain that is always denied, whatever the policy (owner decision #45).
pub const HARD_DENIED_DOMAIN: &str = "kalshi.com";

/// Which audit-hook profile the sandbox bootstrap installs (`SQUANT_HOOK_PROFILE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HookProfile {
    /// Pool workers: egress rules + protected paths (A1 behaviour).
    #[default]
    Worker,
    /// Notebook server: loopback-only sockets and every process-creation event denied.
    Server,
    /// Notebook kernels: egress rules; process creation denied unless the project opts in.
    Kernel {
        /// Per-project opt-in (owned by SPEC-0016).
        allow_subprocess: bool,
    },
}

impl HookProfile {
    /// Frozen value of `SQUANT_HOOK_PROFILE`.
    #[must_use]
    pub const fn env_value(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::Server => "server",
            Self::Kernel {
                allow_subprocess: false,
            } => "kernel",
            Self::Kernel {
                allow_subprocess: true,
            } => "kernel+subprocess",
        }
    }
}

/// Whether `host` is the hard-denied domain or one of its subdomains.
#[must_use]
pub fn is_hard_denied(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.strip_prefix("*.").unwrap_or(&host);
    host == HARD_DENIED_DOMAIN || host.ends_with(&format!(".{HARD_DENIED_DOMAIN}"))
}

/// Validates one egress rule (shape and hard denies); used by project-manifest validation.
pub fn validate_rule(rule: &EgressRule) -> Result<(), SQuantError> {
    rule.validate()
}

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
        if is_hard_denied(host) {
            return bad("hard-denied host (Kalshi data is never stored)");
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
        for bad in [
            "",
            "10.0.0.0/8",
            "*",
            "*.com",
            "a.*.com",
            "Example.com",
            "-a.com",
        ] {
            assert!(rule(bad, 443).validate().is_err(), "{bad}");
        }
        assert!(rule("a.com", 0).validate().is_err());
    }

    #[test]
    fn kalshi_is_always_rejected() {
        for host in [
            "kalshi.com",
            "api.elections.kalshi.com",
            "*.kalshi.com",
            "KALSHI.COM.",
        ] {
            assert!(validate_rule(&rule(host, 443)).is_err(), "{host}");
        }
        assert!(validate_rule(&rule("notkalshi.com", 443)).is_ok());
        assert!(NetworkPolicy::AllowList(vec![rule("*.kalshi.com", 443)])
            .to_env_value()
            .is_err());
    }

    #[test]
    fn hook_profiles_have_frozen_names() {
        assert_eq!(HookProfile::default().env_value(), "worker");
        assert_eq!(HookProfile::Server.env_value(), "server");
        assert_eq!(
            HookProfile::Kernel {
                allow_subprocess: true
            }
            .env_value(),
            "kernel+subprocess"
        );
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
