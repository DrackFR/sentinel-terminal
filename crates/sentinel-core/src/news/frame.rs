//! One poll result of one provider (SPEC-0032 §4.2.6).

use std::cmp::Ordering;

use crate::datahub::NewsChannel;
use crate::error::CoreError;
use crate::provider::ProviderId;

use super::item::NewsItem;

/// At most one frame is produced per `(provider, channel)` poll. An empty frame means
/// "read successfully, nothing new as of `polled_at_ns`".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsFrame {
    /// Provider that was polled.
    pub provider: ProviderId,
    /// Channel of the provider.
    pub channel: NewsChannel,
    /// Capture instant of the poll (UTC ns).
    pub polled_at_ns: i64,
    /// `true` on the first frame after a state loss (§4.11).
    pub cold_start: bool,
    /// New or revised items only; may be empty; sorted `(published_ns desc, id asc)`.
    pub items: Vec<NewsItem>,
}

/// Frame order: `published_ns` descending, then `id` ascending.
#[must_use]
pub fn frame_order(a: &NewsItem, b: &NewsItem) -> Ordering {
    b.published_ns
        .cmp(&a.published_ns)
        .then_with(|| a.id.cmp(&b.id))
}

impl NewsFrame {
    /// Validates every item, the provider of every item and the frame order.
    pub fn validate(&self) -> Result<(), CoreError> {
        for item in &self.items {
            item.validate()?;
            if item.provider != self.provider {
                return Err(CoreError::InvalidPayload("provider".into()));
            }
        }
        if self
            .items
            .windows(2)
            .any(|w| frame_order(&w[0], &w[1]) != Ordering::Less)
        {
            return Err(CoreError::InvalidPayload("items".into()));
        }
        Ok(())
    }
}
