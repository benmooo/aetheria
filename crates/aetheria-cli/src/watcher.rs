//! Deterministic polling `.toml` spec watcher driving [`SpecHotReloader`] and
//! live [`SessionManager`] `spec.reload` updates for `aetheriad`.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use aetheria_blueprint::blueprint_schema_registry;
use aetheria_protocol::{CapabilitySet, JsonRpcRequest, SessionManager};
use aetheria_spec::{SpecDiffReport, SpecHotReloader, compile_project};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;

/// Default polling interval in milliseconds for [`SpecWatcherConfig`].
pub const DEFAULT_WATCH_POLL_MS: u64 = 200;

/// Minimum enforced polling interval in milliseconds to prevent busy-spinning.
pub const MIN_WATCH_POLL_MS: u64 = 20;

/// Maximum retained [`SpecWatchEvent`] entries in the bounded ring buffer.
const MAX_WATCH_EVENTS: usize = 64;

/// Configuration for the `aetheriad` `.toml` polling hot-reload watcher.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecWatcherConfig {
    /// Project root directory containing `game.toml` and spec `.toml` subdirectories.
    pub watch_dir: PathBuf,
    /// Polling cadence in milliseconds (clamped to `>= 20` ms inside the daemon loop).
    pub poll_interval_ms: u64,
}

impl Default for SpecWatcherConfig {
    fn default() -> Self {
        Self {
            watch_dir: PathBuf::from("."),
            poll_interval_ms: DEFAULT_WATCH_POLL_MS,
        }
    }
}

/// Event emitted whenever [`SpecWatcher::poll_once`] observes a filesystem spec change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecWatchEvent {
    /// Monotonic watcher revision counter (`1`-based).
    pub revision: u64,
    /// Deterministic TOML field diff and validation report.
    pub report: SpecDiffReport,
    /// `true` iff validation succeeded and the live state was atomically reloaded.
    pub applied: bool,
}

/// Shared handle to a [`SpecWatcher`] inside a `tokio::task::LocalSet`.
pub type SharedSpecWatcher = Rc<RefCell<SpecWatcher>>;

/// Deterministic polling watcher backed by [`SpecHotReloader`].
#[derive(Clone, Debug)]
pub struct SpecWatcher {
    watch_dir: PathBuf,
    reloader: SpecHotReloader,
    last_observed_files: BTreeMap<String, String>,
    revision: u64,
    events: VecDeque<SpecWatchEvent>,
}

impl SpecWatcher {
    /// Initializes a [`SpecWatcher`] by scanning all `.toml` files under `watch_dir`.
    pub fn new(watch_dir: impl Into<PathBuf>) -> io::Result<Self> {
        let watch_dir = watch_dir.into();
        let initial_files = load_watch_toml_files(&watch_dir)?;
        let reloader = SpecHotReloader::new(initial_files.clone());
        Ok(Self {
            watch_dir,
            reloader,
            last_observed_files: initial_files,
            revision: 0,
            events: VecDeque::with_capacity(MAX_WATCH_EVENTS),
        })
    }

    /// Returns the watched project directory path.
    #[must_use]
    pub fn watch_dir(&self) -> &Path {
        &self.watch_dir
    }

    /// Returns the canonical `BLAKE3` hex digest of the last known-good committed spec set.
    #[must_use]
    pub fn current_hash(&self) -> &str {
        self.reloader.current_hash()
    }

    /// Returns the last known-good committed TOML file map.
    #[must_use]
    pub fn current_files(&self) -> &BTreeMap<String, String> {
        self.reloader.current_files()
    }

    /// Returns the current monotonic event revision count.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns retained [`SpecWatchEvent`] records in chronological order.
    #[must_use]
    pub fn events(&self) -> Vec<SpecWatchEvent> {
        self.events.iter().cloned().collect()
    }

