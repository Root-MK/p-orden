//! GitHub Copilot (CLI and desktop app): `~/.copilot/session-state/<id>/`
//! with `workspace.yaml` and `events.jsonl`, the older flat
//! `session-state/<id>.jsonl`, and the `session-store.db` index.

use super::text::{last_timestamp, read_head, read_tail, str_field, str_field_from, title_from_text};
use super::{mtime_ms, RenameOutcome, ScanOptions, Session, SessionSource};
use rusqlite::{Connection, OpenFlags};
use serde_yaml_ng::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const HEAD: u64 = 64 * 1024;

pub struct Copilot {
    home: PathBuf,
    cache: HashMap<PathBuf, (i64, u64, Parsed)>,
    store: Option<(i64, HashMap<String, StoreRow>)>,
}

#[derive(Debug, Clone, Default)]
struct Parsed {
    title: Option<String>,
    cwd: Option<String>,
    first_message: Option<String>,
    archived: bool,
    last: Option<i64>,
}

#[derive(Debug, Clone, Default)]
struct StoreRow {
    cwd: Option<String>,
    summary: Option<String>,
}

impl Copilot {
    pub fn new(home: PathBuf) -> Self {
        Self { home, cache: HashMap::new(), store: None }
    }

    /// `$COPILOT_HOME`, or `~/.copilot`.
    pub fn from_env() -> Self {
        let home = std::env::var_os("COPILOT_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".copilot"));
        Self::new(home)
    }

    fn state_dir(&self) -> PathBuf {
        self.home.join("session-state")
    }

    /// Rows of `session-store.db`, re-read only when the file changes.
    fn store_rows(&mut self) -> HashMap<String, StoreRow> {
        let db = self.home.join("session-store.db");
        let stamp = [db.clone(), PathBuf::from(format!("{}-wal", db.display()))]
            .iter()
            .filter_map(|p| fs::metadata(p).ok())
            .map(|m| mtime_ms(&m))
            .max();
        let Some(stamp) = stamp else {
            self.store = None;
            return HashMap::new();
        };
        if let Some((s, rows)) = &self.store {
            if *s == stamp {
                return rows.clone();
            }
        }
        let rows = read_store(&db).unwrap_or_default();
        self.store = Some((stamp, rows.clone()));
        rows
    }
}

fn read_store(db: &Path) -> rusqlite::Result<HashMap<String, StoreRow>> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(std::time::Duration::from_millis(200))?;
    let cols: HashSet<String> = conn
        .prepare("SELECT name FROM pragma_table_info('sessions')")?
        .query_map([], |r| r.get::<_, String>(0))?
        .flatten()
        .collect();
    if !cols.contains("id") {
        return Ok(HashMap::new());
    }
    let pick = |c: &str| if cols.contains(c) { c.to_string() } else { "NULL".to_string() };
    let sql = format!("SELECT id, {}, {} FROM sessions", pick("cwd"), pick("summary"));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                StoreRow { cwd: r.get::<_, Option<String>>(1)?, summary: r.get::<_, Option<String>>(2)? },
            ))
        })?
        .flatten()
        .collect();
    Ok(rows)
}

