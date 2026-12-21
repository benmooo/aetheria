//! Clean `stdio` transport hygiene (`ADR-0004` §5):
//! ALL `tracing` logs route strictly to `stderr`; protocol JSON frames write ONLY
//! through [`StdoutFrameWriter`].

use std::io::{self, Write};

use serde_json::Value;
use tracing_subscriber::EnvFilter;

/// Initializes structured tracing strictly on `stderr` with ANSI disabled so
/// `stdout` stays 100% clean for `--json` and MCP `stdio` JSON-RPC framing.
pub fn init_tracing(quiet: bool) {
    let default_level = if quiet { "error" } else { "info" };
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_level));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .with_ansi(false)
        .without_time()
        .try_init();
}

/// Explicit writer for emitting protocol JSON frames without `println!`/`print!`.
pub struct StdoutFrameWriter<W: Write> {
    inner: W,
}

impl StdoutFrameWriter<io::Stdout> {
    /// Wraps process `stdout`.
    #[must_use]
    pub fn stdout() -> Self {
        Self {
            inner: io::stdout(),
        }
    }
}

impl<W: Write> StdoutFrameWriter<W> {
    /// Wraps any `Write` sink (useful for tests).
    #[must_use]
    pub fn new(inner: W) -> Self {
        Self { inner }
    }

    /// Writes a compact single-line JSON frame terminated by `\n` and flushes immediately.
    pub fn write_json_line(&mut self, value: &Value) -> io::Result<()> {
        let line = serde_json::to_string(value)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.inner.write_all(line.as_bytes())?;
        self.inner.write_all(b"\n")?;
        self.inner.flush()
    }

    /// Writes a pretty-printed JSON payload terminated by `\n` and flushes.
    pub fn write_json_pretty(&mut self, value: &Value) -> io::Result<()> {
        let body = serde_json::to_string_pretty(value)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.inner.write_all(body.as_bytes())?;
        self.inner.write_all(b"\n")?;
        self.inner.flush()
    }

    /// Writes human-readable text directly to the underlying writer.
    pub fn write_text(&mut self, text: &str) -> io::Result<()> {
        self.inner.write_all(text.as_bytes())?;
        if !text.ends_with('\n') {
            self.inner.write_all(b"\n")?;
        }
        self.inner.flush()
    }
}
