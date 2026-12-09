//! SEC fair-access `User-Agent` policy: `"<AppName> <ContactEmail>"`.
//!
//! SEC blocks undeclared or generic clients, so the connector refuses to start without
//! a descriptive agent naming the application **and** a plausible contact mailbox.
//! The generic header checks (length, control characters, non-ASCII, blank values)
//! are delegated to [`crate::http::validate_user_agent`]; this module adds the
//! SEC-specific identity checks. Error messages never echo the input.

use crate::error::ProviderError;
use crate::http::user_agent_fault;

/// Application names that are templates or generic clients, never a real declaration.
const PLACEHOLDER_APPS: [&str; 14] = [
    "app",
    "appname",
    "application",
    "companyname",
    "samplecompanyname",
    "samplecompany",
    "yourapp",
    "yourappname",
    "yourcompany",
    "useragent",
    "mozilla",
    "curl",
    "pythonrequests",
    "sentinelproviders",
];

/// Mailbox local parts that are obviously template values.
const PLACEHOLDER_LOCALS: [&str; 10] = [
    "youremail",
    "yourname",
    "email",
    "name",
    "user",
    "username",
    "someone",
    "nobody",
    "noreply",
    "contactemail",
];

/// Domains reserved for documentation/testing (RFC 2606 / RFC 6761) or template values.
const PLACEHOLDER_DOMAINS: [&str; 6] = [
    "example.com",
    "example.org",
    "example.net",
    "domain.com",
    "yourdomain.com",
    "samplecompanydomain.com",
];

/// Reserved top-level labels that never route mail.
const RESERVED_TLDS: [&str; 5] = ["example", "invalid", "test", "localhost", "local"];

/// A refused SEC contact: a static, input-free reason (safe to show) and whether it comes
/// from the generic header checks (whose wording already names the "user agent").
struct Fault {
    reason: &'static str,
    generic: bool,
}

fn invalid(reason: &'static str) -> Fault {
    Fault {
        reason,
        generic: false,
    }
}

/// Lower-cased ASCII alphanumerics only (`Sample-Company_Name` -> `samplecompanyname`).
fn squash(s: &str) -> String {
    s.bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| char::from(b.to_ascii_lowercase()))
        .collect()
}