fn yaml_str(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

fn yaml_true(v: &Value, keys: &[&str]) -> bool {
    keys.iter().any(|k| matches!(v.get(*k), Some(Value::Bool(true))))
}

fn parse_workspace(path: &Path, p: &mut Parsed) {
    let Ok(text) = fs::read_to_string(path) else { return };
    let Ok(v) = serde_yaml_ng::from_str::<Value>(&text) else { return };
    p.title = yaml_str(&v, "name").or_else(|| yaml_str(&v, "summary"));
    p.cwd = yaml_str(&v, "cwd").or_else(|| yaml_str(&v, "git_root"));
    p.archived = yaml_true(&v, &["archived", "is_archived", "isArchived"]);
}

fn parse_events(path: &Path, p: &mut Parsed) {
    if let Some(tail) = read_tail(path, HEAD) {
        p.last = last_timestamp(&tail).max(p.last);
    }
    let Some(head) = read_head(path, HEAD) else { return };
    if p.cwd.is_none() {
        if let Some(i) = head.find("\"session.start\"") {
            let line_start = head[..i].rfind('\n').map_or(0, |s| s + 1);
            let line_end = head[i..].find('\n').map_or(head.len(), |e| i + e);
            p.cwd = str_field(&head[line_start..line_end], "cwd");
        }
    }
    if let Some(i) = head.find("\"user.message\"") {
        let line_start = head[..i].rfind('\n').map_or(0, |s| s + 1);
        let line = &head[line_start..];
        let line = &line[..line.find('\n').unwrap_or(line.len())];
        let at = line.find("\"data\"").unwrap_or(0);
        p.first_message = str_field_from(line, "content", at).and_then(|(t, _)| title_from_text(&t));
    }
}

/// Sets the top-level `name:` in a workspace.yaml text, keeping every other line.
pub fn set_yaml_name(text: &str, title: &str) -> String {
    let quoted = serde_yaml_ng::to_string(title).unwrap_or_else(|_| format!("{title:?}\n"));
    let line = format!("name: {}", quoted.trim_end());
    let mut out = Vec::new();
    let mut replaced = false;
    for l in text.lines() {
        if !replaced && (l.starts_with("name:") || l == "name") {
            out.push(line.clone());
            replaced = true;
        } else {
            out.push(l.to_string());
        }
    }
    if !replaced {
        out.push(line);
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

impl SessionSource for Copilot {
    fn kind(&self) -> &'static str {
        "copilot"
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        [self.state_dir()].into_iter().filter(|p| p.is_dir()).collect()
    }

    fn scan(&mut self, opts: &ScanOptions) -> Vec<Session> {
        let store = self.store_rows();
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let Ok(rd) = fs::read_dir(self.state_dir()) else {
            self.cache.clear();
            return out;
        };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(meta) = e.metadata() else { continue };
            let (id, files): (String, Vec<PathBuf>) = if meta.is_dir() {
                let ws = path.join("workspace.yaml");
                let ev = path.join("events.jsonl");
                if !ws.exists() && !ev.exists() {
                    continue;
                }
                (e.file_name().to_string_lossy().into_owned(), vec![ws, ev])
            } else if path.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
                // A folder with the same id is the newer layout and wins.
                if path.with_extension("").is_dir() {
                    continue;
                }
                (stem.to_string(), vec![path.clone()])
            } else {
                continue;
            };
            let stats: Vec<(i64, u64)> = files
                .iter()
                .map(|f| fs::metadata(f).map(|m| (mtime_ms(&m), m.len())).unwrap_or((0, 0)))
                .collect();
            let last_active = stats.iter().map(|s| s.0).max().unwrap_or(0).max(mtime_ms(&meta));
            let size: u64 = stats.iter().map(|s| s.1).sum();
            seen.insert(path.clone());
            let parsed = match self.cache.get(&path) {
                Some((m, s, p)) if *m == last_active && *s == size => p.clone(),
                _ => {
                    let mut p = Parsed::default();
                    for f in &files {
                        if f.extension().and_then(|x| x.to_str()) == Some("yaml") {
                            parse_workspace(f, &mut p);
                        } else {
                            parse_events(f, &mut p);
                        }
                    }
                    self.cache.insert(path.clone(), (last_active, size, p.clone()));
                    p
                }
            };
            // A folder with only workspace.yaml and nothing in it was never used.
            let has_events = files.iter().any(|f| f.extension().and_then(|x| x.to_str()) == Some("jsonl") && f.exists());
            let row = store.get(&id);
            if !has_events && parsed.title.is_none() && row.and_then(|r| r.summary.as_ref()).is_none() {
                continue;
            }
            let title = parsed
                .title
                .clone()
                .or_else(|| row.and_then(|r| r.summary.clone()).filter(|s| !s.trim().is_empty()).map(|s| title_from_text(&s).unwrap_or(s)))
                .or(parsed.first_message.clone())
                .unwrap_or_else(|| "New session".to_string());
            out.push(Session {
                id,
                source: "copilot",
                title,
                project: parsed.cwd.clone().or_else(|| row.and_then(|r| r.cwd.clone())),
                last_active: parsed.last.unwrap_or(last_active),
                archived: parsed.archived || opts.is_stale(parsed.last.unwrap_or(last_active)),
            });
        }
        self.cache.retain(|p, _| seen.contains(p));
        out
    }

    /// Writes `name:` in the session's workspace.yaml. A session in use
    /// (`inuse.<pid>.lock`) waits, since Copilot would write its own copy.
    fn rename(&mut self, id: &str, title: &str) -> io::Result<RenameOutcome> {
        let dir = self.state_dir().join(id);
        let ws = dir.join("workspace.yaml");
        if !dir.is_dir() || id.contains(['/', '\\']) || id.contains("..") {
            return Ok(RenameOutcome::Unsupported);
        }
        let in_use = fs::read_dir(&dir)?
            .flatten()
            .any(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("inuse.") && n.ends_with(".lock")));
        if in_use {
            return Ok(RenameOutcome::Deferred("Copilot-sessionen er i brug"));
        }
        let text = fs::read_to_string(&ws).unwrap_or_default();
        let next = set_yaml_name(&text, title);
        let tmp = ws.with_extension("porden-tmp");
        fs::write(&tmp, next)?;
        fs::rename(&tmp, &ws)?;
        Ok(RenameOutcome::Applied)
    }
}

#[cfg(test)]
mod tests {
    use super::set_yaml_name;

    #[test]
    fn yaml_name_replaced_or_added() {
        assert_eq!(set_yaml_name("id: x\nname: Old\ncwd: /a\n", "[AFVENTER] Old"), "id: x\nname: '[AFVENTER] Old'\ncwd: /a\n");
        assert_eq!(set_yaml_name("id: x\n", "Ny"), "id: x\nname: Ny\n");
        assert_eq!(set_yaml_name("", "a: b"), "name: 'a: b'\n");
        // Only the top-level key, not an indented one.
        assert_eq!(set_yaml_name("ctx:\n  name: inner\n", "T"), "ctx:\n  name: inner\nname: T\n");
    }
}
