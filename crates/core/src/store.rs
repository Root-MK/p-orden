//! p-orden's own state in SQLite: card placement and notes, boxes, statuses
//! and settings. Cards are keyed on source + session id.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DEFAULT_STATUSES: [&str; 5] = ["I gang", "Afventer", "Til review", "Blokeret", "Færdig"];
const RECENT: usize = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardState {
    pub source: String,
    pub id: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
    #[serde(default)]
    pub z: i64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub sub: String,
    #[serde(default)]
    pub note: String,
    /// Name shown on the board instead of the source's title. Empty: none.
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardPos {
    pub source: String,
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub z: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardBox {
    /// `0` for a box not stored yet.
    pub id: i64,
    pub name: String,
    pub tag: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardTag {
    pub source: String,
    pub id: String,
    pub tag: String,
}

/// What p-orden has done to one session's title in its source.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TitleState {
    pub source: String,
    pub id: String,
    /// Tag of the box the card is in now (empty: none).
    pub box_tag: String,
    /// Tag p-orden last put in the source's title (empty: none).
    pub applied_tag: String,
    /// A write is waiting for the owning app to close.
    pub pending: bool,
    /// When p-orden last wrote this title, ms since the epoch.
    pub written_at: i64,
    /// The title p-orden last wrote.
    pub written_title: String,
}

pub struct Store {
    conn: Connection,
}

type R<T> = rusqlite::Result<T>;

impl Store {
    pub fn open(path: &Path) -> R<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> R<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> R<Self> {
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE IF NOT EXISTS cards (
                   source TEXT NOT NULL, session_id TEXT NOT NULL,
                   x REAL, y REAL, z INTEGER NOT NULL DEFAULT 0,
                   status TEXT NOT NULL DEFAULT '', sub TEXT NOT NULL DEFAULT '',
                   note TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '',
                   PRIMARY KEY (source, session_id));
                 CREATE TABLE IF NOT EXISTS boxes (
                   id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, tag TEXT NOT NULL DEFAULT '',
                   x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL);
                 CREATE TABLE IF NOT EXISTS statuses (
                   name TEXT PRIMARY KEY, used_at INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO boxes (name, tag, x, y, w, h) VALUES
                   ('Indbakke', '', 16, 16, 250, 440),
                   ('I gang', '', 282, 16, 250, 330),
                   ('Afventer', 'AFVENTER', 282, 362, 250, 320);
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        if version < 2 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE IF NOT EXISTS source_titles (
                   source TEXT NOT NULL, session_id TEXT NOT NULL,
                   box_tag TEXT NOT NULL DEFAULT '',
                   applied_tag TEXT NOT NULL DEFAULT '',
                   pending INTEGER NOT NULL DEFAULT 0,
                   written_at INTEGER NOT NULL DEFAULT 0,
                   written_title TEXT NOT NULL DEFAULT '',
                   PRIMARY KEY (source, session_id));
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        Ok(Self { conn })
    }

    // ---- titles written back to sources ----

    /// Replaces every card's box tag: cards not listed have none.
    pub fn set_box_tags(&mut self, tags: &[CardTag]) -> R<()> {
        let tx = self.conn.transaction()?;
        tx.execute("UPDATE source_titles SET box_tag = ''", [])?;
        {
            let mut st = tx.prepare_cached(
                "INSERT INTO source_titles (source, session_id, box_tag) VALUES (?1, ?2, ?3)
                 ON CONFLICT(source, session_id) DO UPDATE SET box_tag = excluded.box_tag",
            )?;
            for t in tags {
                st.execute(params![t.source, t.id, t.tag.trim()])?;
            }
        }
        tx.commit()
    }

    pub fn title_states(&self) -> R<Vec<TitleState>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT source, session_id, box_tag, applied_tag, pending, written_at, written_title FROM source_titles")?;
        let rows = st.query_map([], |r| {
            Ok(TitleState {
                source: r.get(0)?,
                id: r.get(1)?,
                box_tag: r.get(2)?,
                applied_tag: r.get(3)?,
                pending: r.get::<_, i64>(4)? != 0,
                written_at: r.get(5)?,
                written_title: r.get(6)?,
            })
        })?;
        rows.collect()
    }

    pub fn save_title_state(&self, t: &TitleState) -> R<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO source_titles (source, session_id, box_tag, applied_tag, pending, written_at, written_title)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(source, session_id) DO UPDATE SET
                   applied_tag = excluded.applied_tag, pending = excluded.pending,
                   written_at = excluded.written_at, written_title = excluded.written_title",
            )?
            .execute(params![t.source, t.id, t.box_tag, t.applied_tag, t.pending as i64, t.written_at, t.written_title])?;
        Ok(())
    }

    /// Tags of all boxes, without empty ones.
    pub fn box_tags(&self) -> R<Vec<String>> {
        let mut st = self.conn.prepare_cached("SELECT DISTINCT tag FROM boxes WHERE tag != ''")?;
        let rows = st.query_map([], |r| r.get(0))?;
        rows.collect()
    }

    // ---- cards ----

    pub fn cards(&self) -> R<Vec<CardState>> {
        let mut st = self.conn.prepare_cached("SELECT source, session_id, x, y, z, status, sub, note, name FROM cards")?;
        let rows = st.query_map([], |r| {
            Ok(CardState {
                source: r.get(0)?,
                id: r.get(1)?,
                x: r.get(2)?,
                y: r.get(3)?,
                z: r.get(4)?,
                status: r.get(5)?,
                sub: r.get(6)?,
                note: r.get(7)?,
                name: r.get(8)?,
            })
        })?;
        rows.collect()
    }

    fn ensure_card(&self, source: &str, id: &str) -> R<()> {
        self.conn
            .prepare_cached("INSERT OR IGNORE INTO cards (source, session_id) VALUES (?1, ?2)")?
            .execute(params![source, id])?;
        Ok(())
    }

    pub fn save_positions(&mut self, cards: &[CardPos]) -> R<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare_cached(
                "INSERT INTO cards (source, session_id, x, y, z) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(source, session_id) DO UPDATE SET x = excluded.x, y = excluded.y, z = excluded.z",
            )?;
            for c in cards {
                st.execute(params![c.source, c.id, c.x, c.y, c.z])?;
            }
        }
        tx.commit()
    }

    pub fn update_card_text(&self, source: &str, id: &str, name: &str, sub: &str, note: &str) -> R<()> {
        self.ensure_card(source, id)?;
        self.conn.execute(
            "UPDATE cards SET name = ?3, sub = ?4, note = ?5 WHERE source = ?1 AND session_id = ?2",
            params![source, id, name.trim(), sub.trim(), note.trim()],
        )?;
        Ok(())
    }

    /// Sets a card's status (empty clears it) and returns the recent statuses.
    pub fn set_status(&self, source: &str, id: &str, status: &str, now: i64) -> R<Vec<String>> {
        let status = status.trim();
        self.ensure_card(source, id)?;
        self.conn.execute(
            "UPDATE cards SET status = ?3 WHERE source = ?1 AND session_id = ?2",
            params![source, id, status],
        )?;
        if !status.is_empty() {
            self.conn.execute(
                "INSERT INTO statuses (name, used_at) VALUES (?1, ?2)
                 ON CONFLICT(name) DO UPDATE SET used_at = excluded.used_at",
                params![status, now],
            )?;
        }
        self.recent_statuses()
    }

    // ---- statuses ----

    pub fn recent_statuses(&self) -> R<Vec<String>> {
        let mut st = self.conn.prepare_cached("SELECT name FROM statuses WHERE used_at > 0 ORDER BY used_at DESC LIMIT ?1")?;
        let rows = st.query_map([RECENT as i64], |r| r.get(0))?;
        rows.collect()
    }

    /// Built-in statuses followed by the user's own, oldest first.
    pub fn all_statuses(&self) -> R<Vec<String>> {
        let mut out: Vec<String> = DEFAULT_STATUSES.iter().map(|s| s.to_string()).collect();
        let mut st = self.conn.prepare_cached("SELECT name FROM statuses ORDER BY rowid")?;
        for name in st.query_map([], |r| r.get::<_, String>(0))? {
            let name = name?;
            if !out.contains(&name) {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// Forgets a user-made status. Cards keep it until changed.
    pub fn forget_status(&self, name: &str) -> R<()> {
        self.conn.execute("DELETE FROM statuses WHERE name = ?1", [name])?;
        Ok(())
    }

    // ---- boxes ----

    pub fn boxes(&self) -> R<Vec<BoardBox>> {
        let mut st = self.conn.prepare_cached("SELECT id, name, tag, x, y, w, h FROM boxes ORDER BY id")?;
        let rows = st.query_map([], |r| {
            Ok(BoardBox { id: r.get(0)?, name: r.get(1)?, tag: r.get(2)?, x: r.get(3)?, y: r.get(4)?, w: r.get(5)?, h: r.get(6)? })
        })?;
        rows.collect()
    }

    /// Inserts (`id == 0`) or updates a box; returns its id.
    pub fn upsert_box(&self, b: &BoardBox) -> R<i64> {
        if b.id == 0 {
            self.conn.execute(
                "INSERT INTO boxes (name, tag, x, y, w, h) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![b.name, b.tag, b.x, b.y, b.w, b.h],
            )?;
            Ok(self.conn.last_insert_rowid())
        } else {
            self.conn.execute(
                "UPDATE boxes SET name = ?2, tag = ?3, x = ?4, y = ?5, w = ?6, h = ?7 WHERE id = ?1",
                params![b.id, b.name, b.tag, b.x, b.y, b.w, b.h],
            )?;
            Ok(b.id)
        }
    }

    pub fn save_boxes(&mut self, boxes: &[BoardBox]) -> R<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare_cached("UPDATE boxes SET x = ?2, y = ?3, w = ?4, h = ?5 WHERE id = ?1")?;
            for b in boxes {
                st.execute(params![b.id, b.x, b.y, b.w, b.h])?;
            }
        }
        tx.commit()
    }

    pub fn delete_box(&self, id: i64) -> R<()> {
        self.conn.execute("DELETE FROM boxes WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---- settings ----

    pub fn setting(&self, key: &str) -> R<Option<String>> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> R<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_boxes_once() {
        let s = Store::open_in_memory().unwrap();
        let b = s.boxes().unwrap();
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].name, "Indbakke");
        assert_eq!(b[2].tag, "AFVENTER");
    }

    #[test]
    fn reopen_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("b.sqlite");
        {
            let s = Store::open(&p).unwrap();
            s.set_status("claude", "a", "I gang", 1).unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.boxes().unwrap().len(), 3);
        assert_eq!(s.cards().unwrap()[0].status, "I gang");
    }

    #[test]
    fn cards_roundtrip() {
        let mut s = Store::open_in_memory().unwrap();
        s.save_positions(&[CardPos { source: "claude".into(), id: "a".into(), x: 10.0, y: 20.0, z: 3 }]).unwrap();
        s.update_card_text("claude", "a", " Nyt navn ", "afventer UX", "").unwrap();
        s.update_card_text("copilot", "b", "", "", "note").unwrap();
        let mut c = s.cards().unwrap();
        c.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(c[0].x, Some(10.0));
        assert_eq!(c[0].z, 3);
        assert_eq!(c[0].name, "Nyt navn");
        assert_eq!(c[0].sub, "afventer UX");
        assert_eq!(c[1].x, None);
        assert_eq!(c[1].note, "note");
    }

    #[test]
    fn recent_statuses_most_recent_first() {
        let s = Store::open_in_memory().unwrap();
        s.set_status("claude", "a", "Afventer", 1).unwrap();
        s.set_status("claude", "a", "I gang", 2).unwrap();
        s.set_status("claude", "b", "Venter på kunde", 3).unwrap();
        s.set_status("claude", "b", "Afventer", 4).unwrap();
        let r = s.set_status("claude", "c", "", 5).unwrap();
        assert_eq!(r, vec!["Afventer", "Venter på kunde", "I gang"]);
        let all = s.all_statuses().unwrap();
        assert_eq!(all.len(), 6);
        assert_eq!(all[5], "Venter på kunde");
        s.forget_status("Venter på kunde").unwrap();
        assert_eq!(s.all_statuses().unwrap().len(), 5);
    }

    #[test]
    fn boxes_crud() {
        let mut s = Store::open_in_memory().unwrap();
        let id = s
            .upsert_box(&BoardBox { id: 0, name: "Ny".into(), tag: "X".into(), x: 1.0, y: 2.0, w: 300.0, h: 200.0 })
            .unwrap();
        let mut b = s.boxes().unwrap().into_iter().find(|b| b.id == id).unwrap();
        b.x = 50.0;
        s.save_boxes(&[b.clone()]).unwrap();
        b.name = "Omdøbt".into();
        s.upsert_box(&b).unwrap();
        let got = s.boxes().unwrap().into_iter().find(|b| b.id == id).unwrap();
        assert_eq!((got.x, got.name.as_str()), (50.0, "Omdøbt"));
        s.delete_box(id).unwrap();
        assert_eq!(s.boxes().unwrap().len(), 3);
    }

    #[test]
    fn settings() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.setting("theme").unwrap(), None);
        s.set_setting("theme", "dark").unwrap();
        s.set_setting("theme", "light").unwrap();
        assert_eq!(s.setting("theme").unwrap().as_deref(), Some("light"));
    }
}
