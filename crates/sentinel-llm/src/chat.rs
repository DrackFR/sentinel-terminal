//! A minimal chat completion over the OpenAI-compatible `/chat/completions` endpoint,
//! the one wire format Anthropic (`https://api.anthropic.com/v1`, its OpenAI SDK
//! compatibility layer), OpenAI and local OpenAI-compatible servers all accept with a
//! `Bearer` key. It is the first slice of `SPEC-0012` the parity batch W needs: one
//! non-streaming, non-tool completion through the shared [`HttpGateway`] (limiter,
//! breaker, TLS policy). Rule S5: the key travels only in [`Auth::Bearer`] and is never
//! logged; the body carries no secret.

use std::sync::Arc;

use sentinel_providers::http::{Auth, GatewayRequest};
use sentinel_providers::{HttpGateway, ProviderError, SecretString};
use serde::{Deserialize, Serialize};

/// Anthropic's OpenAI-compatible root.
pub const ANTHROPIC_BASE: &str = "https://api.anthropic.com/v1";
/// OpenAI's root.
pub const OPENAI_BASE: &str = "https://api.openai.com/v1";
/// Default Anthropic model.
pub const ANTHROPIC_MODEL: &str = "claude-sonnet-5-5";
/// Default OpenAI model.
pub const OPENAI_MODEL: &str = "gpt-5-mini";
/// Largest answer asked for (tokens).
pub const MAX_OUTPUT_TOKENS: u32 = 4_000;

/// A provider the host can call: its vault id, root URL and model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatProvider {
    /// Vault provider id (`anthropic`, `openai`).
    pub id: &'static str,
    pub base: String,
    pub model: String,
}

impl ChatProvider {
    /// Anthropic (preferred when both keys are present).
    #[must_use]
    pub fn anthropic() -> Self {
        Self {
            id: "anthropic",
            base: ANTHROPIC_BASE.to_owned(),
            model: ANTHROPIC_MODEL.to_owned(),
        }
    }

    /// OpenAI.
    #[must_use]
    pub fn openai() -> Self {
        Self {
            id: "openai",
            base: OPENAI_BASE.to_owned(),
            model: OPENAI_MODEL.to_owned(),
        }
    }
}

/// One completion request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRequest {
    pub system: String,
    pub user: String,
    pub max_tokens: u32,
}

/// One completion answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatAnswer {
    pub text: String,
    pub model: String,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct WireRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    messages: Vec<WireMessage<'a>>,
}

#[derive(Deserialize)]
struct WireChoiceMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct WireChoice {
    message: WireChoiceMessage,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: Option<u32>,
    #[serde(default)]
    completion_tokens: Option<u32>,
}

#[derive(Deserialize)]
struct WireResponse {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    choices: Vec<WireChoice>,
    #[serde(default)]
    usage: Option<WireUsage>,
}

/// Parses a `/chat/completions` answer.
///
/// # Errors
/// [`ProviderError::Parse`]-like `InvalidConfig` when the body is not a completion or has
/// no text.
pub fn parse_answer(body: &[u8], fallback_model: &str) -> Result<ChatAnswer, ProviderError> {
    let wire: WireResponse = serde_json::from_slice(body)
        .map_err(|_| ProviderError::InvalidConfig("chat: not a completion".into()))?;
    let text = wire
        .choices
        .into_iter()
        .find_map(|c| c.message.content)
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| ProviderError::InvalidConfig("chat: empty completion".into()))?;
    Ok(ChatAnswer {
        text,
        model: wire.model.unwrap_or_else(|| fallback_model.to_owned()),
        input_tokens: wire.usage.as_ref().and_then(|u| u.prompt_tokens),
        output_tokens: wire.usage.as_ref().and_then(|u| u.completion_tokens),
    })
}

/// The chat client of one provider.
pub struct ChatClient {
    gateway: Arc<HttpGateway>,
    provider: ChatProvider,
}

impl std::fmt::Debug for ChatClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatClient")
            .field("provider", &self.provider.id)
            .finish_non_exhaustive()
    }
}

impl ChatClient {
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, provider: ChatProvider) -> Self {
        Self { gateway, provider }
    }

    #[must_use]
    pub fn provider(&self) -> &ChatProvider {
        &self.provider
    }

    /// One non-streaming completion (never retried: a POST is not idempotent).
    ///
    /// # Errors
    /// The gateway's errors or a parse error.
    pub async fn complete(
        &self,
        key: SecretString,
        req: &ChatRequest,
    ) -> Result<ChatAnswer, ProviderError> {
        let body = WireRequest {
            model: &self.provider.model,
            max_tokens: req.max_tokens.clamp(1, MAX_OUTPUT_TOKENS),
            messages: vec![
                WireMessage {
                    role: "system",
                    content: &req.system,
                },
                WireMessage {
                    role: "user",
                    content: &req.user,
                },
            ],
        };
        let bytes = serde_json::to_vec(&body)
            .map_err(|_| ProviderError::InvalidConfig("chat: body".into()))?;
        let url = format!(
            "{}/chat/completions",
            self.provider.base.trim_end_matches('/')
        );
        let request = GatewayRequest::new(self.provider.id, &url)?
            .with_auth(Auth::Bearer(key))
            .with_json_body(bytes);
        let raw = self.gateway.post(&request).await?;
        parse_answer(&raw.body, &self.provider.model)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn parses_a_completion_and_refuses_an_empty_one() {
        let a = parse_answer(
            br#"{"model":"m1","choices":[{"message":{"role":"assistant","content":" Hello [1] "}}],"usage":{"prompt_tokens":10,"completion_tokens":3}}"#,
            "fallback",
        )
        .unwrap();
        assert_eq!(a.text, "Hello [1]");
        assert_eq!(a.model, "m1");
        assert_eq!(a.input_tokens, Some(10));
        assert_eq!(a.output_tokens, Some(3));
        assert!(parse_answer(br#"{"choices":[]}"#, "x").is_err());
        assert!(parse_answer(b"<html>", "x").is_err());
        let b = parse_answer(br#"{"choices":[{"message":{"content":"ok"}}]}"#, "fb").unwrap();
        assert_eq!(b.model, "fb");
    }
}
