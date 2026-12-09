//! Forwarding of the host's `stderr` into `tracing` (SPEC-0006 A4.1.3, Rule S5).
//!
//! The host redacts its own output, including its panic hook. The desktop still runs every
//! forwarded line through this scrubber, so a non-`tracing` write can never leak a key:
//! - each line is cut to [`MAX_LINE_BYTES`] **while it is read** (the rest of the line is
//!   discarded up to the next newline), so desktop memory per line stays bounded;
//! - every URL query value whose key is on the SPEC-0026 §4.5.1 list (and a few obvious
//!   synonyms) becomes `[REDACTED]`, as does the word after `Bearer`.

use tokio::io::{AsyncBufRead, AsyncBufReadExt};

/// Bytes kept of one forwarded line.
pub const MAX_LINE_BYTES: usize = 8 * 1024;

/// Query keys whose values are always redacted (case-insensitive).
const SECRET_KEYS: [&str; 10] = [
    "token",
    "apikey",
    "api_key",
    "api_token",
    "access_token",
    "key",
    "secret",
    "password",
    "passphrase",
    "auth",
];

const REDACTED: &str = "[REDACTED]";

fn is_value_end(c: char) -> bool {
    c == '&' || c == '"' || c == '\'' || c == '#' || c == ',' || c == ';' || c.is_whitespace()
}

/// Redacts every `<key>=<value>` whose key is a secret key and the token after `Bearer `.
#[must_use]
pub fn scrub_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(eq) = rest.find('=') {
        let (head, tail) = rest.split_at(eq);
        // The key is the run of [A-Za-z0-9_-] just before '='.
        let key_start = head
            .char_indices()
            .rev()
            .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .last()
            .map_or(head.len(), |(i, _)| i);
        let key = &head[key_start..];
        out.push_str(head);
        out.push('=');
        let value = &tail[1..];
        let value_len = value.find(is_value_end).unwrap_or(value.len());
        if SECRET_KEYS.iter().any(|k| key.eq_ignore_ascii_case(k)) && value_len > 0 {
            out.push_str(REDACTED);
            rest = &value[value_len..];
        } else {
            rest = value;
        }
    }
    out.push_str(rest);
    scrub_bearer(&out)
}

fn scrub_bearer(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let Some(at) = lower.find("bearer ") else {
        return line.to_owned();
    };
    let start = at + "bearer ".len();
    let tail = &line[start..];
    let end = tail.find(is_value_end).unwrap_or(tail.len());
    if end == 0 {
        return line.to_owned();
    }
    format!("{}{REDACTED}{}", &line[..start], scrub_bearer(&tail[end..]))
}

/// Reads one line of at most [`MAX_LINE_BYTES`] bytes, discarding the rest of an over-long
/// line up to its newline. `Ok(None)` at end of stream.
///
/// # Errors
///
/// The underlying read error.
pub async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut saw_any = false;
    let mut overflow = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(saw_any.then_some(line));
        }
        saw_any = true;
        let newline = available.iter().position(|b| *b == b'\n');
        let chunk_end = newline.map_or(available.len(), |i| i + 1);
        if !overflow {
            let room = MAX_LINE_BYTES.saturating_sub(line.len());
            let take = chunk_end.min(room);
            line.extend_from_slice(&available[..take]);
            if take < chunk_end {
                overflow = true;
            }
        }
        reader.consume(chunk_end);
        if newline.is_some() {
            while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                line.pop();
            }
            return Ok(Some(line));
        }
    }
}

/// Forwards every line of `stderr` to `tracing` at `debug` on target `sentinel::host`,
/// bounded and scrubbed. Ends at end of stream or on a read error.
pub async fn forward_stderr<R: AsyncBufRead + Unpin>(mut reader: R) {
    while let Ok(Some(line)) = read_bounded_line(&mut reader).await {
        let text = String::from_utf8_lossy(&line);
        let scrubbed = scrub_line(&text);
        tracing::debug!(target: "sentinel::host", line = %scrubbed, "host stderr");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn query_secrets_are_redacted() {
        let line = "GET https://x.example/a?token=CANARY-API-KEY-88&symbol=PETR4 failed";
        let out = scrub_line(line);
        assert!(!out.contains("CANARY"), "{out}");
        assert!(out.contains("symbol=PETR4"));
        assert!(scrub_line("u?apiKey=abc").contains("apiKey=[REDACTED]"));
        assert!(!scrub_line("Authorization: Bearer abc.def").contains("abc.def"));
        assert_eq!(scrub_line("no secrets here"), "no secrets here");
    }

    #[tokio::test]
    async fn long_lines_are_cut_while_reading() {
        let mut input = vec![b'a'; 20 * 1024];
        input.push(b'\n');
        input.extend_from_slice(b"next\n");
        let mut reader = tokio::io::BufReader::with_capacity(1024, &input[..]);
        let first = read_bounded_line(&mut reader).await.unwrap().unwrap();
        assert_eq!(first.len(), MAX_LINE_BYTES);
        let second = read_bounded_line(&mut reader).await.unwrap().unwrap();
        assert_eq!(second, b"next");
        assert!(read_bounded_line(&mut reader).await.unwrap().is_none());
    }
}
