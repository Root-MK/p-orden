//! p-orden desktop app: wires the core (sources, store) to the webview.

mod watch;

use porden_core::store::CardPos;
use porden_core::writeback::{display_titles, reconcile};
use porden_core::{open_sessions, BoardBox, CardState, CardTag, ScanOptions, Session, SessionSource, Store};
use serde::Serialize;
use std::sync::mpsc::Sender;
use std::sync::Mutex;
use tauri::{Emitter, Manager, State};

pub const DEFAULT_STALE_DAYS: u32 = 30;

pub struct Scanner {
    pub sources: Vec<Box<dyn SessionSource>>,
    pub stale_days: u32,
}

impl Scanner {
    pub fn scan(&mut self) -> Vec<Session> {
        open_sessions(&mut self.sources, &ScanOptions::new(self.stale_days))
    }
}

pub struct AppState {
    store: Mutex<Store>,
    scanner: Mutex<Scanner>,
    sessions: Mutex<Vec<Session>>,
    rescan: Mutex<Sender<()>>,
    writeback: Mutex<WritebackStatus>,
}

/// Writing box tags into the chats' own titles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct WritebackStatus {
    pub enabled: bool,
    /// Titles waiting for their app (Claude, Copilot) to close.
    pub pending: usize,
}

const WRITEBACK_KEY: &str = "tag_writeback";

#[derive(Serialize)]
struct Board {
    sessions: Vec<Session>,
    cards: Vec<CardState>,
    boxes: Vec<BoardBox>,
    recent: Vec<String>,
    statuses: Vec<String>,
    theme: String,
    stale_days: u32,
    writeback: WritebackStatus,
}

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
fn board(state: State<'_, AppState>) -> CmdResult<Board> {
    // Lock order everywhere: scanner, then store.
    let stale_days = state.scanner.lock().map_err(err)?.stale_days;
    let writeback = *state.writeback.lock().map_err(err)?;
    let store = state.store.lock().map_err(err)?;
    Ok(Board {
        writeback,
        sessions: state.sessions.lock().map_err(err)?.clone(),
        cards: store.cards().map_err(err)?,
        boxes: store.boxes().map_err(err)?,
        recent: store.recent_statuses().map_err(err)?,
        statuses: store.all_statuses().map_err(err)?,
        theme: store.setting("theme").map_err(err)?.unwrap_or_else(|| "auto".into()),
        stale_days,
    })
}

#[tauri::command]
fn save_positions(state: State<'_, AppState>, cards: Vec<CardPos>) -> CmdResult<()> {
    state.store.lock().map_err(err)?.save_positions(&cards).map_err(err)
}

#[tauri::command]
fn update_card(state: State<'_, AppState>, source: String, id: String, name: String, sub: String, note: String) -> CmdResult<()> {
    state.store.lock().map_err(err)?.update_card_text(&source, &id, &name, &sub, &note).map_err(err)
}

#[derive(Serialize)]
struct StatusLists {
    recent: Vec<String>,
    statuses: Vec<String>,
}

#[tauri::command]
fn set_status(state: State<'_, AppState>, source: String, id: String, status: String) -> CmdResult<StatusLists> {
    let store = state.store.lock().map_err(err)?;
    let recent = store.set_status(&source, &id, &status, porden_core::sources::now_ms()).map_err(err)?;
    Ok(StatusLists { recent, statuses: store.all_statuses().map_err(err)? })
}

#[tauri::command]
fn forget_status(state: State<'_, AppState>, name: String) -> CmdResult<StatusLists> {
    let store = state.store.lock().map_err(err)?;
    store.forget_status(&name).map_err(err)?;
    Ok(StatusLists { recent: store.recent_statuses().map_err(err)?, statuses: store.all_statuses().map_err(err)? })
}

#[tauri::command]
fn upsert_box(state: State<'_, AppState>, b: BoardBox) -> CmdResult<i64> {
    state.store.lock().map_err(err)?.upsert_box(&b).map_err(err)
}

#[tauri::command]
fn save_boxes(state: State<'_, AppState>, boxes: Vec<BoardBox>) -> CmdResult<()> {
    state.store.lock().map_err(err)?.save_boxes(&boxes).map_err(err)
}

#[tauri::command]
fn delete_box(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.store.lock().map_err(err)?.delete_box(id).map_err(err)
}