    /// Polls `watch_dir` once, diffing and validating changes against the last known-good
    /// spec set. On valid changes, dispatches `spec.reload` to every active world session.
    pub fn poll_once(
        &mut self,
        sessions: &mut SessionManager,
        caps: &CapabilitySet,
    ) -> io::Result<Option<SpecWatchEvent>> {
        let candidate = load_watch_toml_files(&self.watch_dir)?;
        if candidate == self.last_observed_files {
            return Ok(None);
        }
        self.last_observed_files = candidate.clone();

        let report = self.reloader.apply_if_valid(candidate, validate_spec_files);
        self.revision = self.revision.saturating_add(1);
        let applied = report.valid;

        if applied {
            let world_ids = sessions.world_ids();
            let reloaded_count = world_ids.len();
            for wid in world_ids {
                let req = JsonRpcRequest::new(
                    json!(1),
                    "spec.reload",
                    json!({
                        "world_id": wid,
                        "files": self.reloader.current_files(),
                    }),
                );
                let resp = sessions.dispatch(&req, caps);
                if let Some(err) = resp.error {
                    tracing::warn!(
                        world_id = %wid,
                        error = %err.data.message,
                        "spec.reload failed during hot-reload"
                    );
                }
            }
            tracing::info!(
                revision = self.revision,
                spec_hash = %report.after_hash,
                total_changes = report.total_changes,
                sessions = reloaded_count,
                "spec hot-reload applied"
            );
        } else {
            tracing::warn!(
                revision = self.revision,
                spec_hash = %self.reloader.current_hash(),
                diagnostics = ?report.diagnostics,
                "spec hot-reload rejected; preserving last known-good spec"
            );
        }

        let event = SpecWatchEvent {
            revision: self.revision,
            report,
            applied,
        };
        if self.events.len() >= MAX_WATCH_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event.clone());
        Ok(Some(event))
    }
}

/// Validates a candidate `.toml` file map using [`compile_project`] and the canonical
/// blueprint schema registry.
pub fn validate_spec_files(files: &BTreeMap<String, String>) -> Result<(), Vec<String>> {
    let registry = blueprint_schema_registry();
    match compile_project(files, Some(&registry)) {
        Ok(_) => Ok(()),
        Err(report) => Err(report
            .diagnostics
            .into_iter()
            .map(|d| {
                format!(
                    "{}:{}:{}: [{}] {}",
                    d.file, d.line, d.column, d.rule_id, d.message
                )
            })
            .collect()),
    }
}

/// Spawns the single-threaded `LocalSet` polling task driving [`SpecWatcher::poll_once`].
pub fn spawn_watch_loop(
    watcher: SharedSpecWatcher,
    sessions: Rc<RefCell<SessionManager>>,
    caps: CapabilitySet,
    poll_interval_ms: u64,
    activity: Arc<Notify>,
) {
    let interval = Duration::from_millis(poll_interval_ms.max(MIN_WATCH_POLL_MS));
    tokio::task::spawn_local(async move {
        loop {
            tokio::time::sleep(interval).await;
            let poll_res = {
                let mut w = watcher.borrow_mut();
                let mut s = sessions.borrow_mut();
                w.poll_once(&mut s, &caps)
            };
            match poll_res {
                Ok(Some(_)) => activity.notify_waiters(),
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "spec watcher poll failed");
                }
            }
        }
    });
}

fn load_watch_toml_files(root: &Path) -> io::Result<BTreeMap<String, String>> {
    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("watch directory `{}` does not exist", root.display()),
        ));
    }
    let mut out = BTreeMap::new();
    collect_toml_sorted(root, root, &mut out)?;
    Ok(out)
}

fn collect_toml_sorted(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, String>,
) -> io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') || name_str == "target" {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_toml_sorted(root, &path, out)?;
        } else if file_type.is_file() && path.extension().and_then(|s| s.to_str()) == Some("toml") {
            let rel = path
                .strip_prefix(root)
                .map_err(io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            let content = std::fs::read_to_string(&path)?;
            out.insert(rel, content);
        }
    }
    Ok(())
}
