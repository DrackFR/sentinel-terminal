//! `SHP1` wire DTOs of the PersonalBB parity batch W (news signals and AI tools): the
//! Desktop-only `ai.ask` op behind `NASK`, `RPT`, `WATCH` and `IB` (`/ask`). The host
//! builds the context from its own data (Rule S4), calls the configured LLM provider with
//! the owner's key (BYOK) and answers with the text and the context it sent; without a key
//! the answer says so (`configured = false`), it never fails silently.
//!
//! The non-AI boards of the batch (`NSIG`, `ALRT`, `AIOD`, `BRIEF`, `BI`) travel over
//! `market.board` ([`crate::board_wire::BOARDS_W`]). Re-exported by [`crate::shp1`].

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// `ai.ask`.
pub const OP_AI_ASK: &str = "ai.ask";
/// Tools of `ai.ask`: `nask` (copilot), `rpt` (research report), `watch` (filing digest),
/// `ib` (`/ask` in a chat room).
pub const AI_TOOLS: [&str; 4] = ["nask", "rpt", "watch", "ib"];
/// Longest prompt (bytes).
pub const MAX_AI_PROMPT: usize = 4_000;
/// Most subject symbols.
pub const MAX_AI_SYMBOLS: usize = 12;
/// Reason of an answer without a configured provider.
pub const AI_NOT_CONFIGURED: &str = "AI_NOT_CONFIGURED";

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

/// A subject symbol: 1–24 of `A-Z 0-9 . - ^ =`.
#[must_use]
pub fn is_ai_symbol(s: &str) -> bool {
    (1..=24).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b".-^=".contains(&b))
}

/// `ai.ask` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiAskReq {
    /// One of [`AI_TOOLS`].
    pub tool: String,
    /// Securities the question is about (upper case; the first is the subject).
    #[serde(default)]
    pub symbols: Vec<String>,
    /// The owner's question or instruction (may be empty for `rpt` / `watch`).
    #[serde(default)]
    pub prompt: String,
    /// `true`: only build and return the context (no provider call, no spend).
    #[serde(default)]
    pub dry_run: bool,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl AiAskReq {
    /// Checks the tool, symbols and prompt and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !AI_TOOLS.contains(&self.tool.as_str()) {
            return Err(wire_error("ai.ask: unsupported tool"));
        }
        if self.symbols.len() > MAX_AI_SYMBOLS || !self.symbols.iter().all(|s| is_ai_symbol(s)) {
            return Err(wire_error("ai.ask: bad symbols"));
        }
        if self.prompt.len() > MAX_AI_PROMPT
            || self
                .prompt
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Err(wire_error("ai.ask: bad prompt"));
        }
        if matches!(self.tool.as_str(), "nask" | "ib") && self.prompt.trim().is_empty() {
            return Err(wire_error("ai.ask: a question is required"));
        }
        if self.tool == "rpt" && self.symbols.is_empty() {
            return Err(wire_error("ai.ask: a report needs a security"));
        }
        if self.as_of.is_empty() || self.as_of.len() > 64 {
            return Err(wire_error("ai.ask: as_of must be RFC 3339"));
        }
        self.as_of
            .parse::<jiff::Timestamp>()
            .map_err(|_| wire_error("ai.ask: as_of must be RFC 3339"))
    }
}

/// One line of the context the host sent (or would send) to the provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiContextDto {
    /// Numbered reference (`1`, `2`, …) the answer may cite as `[n]`.
    pub n: u32,
    /// Where the line comes from (`news`, `filing`, `quote`, `catalog`, …).
    pub source: String,
    pub text: String,
    /// RFC 3339 instant the fact became known, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_at: Option<String>,
    /// The line comes from a personal-use source.
    #[serde(default)]
    pub personal_use: bool,
}

/// `ai.ask` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiAskResp {
    pub tool: String,
    /// A provider key is in the vault (the answer is AI-written when `text` is set).
    pub configured: bool,
    /// Why there is no AI text ([`AI_NOT_CONFIGURED`], `VAULT_LOCKED`, an upstream code).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Provider id (`anthropic`, `openai`) and model of the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The AI-written answer (empty without one).
    pub text: String,
    /// The context the host built, numbered.
    pub context: Vec<AiContextDto>,
    /// Token usage of the call, when the provider reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u32>,
    /// RFC 3339 instant of the answer.
    pub answered_at: String,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn req(tool: &str, symbols: &[&str], prompt: &str) -> AiAskReq {
        AiAskReq {
            tool: tool.into(),
            symbols: symbols.iter().map(|s| (*s).to_owned()).collect(),
            prompt: prompt.into(),
            dry_run: false,
            as_of: "2026-12-10T18:00:00Z".into(),
        }
    }

    #[test]
    fn ai_ask_validation() {
        assert!(req("nask", &[], "what moved today?").validate().is_ok());
        assert!(req("rpt", &["PETR4"], "").validate().is_ok());
        assert!(req("watch", &["AAPL", "VALE3"], "").validate().is_ok());
        assert!(req("nask", &[], " ").validate().is_err());
        assert!(req("rpt", &[], "").validate().is_err());
        assert!(req("chat", &[], "x").validate().is_err());
        assert!(req("ib", &["petr4"], "x").validate().is_err());
        assert!(req("ib", &[], "a\u{7}b").validate().is_err());
        assert!(req("ib", &[], &"x".repeat(MAX_AI_PROMPT + 1))
            .validate()
            .is_err());
        let mut r = req("nask", &[], "x");
        r.as_of = "yesterday".into();
        assert!(r.validate().is_err());
    }
}
