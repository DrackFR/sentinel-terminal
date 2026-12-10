//! `ai.ask`: the AI tools of the batch (PersonalBB `ai.ts` ASK, `aireport.ts` RPT,
//! `aiwatch.ts` WATCH, `ib.ts` `/ask`). The host builds a numbered context from its own
//! data — the `AIOD` template sentences, the security's stories, the news backlog, the
//! `ALRT` filings — and sends it, with the owner's question, to the first LLM provider
//! whose key is in the vault (`anthropic`, then `openai`; BYOK, billed to the owner).
//! Without a key the answer is `configured = false` / [`AI_NOT_CONFIGURED`] and still
//! carries the context, so the panel shows what would be sent. `dry_run` never calls the
//! provider. Rule S5: the key is read here per call and never logged or returned.
//!
//! Only public market data and the owner's own question are sent; no portfolio, vault or
//! user-state content.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{
    AiAskReq, AiAskResp, AiContextDto, AI_NOT_CONFIGURED, INVALID_ARGUMENT, INVALID_CREDENTIAL,
    STORAGE, VAULT_LOCKED,
};
use sentinel_core::ProviderId;
use sentinel_llm::chat::{ChatClient, ChatProvider, ChatRequest};
use sentinel_providers::{ProviderError, SecretString};

use super::signals::Story;
use super::{plain, ResearchService};
use crate::clock::rfc3339;
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::ingest::source::provider_error_code;

const BASE: &str = "You are the research assistant inside Sentinel, the owner's personal financial terminal. Answer only from the numbered context lines below and cite them as [n]. When the context does not hold the answer, say so plainly. Never give a buy or sell recommendation. Be concise and factual.";
const RPT: &str = "Write a research report on the security in markdown with exactly these sections: ## Fundamentals, ## Valuation, ## News, ## Market, ## Risks, ## Bull case, ## Bear case, ## Summary. Each section reads only its side of the context; the bull and bear cases argue from the sections; the summary closes without a recommendation.";
const WATCH: &str = "Digest the new filings below for the owner's inbox: one bullet per filing (ticker, form, why it matters), material facts and 8-K/6-K first, then one line on what to read first.";
const IB: &str = "Answer in a chat room: at most five sentences.";

/// The numbered context under construction.
#[derive(Default)]
struct Ctx(Vec<AiContextDto>);

impl Ctx {
    fn push(
        &mut self,
        source: &str,
        text: String,
        known_at: Option<Timestamp>,
        personal_use: bool,
    ) {
        if text.trim().is_empty() || self.0.len() >= 120 {
            return;
        }
        let n = u32::try_from(self.0.len() + 1).unwrap_or(u32::MAX);
        self.0.push(AiContextDto {
            n,
            source: source.to_owned(),
            text,
            known_at: known_at.map(rfc3339),
            personal_use,
        });
    }

    fn stories(&mut self, label: &str, s: &[Story], max: usize) {
        let mut v: Vec<&Story> = s.iter().collect();
        v.sort_by_key(|s| std::cmp::Reverse(s.published));
        for s in v.into_iter().take(max) {
            let tick = s
                .tickers
                .first()
                .map(|t| format!("{t}: "))
                .unwrap_or_default();
            self.push(
                label,
                format!(
                    "{tick}{} ({}, {})",
                    s.title,
                    s.source,
                    s.published.strftime("%Y-%m-%d %H:%M UTC")
                ),
                Some(s.published),
                s.personal_use,
            );
        }
    }

