//! `TV` (PersonalBB `tv.ts` + `livetv.py`): live TV on channels the user saved (kept in
//! `user.state`, nothing bundled or curated). HLS and YouTube-video channels play as
//! typed; a YouTube channel is stored as its handle and this board asks YouTube what it
//! is broadcasting at the moment the user presses play (**personal use**, off by
//! default), so a saved channel does not go dark when yesterday's broadcast ends.
//!
//! Key: the channel without its `@` (`SkyNews`) or `channel/UC…`, `c/name`, `user/name`
//! (the board text has no `@`).
//!
//! Rule D3: the answer describes the moment it was captured; a capture after `as_of` is
//! withheld.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, INVALID_ARGUMENT};
use sentinel_providers::personal::youtube::{channel_path, YOUTUBE};

use crate::ingest::source::provider_error_code;
use crate::market::board::{missing, source_of, BoardResult, BoardService};

/// The `/live` page path of a board key.
#[must_use]
pub fn key_path(key: &str) -> Option<String> {
    let k = key.trim();
    if k.contains('/') {
        channel_path(&format!("youtube.com/{k}"))
    } else {
        channel_path(k)
    }
}

impl BoardService {
    pub(crate) async fn tv_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let path = key_path(&req.key).ok_or((INVALID_ARGUMENT, "not a YouTube channel"))?;
        let mut resp = BoardResp::empty(req, missing(YOUTUBE, true));
        let Some(client) = self.src.v.youtube.clone() else {
            return Ok(resp);
        };
        let p = path.clone();
        let snap = self
            .v
            .tv
            .get(&path, move || async move {
                client.live(&p).await.map_err(|e| provider_error_code(&e))
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, YOUTUBE, true);
        let n = &mut resp.notes;
        n.insert("ref".into(), path.clone());
        n.insert(
            "channel_url".into(),
            format!("https://www.youtube.com/{path}"),
        );
        let Some((page, at)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        n.insert("status".into(), page.status.as_str().into());
        n.insert("checked_at".into(), crate::clock::rfc3339(at));
        if let Some(v) = &page.video_id {
            n.insert("video_id".into(), v.clone());
        }
        if let Some(t) = &page.title {
            n.insert("title".into(), t.clone());
        }
        if let Some(c) = &page.channel {
            n.insert("channel".into(), c.clone());
        }
        Ok(resp)
    }
}
