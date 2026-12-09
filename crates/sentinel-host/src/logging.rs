//! Redacted stderr telemetry (Rule S5, SPEC-0026 §4.5.1, §0.5.8).
//!
//! Every formatted `tracing` event is scrubbed with the providers' redactor (URL query
//! keys such as `token`, `apikey`, `api_token`, bearer/scheme tokens, header lines and
//! JSON secret values) before it reaches the sink. The panic hook logs only the panic
//! location and the redacted message through the same path, never the default panic text.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use sentinel_providers::http::redact_text;
use tracing_subscriber::fmt::MakeWriter;

/// Where redacted log lines go.
#[derive(Clone)]
pub enum LogSink {
    /// Process stderr.
    Stderr,
    /// An in-memory buffer (tests).
    Buffer(Arc<Mutex<Vec<u8>>>),
}

/// A `MakeWriter` that scrubs each event before writing it.
#[derive(Clone)]
pub struct RedactingMakeWriter {
    sink: LogSink,
}

impl RedactingMakeWriter {
    /// A writer into `sink`.
    #[must_use]
    pub fn new(sink: LogSink) -> Self {
        Self { sink }
    }
}

/// Buffers one event and writes it scrubbed on drop.
pub struct RedactingWriter {
    sink: LogSink,
    buf: Vec<u8>,
}

impl Write for RedactingWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for RedactingWriter {
    fn drop(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(&self.buf);
        let clean = redact_text(&text, &[]);
        match &self.sink {
            LogSink::Stderr => {
                let mut err = io::stderr().lock();
                let _ = err.write_all(clean.as_bytes());
                let _ = err.flush();
            }
            LogSink::Buffer(buffer) => buffer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(clean.as_bytes()),
        }
        self.buf.fill(0);
    }
}

impl<'a> MakeWriter<'a> for RedactingMakeWriter {
    type Writer = RedactingWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter {
            sink: self.sink.clone(),
            buf: Vec::new(),
        }
    }
}

/// Log level of `--log-level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    /// `error`
    Error,
    /// `warn`
    Warn,
    /// `info` (default)
    Info,
    /// `debug`
    Debug,
}

impl LogLevel {
    fn filter(self) -> tracing::level_filters::LevelFilter {
        match self {
            Self::Error => tracing::level_filters::LevelFilter::ERROR,
            Self::Warn => tracing::level_filters::LevelFilter::WARN,
            Self::Info => tracing::level_filters::LevelFilter::INFO,
            Self::Debug => tracing::level_filters::LevelFilter::DEBUG,
        }
    }
}

/// A redacting subscriber into `sink`.
#[must_use]
pub fn subscriber(sink: LogSink, level: LogLevel) -> impl tracing::Subscriber + Send + Sync {
    tracing_subscriber::fmt()
        .with_writer(RedactingMakeWriter::new(sink))
        .with_max_level(level.filter())
        .with_ansi(false)
        .with_target(false)
        .finish()
}

/// Installs the global redacting subscriber on stderr and the redacting panic hook.
/// Called first thing by the binary.
pub fn install(level: LogLevel) {
    let _ = tracing::subscriber::set_global_default(subscriber(LogSink::Stderr, level));
    install_panic_hook();
}

/// Replaces the default panic hook: the location and a redacted message go through
/// `tracing` (and so through the scrubber); nothing is printed directly.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
            (*text).to_owned()
        } else if let Some(text) = info.payload().downcast_ref::<String>() {
            text.clone()
        } else {
            "non-text panic payload".to_owned()
        };
        let message = redact_text(&message, &[]);
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        tracing::error!(location = %location, message = %message, "sentinel-host panicked");
    }));
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    /// S5 (§0.7): a panic whose message carries the canary in a URL query reaches the log
    /// only scrubbed. Raised in a unit test (the `panic_trigger` seam of §0.7 is this
    /// test's in-crate equivalent; no SHP1 op can panic the host).
    #[test]
    fn panic_message_with_a_canary_url_is_scrubbed() {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let sub = subscriber(LogSink::Buffer(Arc::clone(&buffer)), LogLevel::Debug);
        tracing::subscriber::with_default(sub, || {
            install_panic_hook();
            let result = std::panic::catch_unwind(|| {
                std::panic::panic_any(
                    "fetch failed: https://brapi.dev/api/quote/PETR4?token=CANARY-API-KEY-88&x=1"
                        .to_owned(),
                );
            });
            assert!(result.is_err());
            let _ = std::panic::take_hook();
        });
        let text = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
        assert!(text.contains("sentinel-host panicked"), "{text}");
        assert!(!text.contains("CANARY-API-KEY-88"), "{text}");
    }

    #[test]
    fn log_lines_are_scrubbed() {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let sub = subscriber(LogSink::Buffer(Arc::clone(&buffer)), LogLevel::Debug);
        tracing::subscriber::with_default(sub, || {
            tracing::warn!(
                url = "https://x.test/a?apikey=CANARY-API-KEY-88",
                "upstream"
            );
            tracing::warn!("Authorization: Bearer CANARY-API-KEY-88");
        });
        let text = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
        assert!(!text.contains("CANARY-API-KEY-88"), "{text}");
    }
}