#[tauri::command]
fn set_theme(state: State<'_, AppState>, theme: String) -> CmdResult<()> {
    state.store.lock().map_err(err)?.set_setting("theme", &theme).map_err(err)
}

#[tauri::command]
fn set_stale_days(state: State<'_, AppState>, days: u32) -> CmdResult<()> {
    state.store.lock().map_err(err)?.set_setting("stale_days", &days.to_string()).map_err(err)?;
    state.scanner.lock().map_err(err)?.stale_days = days;
    let _ = state.rescan.lock().map_err(err)?.send(());
    Ok(())
}

/// The box tag of every card on the board (cards not listed have none).
#[tauri::command]
fn set_box_tags(state: State<'_, AppState>, tags: Vec<CardTag>) -> CmdResult<()> {
    state.store.lock().map_err(err)?.set_box_tags(&tags).map_err(err)?;
    let _ = state.rescan.lock().map_err(err)?.send(());
    Ok(())
}

#[tauri::command]
fn set_writeback(app: tauri::AppHandle, state: State<'_, AppState>, enabled: bool) -> CmdResult<()> {
    state.store.lock().map_err(err)?.set_setting(WRITEBACK_KEY, if enabled { "1" } else { "0" }).map_err(err)?;
    let status = {
        let mut w = state.writeback.lock().map_err(err)?;
        w.enabled = enabled;
        *w
    };
    let _ = app.emit("writeback", status);
    let _ = state.rescan.lock().map_err(err)?.send(());
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let store = Store::open(&dir.join("board.sqlite3"))?;
            let stale_days = store
                .setting("stale_days")?
                .and_then(|v| v.parse().ok())
                .unwrap_or(DEFAULT_STALE_DAYS);
            let enabled = store.setting(WRITEBACK_KEY)?.as_deref() == Some("1");
            let scanner = Scanner { sources: porden_core::default_sources(), stale_days };
            let (tx, rx) = std::sync::mpsc::channel();
            app.manage(AppState {
                store: Mutex::new(store),
                scanner: Mutex::new(scanner),
                sessions: Mutex::new(Vec::new()),
                rescan: Mutex::new(tx.clone()),
                writeback: Mutex::new(WritebackStatus { enabled, pending: 0 }),
            });
            refresh(app.handle());
            watch::start(app.handle().clone(), tx, rx);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            board,
            save_positions,
            update_card,
            set_status,
            forget_status,
            upsert_box,
            save_boxes,
            delete_box,
            set_theme,
            set_stale_days,
            set_box_tags,
            set_writeback
        ])
        .run(tauri::generate_context!())
        .expect("error while running p-orden");
}

/// Re-reads all sources, brings titles in line with the board when writing
/// tags back is on, and returns the open sessions if they changed.
pub(crate) fn refresh(app: &tauri::AppHandle) -> Option<Vec<Session>> {
    let state = app.state::<AppState>();
    let mut scanner = state.scanner.lock().ok()?;
    let mut fresh = scanner.scan();
    let status = {
        let store = state.store.lock().ok()?;
        let enabled = state.writeback.lock().ok()?.enabled;
        match reconcile(&mut scanner.sources, &fresh, &store, enabled, porden_core::sources::now_ms()) {
            Ok(report) => {
                for e in &report.errors {
                    eprintln!("p-orden: could not rename {e}");
                }
                if report.written > 0 {
                    fresh = scanner.scan();
                }
                let _ = display_titles(&mut fresh, &store);
                WritebackStatus { enabled, pending: report.pending }
            }
            Err(e) => {
                eprintln!("p-orden: write-back failed: {e}");
                let _ = display_titles(&mut fresh, &store);
                WritebackStatus { enabled, pending: 0 }
            }
        }
    };
    drop(scanner);
    if let Ok(mut w) = state.writeback.lock() {
        if *w != status {
            *w = status;
            let _ = app.emit("writeback", status);
        }
    }
    let mut cur = state.sessions.lock().ok()?;
    if *cur == fresh {
        return None;
    }
    *cur = fresh.clone();
    Some(fresh)
}

/// True while title writes wait for an app to close, so the watcher polls faster.
pub(crate) fn writes_pending(app: &tauri::AppHandle) -> bool {
    app.state::<AppState>().writeback.lock().map(|w| w.pending > 0).unwrap_or(false)
}
