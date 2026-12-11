//! Read-only adapters for the tools whose sessions p-orden shows.
//!
//! The adapters never write to the files they read. See `docs/kilder.md`
//! for where each field comes from.

pub mod claude_code;
pub mod copilot;
mod text;

use serde::Serialize;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// One chat session as a source reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Session {
    /// Stable id inside the source.
    pub id: String,
    /// `"claude"` or `"copilot"`.
    pub source: &'static str,
    /// Title as the source shows it. Never empty.
    pub title: String,
    /// Project directory, if known.
    pub project: Option<String>,
    /// Last activity, milliseconds since the Unix epoch.
    pub last_active: i64,
    /// Archived, deleted or stale in the source: not shown on the board.
    pub archived: bool,
}

/// Options shared by all adapters.
#[derive(Debug, Clone, Copy)]
pub struct ScanOptions {
    /// Sessions a source cannot archive count as closed after this many days
    /// without activity. `0` turns the rule off.
    pub stale_days: u32,
    /// "Now", milliseconds since the Unix epoch. Injected for tests.
    pub now: i64,
}

impl ScanOptions {
    pub fn new(stale_days: u32) -> Self {
        Self { stale_days, now: now_ms() }
    }

    pub(crate) fn is_stale(&self, last_active: i64) -> bool {
        self.stale_days > 0 && self.now - last_active > i64::from(self.stale_days) * 86_400_000
    }
}

/// Result of writing a title back to a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameOutcome {
    /// Written; the source shows the new title.
    Applied,
    /// Not written yet: the owning app is running and would overwrite it.
    /// Try again later.
    Deferred(&'static str),
    /// This session cannot be renamed from outside.
    Unsupported,
}

/// A place sessions come from.
pub trait SessionSource: Send {
    /// `"claude"` or `"copilot"`.
    fn kind(&self) -> &'static str;
    /// Directories to watch for changes. Only those that exist are returned.
    fn watch_roots(&self) -> Vec<PathBuf>;
    /// Every session the source knows, archived ones included.
    /// Adapters cache per file, so calling this often is cheap.
    fn scan(&mut self, opts: &ScanOptions) -> Vec<Session>;
    /// Sets a session's title in the source, the way the tool itself does.
    /// Only called when the user has turned on writing tags back.
    fn rename(&mut self, _id: &str, _title: &str) -> std::io::Result<RenameOutcome> {
        Ok(RenameOutcome::Unsupported)
    }
}

/// Sessions that belong on the board, newest first.
pub fn open_sessions(sources: &mut [Box<dyn SessionSource>], opts: &ScanOptions) -> Vec<Session> {
    let mut all: Vec<Session> = sources
        .iter_mut()
        .flat_map(|s| s.scan(opts))
        .filter(|s| !s.archived)
        .collect();
    all.sort_by(|a, b| b.last_active.cmp(&a.last_active).then_with(|| a.id.cmp(&b.id)));
    all
}

/// The default adapters for this machine.
pub fn default_sources() -> Vec<Box<dyn SessionSource>> {
    vec![
        Box::new(claude_code::ClaudeCode::from_env()),
        Box::new(copilot::Copilot::from_env()),
    ]
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