fn is_valid_local(local: &str) -> bool {
    !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+/=?^_`{|}~.-".contains(&b))
}

fn is_valid_domain(domain: &str) -> bool {
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 || domain.len() > 253 {
        return false;
    }
    let label_ok = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let tld_ok = labels
        .last()
        .is_some_and(|t| t.len() >= 2 && t.bytes().all(|b| b.is_ascii_alphabetic()));
    labels.iter().all(label_ok) && tld_ok
}

fn check_email(email: &str) -> Result<(), Fault> {
    let (local, domain) = email
        .split_once('@')
        .filter(|(_, d)| !d.contains('@'))
        .ok_or_else(|| invalid("contact email is malformed"))?;
    if !is_valid_local(local) || !is_valid_domain(domain) {
        return Err(invalid("contact email is malformed"));
    }
    let domain = domain.to_ascii_lowercase();
    let tld = domain.rsplit('.').next().unwrap_or_default();
    if PLACEHOLDER_DOMAINS.contains(&domain.as_str())
        || RESERVED_TLDS.contains(&tld)
        || PLACEHOLDER_LOCALS.contains(&squash(local).as_str())
    {
        return Err(invalid("contact email is a placeholder"));
    }
    Ok(())
}

/// Validates an SEC fair-access `User-Agent` and returns its trimmed form.
///
/// Accepted shape: one or more application tokens plus exactly one contact email,
/// e.g. `"SentinelTerminal research-ops@sentinel-terminal.dev"`. Rejected with
/// [`ProviderError::InvalidConfig`]: empty / whitespace-only / malformed headers
/// (see [`validate_user_agent`]), a missing or malformed contact email, more than one
/// email, a missing application name, template placeholders (`<...>`, `AppName`,
/// `Sample Company Name`, `you@example.com`, ...) and generic client defaults
/// (`Mozilla/5.0`, `curl/8`, `sentinel-providers/0.1`).
pub fn validate_sec_user_agent(ua: &str) -> Result<String, ProviderError> {
    check_sec_user_agent(ua).map_err(|f| {
        ProviderError::InvalidConfig(if f.generic {
            f.reason.to_owned()
        } else {
            format!("SEC EDGAR user agent {}", f.reason)
        })
    })
}

/// Why `ua` is not an acceptable SEC contact, or `None` when it is. The reason is a
/// static, human-readable phrase that never echoes the input, so a UI can show it as is.
/// This is the same rule as [`validate_sec_user_agent`] (it is that function's core).
#[must_use]
pub fn sec_user_agent_rejection(ua: &str) -> Option<&'static str> {
    // The accepted, trimmed copy is a credential: zeroize it on drop (Rule S5).
    check_sec_user_agent(ua)
        .map(zeroize::Zeroizing::new)
        .err()
        .map(|f| f.reason)
}

fn check_sec_user_agent(ua: &str) -> Result<String, Fault> {
    let ua = user_agent_fault(ua).map_err(|reason| Fault {
        reason,
        generic: true,
    })?;
    if ua.contains('<') || ua.contains('>') {
        return Err(invalid("contains a template placeholder"));
    }
    let tokens: Vec<&str> = ua.split(' ').filter(|t| !t.is_empty()).collect();
    let mut emails = tokens.iter().filter(|t| t.contains('@'));
    let email = emails
        .next()
        .ok_or_else(|| invalid("must include a contact email"))?;
    if emails.next().is_some() {
        return Err(invalid("must include exactly one contact email"));
    }
    check_email(email)?;
    let app: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|t| !t.contains('@'))
        .collect();
    if !app
        .iter()
        .any(|t| t.bytes().filter(u8::is_ascii_alphabetic).count() >= 2)
    {
        return Err(invalid("must include an application name"));
    }
    // Generic clients are named by their product token (`curl/8.4` -> `curl`).
    let product = app
        .first()
        .map(|t| squash(t.split('/').next().unwrap_or_default()))
        .unwrap_or_default();
    let whole = squash(&app.concat());
    if PLACEHOLDER_APPS.contains(&whole.as_str()) || PLACEHOLDER_APPS.contains(&product.as_str()) {
        return Err(invalid(
            "application name is a placeholder or generic client",
        ));
    }
    Ok(ua)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn accepts_descriptive_agents() {
        for ok in [
            "SentinelTerminal research-ops@sentinel-terminal.dev",
            "  Sentinel Research Terminal compliance@acme-capital.co.uk ",
            "Acme/2.1 data.team+sec@acme.io",
        ] {
            assert_eq!(validate_sec_user_agent(ok).unwrap(), ok.trim(), "{ok}");
        }
    }

    #[test]
    fn rejects_blank_placeholder_and_contactless_agents() {
        for bad in [
            "",
            "   ",
            "\t",
            "SentinelTerminal",
            "sentinel-providers/0.1.0",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
            "research-ops@sentinel-terminal.dev",
            "SentinelTerminal ops@",
            "SentinelTerminal @sentinel-terminal.dev",
            "SentinelTerminal ops@localhost",
            "SentinelTerminal ops@sentinel",
            "SentinelTerminal ops@example.com",
            "SentinelTerminal ops@corp.example",
            "SentinelTerminal ops@mail.test",
            "SentinelTerminal youremail@gmail.com",
            "SentinelTerminal a@b.io c@d.io",
            "AppName admin@acme.io",
            "Sample Company Name AdminContact@<sample company domain>.com",
            "curl/8.4.0 ops@acme.io",
            "1 ops@acme.io",
            "SentinelTerminal ops@acme.io\r\nX-Evil: 1",
        ] {
            assert!(
                matches!(
                    validate_sec_user_agent(bad),
                    Err(ProviderError::InvalidConfig(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn rejection_reason_matches_the_validator() {
        for (bad, reason) in [
            ("", "user agent is empty"),
            ("SentinelTerminal", "must include a contact email"),
            ("ops@acme.io", "must include an application name"),
            (
                "SentinelTerminal ops@example.com",
                "contact email is a placeholder",
            ),
            ("SentinelTerminal ops@", "contact email is malformed"),
        ] {
            assert_eq!(sec_user_agent_rejection(bad), Some(reason), "{bad:?}");
            assert!(validate_sec_user_agent(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            sec_user_agent_rejection("SentinelTerminal ops@acme.io"),
            None
        );
        let secret = "CanaryApp youremail@gmail.com";
        let reason = sec_user_agent_rejection(secret).unwrap();
        assert!(!reason.contains("Canary") && !reason.contains("gmail"));
    }

    #[test]
    fn errors_never_echo_the_input() {
        let err = validate_sec_user_agent("SecretApp youremail@gmail.com")
            .unwrap_err()
            .to_string();
        assert!(
            !err.contains("SecretApp") && !err.contains("gmail"),
            "{err}"
        );
    }
}
