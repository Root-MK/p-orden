//! Watches the sources' folders and pushes changes to the webview.
//!
//! File events are debounced, then all sources are re-scanned. Adapters
//! cache per file, so a re-scan only reads files that changed. A slow timer
//! also re-scans, which picks up folders that appear after start-up.

use crate::{refresh, writes_pending, AppState};
use notify_debouncer_full::notify::RecursiveMode;
use notify_debouncer_full::{new_debouncer, DebounceEventResult};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const DEBOUNCE: Duration = Duration::from_millis(800);
const FALLBACK: Duration = Duration::from_secs(60);
/// While title writes wait for Claude or Copilot to close, look this often.
const PENDING_POLL: Duration = Duration::from_secs(5);
/// Do not re-scan more often than this, however busy the files are.
const MIN_GAP: Duration = Duration::from_millis(1500);

pub fn start(app: AppHandle, tx: Sender<()>, rx: Receiver<()>) {
    std::thread::Builder::new()
        .name("p-orden-watch".into())
        .spawn(move || run(app, tx, rx))
        .expect("spawn watcher thread");
}

fn roots(app: &AppHandle) -> Vec<PathBuf> {
    let state = app.state::<AppState>();
    let Ok(scanner) = state.scanner.lock() else { return Vec::new() };
    scanner.sources.iter().flat_map(|s| s.watch_roots()).collect()
}

fn run(app: AppHandle, tx: Sender<()>, rx: Receiver<()>) {
    let events = tx.clone();
    let debouncer = new_debouncer(DEBOUNCE, None, move |res: DebounceEventResult| {
        if let Ok(evs) = res {
            // Our own writes never land in the watched folders, but large
            // tool-result folders churn a lot: ignore them.
            let relevant = evs.iter().any(|e| {
                e.paths.iter().any(|p| {
                    !p.components().any(|c| matches!(c.as_os_str().to_str(), Some("tool-results" | "subagents" | "files" | "checkpoints" | "rewind-file-snapshots")))
                })
            });
            if relevant {
                let _ = events.send(());
            }
        }
    });
    let mut debouncer = match debouncer {
        Ok(d) => Some(d),
        Err(e) => {
            eprintln!("p-orden: file watching unavailable, polling instead: {e}");
            None
        }
    };
    let mut watched: HashSet<PathBuf> = HashSet::new();
    let mut last = Instant::now() - MIN_GAP;

    loop {
        if let Some(d) = debouncer.as_mut() {
            for root in roots(&app) {
                if !watched.contains(&root) && d.watch(&root, RecursiveMode::Recursive).is_ok() {
                    watched.insert(root);
                }
            }
        }
        let wait = if writes_pending(&app) { PENDING_POLL } else { FALLBACK };
        match rx.recv_timeout(wait) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let since = last.elapsed();
        if since < MIN_GAP {
            std::thread::sleep(MIN_GAP - since);
        }
        while rx.try_recv().is_ok() {}
        last = Instant::now();
        if let Some(sessions) = refresh(&app) {
            let _ = app.emit("sessions", sessions);
        }
    }
}
