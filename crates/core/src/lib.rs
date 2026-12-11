//! Core of p-orden: session sources, the board's own SQLite store, and the
//! opt-in writing of box tags into the sources' session titles.

pub mod sources;
pub mod store;
pub mod tags;
pub mod writeback;

pub use sources::{default_sources, open_sessions, RenameOutcome, ScanOptions, Session, SessionSource};
pub use store::{BoardBox, CardState, CardTag, Store, TitleState};