    fn text(&self) -> String {
        self.0
            .iter()
            .map(|c| format!("[{}] ({}) {}", c.n, c.source, c.text))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl ResearchService {
    /// The first provider with a key, or the reason there is none.
    async fn llm_key(&self) -> Result<(ChatProvider, SecretString), &'static str> {
        let mut locked = false;
        for p in [ChatProvider::anthropic(), ChatProvider::openai()] {
            let pid = ProviderId::new(p.id).map_err(|_| STORAGE)?;
            match self.vault.get_secret_internal(&pid, API_KEY).await {
                Ok(Some(k)) if !k.expose_secret().trim().is_empty() => {
                    let key = SecretString::new(k.expose_secret().trim());
                    return Ok((p, key));
                }
                Ok(_) => {}
                Err(HostError::VaultLocked) => locked = true,
                Err(_) => return Err(STORAGE),
            }
        }
        Err(if locked {
            VAULT_LOCKED
        } else {
            AI_NOT_CONFIGURED
        })
    }

    async fn build_context(self: &Arc<Self>, req: &AiAskReq, as_of: Timestamp) -> Ctx {
        let mut ctx = Ctx::default();
        let symbols: Vec<String> = req.symbols.iter().map(|s| plain(s)).collect();
        match req.tool.as_str() {
            "rpt" => {
                let t = &symbols[0];
                let (input, _, known) = self.aiod_input(t, as_of).await;
                for (section, text, _) in super::aiod::sentences(&input) {
                    ctx.push(&format!("market:{section}"), text, known, true);
                }
                if let Some(a) = &input.analyst {
                    if let (Some(lo), Some(hi)) = (a.target_low, a.target_high) {
                        ctx.push(
                            "valuation",
                            format!("{t} analyst target range {lo:.2}–{hi:.2}"),
                            known,
                            true,
                        );
                    }
                }
                let (stories, _) = self.ticker_news(t, as_of).await;
                ctx.stories("news", &stories, 15);
                #[cfg(sentinel_has_global)]
                {
                    let (alerts, _) = self.alerts(std::slice::from_ref(t), "ALL", 90, as_of).await;
                    for a in alerts.iter().take(15) {
                        ctx.push(
                            "filing",
                            format!(
                                "{} {} {} ({}): {}",
                                a.ticker, a.date, a.kind, a.source, a.subject
                            ),
                            Some(a.known_at),
                            false,
                        );
                    }
                }
            }
            "watch" => {
                #[cfg(sentinel_has_global)]
                {
                    let (alerts, lines) = self.alerts(&symbols, "ALL", 7, as_of).await;
                    for a in alerts.iter().take(40) {
                        let high = if a.high { " [HIGH]" } else { "" };
                        ctx.push(
                            "filing",
                            format!(
                                "{} {} {}{high} ({}): {}",
                                a.ticker, a.date, a.kind, a.source, a.subject
                            ),
                            Some(a.known_at),
                            false,
                        );
                    }
                    if alerts.is_empty() {
                        ctx.push(
                            "status",
                            format!("No new filings in 7 days ({})", lines.join("; ")),
                            None,
                            false,
                        );
                    }
                }
            }
            _ => {
                for t in symbols.iter().take(3) {
                    let (input, _, known) = self.aiod_input(t, as_of).await;
                    for (section, text, _) in super::aiod::sentences(&input) {
                        ctx.push(&format!("market:{section}"), text, known, true);
                    }
                    let (stories, _) = self.ticker_news(t, as_of).await;
                    ctx.stories("news", &stories, 6);
                }
                let (backlog, _) = self.backlog(as_of).await;
                ctx.stories("headline", &backlog, 12);
            }
        }
        ctx
    }

    /// Answers `ai.ask`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn ask(
        self: &Arc<Self>,
        req: AiAskReq,
    ) -> Result<AiAskResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad tool, symbols, prompt or as_of"))?;
        let ctx = self.build_context(&req, as_of).await;
        let mut resp = AiAskResp {
            tool: req.tool.clone(),
            configured: false,
            reason: None,
            provider: None,
            model: None,
            text: String::new(),
            context: Vec::new(),
            input_tokens: None,
            output_tokens: None,
            answered_at: rfc3339(self.clock.now()),
        };
        let key = self.llm_key().await;
        match &key {
            Ok((p, _)) => {
                resp.configured = true;
                resp.provider = Some(p.id.to_owned());
                resp.model = Some(p.model.clone());
            }
            Err(code) => resp.reason = Some((*code).to_owned()),
        }
        let prompt = ctx.text();
        resp.context = ctx.0;
        let (Ok((provider, key)), false) = (key, req.dry_run) else {
            return Ok(resp);
        };
        let Some(gateway) = self.src.llm.clone() else {
            resp.reason = Some(sentinel_core::shp1::NO_SOURCE.to_owned());
            return Ok(resp);
        };
        let system = match req.tool.as_str() {
            "rpt" => format!("{BASE}\n{RPT}"),
            "watch" => format!("{BASE}\n{WATCH}"),
            "ib" => format!("{BASE}\n{IB}"),
            _ => BASE.to_owned(),
        };
        let question = match (req.tool.as_str(), req.prompt.trim()) {
            ("rpt", "") => format!("Write the report on {}.", req.symbols.join(", ")),
            ("watch", "") => "Digest the new filings.".to_owned(),
            (_, q) => q.to_owned(),
        };
        let user = format!(
            "Knowledge cutoff: {}\n\nContext:\n{}\n\nQuestion:\n{question}",
            rfc3339(as_of),
            if prompt.is_empty() { "(none)" } else { &prompt }
        );
        let client = ChatClient::new(gateway, provider);
        let max_tokens = if req.tool == "rpt" { 3_000 } else { 1_200 };
        match client
            .complete(
                key,
                &ChatRequest {
                    system,
                    user,
                    max_tokens,
                },
            )
            .await
        {
            Ok(a) => {
                resp.text = a.text;
                resp.model = Some(a.model);
                resp.input_tokens = a.input_tokens;
                resp.output_tokens = a.output_tokens;
            }
            Err(ProviderError::Status {
                status: 401 | 403, ..
            }) => {
                resp.reason = Some(INVALID_CREDENTIAL.to_owned());
            }
            Err(e) => resp.reason = Some(provider_error_code(&e).to_owned()),
        }
        resp.answered_at = rfc3339(self.clock.now());
        Ok(resp)
    }
}
