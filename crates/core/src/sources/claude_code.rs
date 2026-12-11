//! Claude Code: `~/.claude/projects/<project>/<session>.jsonl`, plus the
//! metadata the Claude desktop app keeps for chats started there.

use super::text::{last_str_field, last_timestamp, read_head, read_tail, str_field, str_field_from, title_from_text};
use super::text::iso_from_ms;
use super::{mtime_ms, now_ms, RenameOutcome, ScanOptions, Session, SessionSource};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const HEAD: u64 = 64 * 1024;
const HEAD_MAX: u64 = 1024 * 1024;
const TAIL: u64 = 256 * 1024;

pub struct ClaudeCode {
    projects: PathBuf,
    desktop_roots: Vec<PathBuf>,
    files: HashMap<PathBuf, (u64, i64, FileInfo)>,
    /// Session id → transcript, from the last scan.
    transcripts: HashMap<String, PathBuf>,
    /// Session id → (desktop metadata file, the app's data folder), from the last scan.
    desktop_files: HashMap<String, (PathBuf, PathBuf)>,
    /// Tests only: pretend the desktop app is or is not running.
    running_override: Option<bool>,
    /// Titles already written to transcript and sidecar while the desktop
    /// app was running, so waiting renames are not appended again and again.
    early: HashMap<String, String>,
}

#[derive(Debug, Clone, Default)]
struct FileInfo {
    cwd: Option<String>,
    desktop: bool,
    first_message: Option<String>,
    title: Option<String>,
    /// Latest message time in the transcript.
    last: Option<i64>,
}

#[derive(Debug, Clone, Default)]
struct DesktopMeta {
    title: Option<String>,
    cwd: Option<String>,
    last_active: i64,
    archived: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DesktopFile {
    session_id: Option<String>,
    cli_session_id: Option<String>,
    title: Option<String>,
    cwd: Option<String>,
    origin_cwd: Option<String>,
    last_activity_at: Option<f64>,
    created_at: Option<f64>,
    #[serde(default)]
    is_archived: bool,
}

#[derive(Default)]
struct DesktopIndex {
    /// Keyed by the CLI session id (the JSONL file stem).
    by_cli: HashMap<String, DesktopMeta>,
    /// Desktop ids (`<uuid>` of `local_<uuid>`) and CLI ids that are deleted.
    deleted: HashSet<String>,
    /// Any desktop metadata found at all.
    present: bool,
    /// CLI id → (metadata file, the app's data folder).
    files: HashMap<String, (PathBuf, PathBuf)>,
}

impl ClaudeCode {
    pub fn new(projects: PathBuf, desktop_roots: Vec<PathBuf>) -> Self {
        Self {
            projects,
            desktop_roots,
            files: HashMap::new(),
            transcripts: HashMap::new(),
            desktop_files: HashMap::new(),
            running_override: None,
            early: HashMap::new(),
        }
    }

    /// Tests: treat the Claude desktop app as running (`Some(true)`), closed
    /// (`Some(false)`), or detect it (`None`).
    pub fn set_app_running_override(&mut self, running: Option<bool>) {
        self.running_override = running;
    }

    fn app_running(&self, app_dir: &Path) -> bool {
        self.running_override.unwrap_or_else(|| desktop_app_running(app_dir))
    }

    /// `~/.claude/projects` (or `$CLAUDE_CONFIG_DIR/projects`) and the
    /// desktop app's data folders for this platform.
    pub fn from_env() -> Self {
        let home = dirs::home_dir().unwrap_or_default();
        let config = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude"));
        let mut roots = Vec::new();
        if let Some(local) = dirs::data_local_dir() {
            roots.push(local.join("Claude-Data"));
        }
        if let Some(data) = dirs::data_dir() {
            roots.push(data.join("Claude").join("claude-code-sessions"));
        }
        if let Some(cfg) = dirs::config_dir() {
            roots.push(cfg.join("Claude").join("claude-code-sessions"));
        }
        roots.dedup();
        Self::new(config.join("projects"), roots)
    }

    fn desktop_index(&self) -> DesktopIndex {
        let mut idx = DesktopIndex::default();
        let mut archived_ids = HashSet::new();
        let mut entries: Vec<(String, DesktopFile, PathBuf, PathBuf)> = Vec::new();
        for root in self.desktop_dirs() {
            // The app's data folder holds its single-instance lock.
            let app_dir = root.parent().map(Path::to_path_buf).unwrap_or_default();
            walk(&root, 3, &mut |path, name| {
                if let Some(rest) = name.strip_prefix("local_") {
                    if let Some(uuid) = rest.strip_suffix(".json") {
                        if let Some(f) = fs::read(path).ok().and_then(|b| serde_json::from_slice::<DesktopFile>(&b).ok()) {
                            entries.push((uuid.to_string(), f, path.to_path_buf(), app_dir.clone()));
                        }
                    }
                } else if let Some(uuid) = name.strip_prefix("deleted_") {
                    idx.deleted.insert(uuid.to_string());
                } else if name == "archived-sessions.idx" {
                    if let Ok(b) = fs::read(path) {
                        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) {
                            for id in v["archived"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                                archived_ids.insert(id.trim_start_matches("local_").to_string());
                            }
                        }
                    }
                }
            });
        }
        idx.present = !entries.is_empty();
        for (uuid, f, path, app_dir) in entries {
            let desktop_id = f
                .session_id
                .as_deref()
                .map(|s| s.trim_start_matches("local_").to_string())
                .unwrap_or(uuid);
            let cli = f.cli_session_id.clone().unwrap_or_else(|| desktop_id.clone());
            if idx.deleted.contains(&desktop_id) {
                idx.deleted.insert(cli);
                continue;
            }
            let meta = DesktopMeta {
                title: f.title.filter(|t| !t.trim().is_empty()),
                cwd: f.cwd.or(f.origin_cwd),
                last_active: f.last_activity_at.or(f.created_at).unwrap_or(0.0) as i64,
                archived: f.is_archived || archived_ids.contains(&desktop_id),
            };
            idx.files.insert(cli.clone(), (path, app_dir));
            idx.by_cli.insert(cli, meta);
        }
        idx
    }

    /// The desktop app's `claude-code-sessions` folders.
    fn desktop_dirs(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for r in &self.desktop_roots {
            if r.ends_with("claude-code-sessions") {
                out.push(r.clone());
                continue;
            }
            // <root>/<profile>/claude-code-sessions
            walk_dirs(r, 0, &mut |p| {
                let c = p.join("claude-code-sessions");
                if c.is_dir() {
                    out.push(c);
                }
            });
        }
        out.retain(|p| p.is_dir());
        out.sort();
        out.dedup();
        out
    }

    fn file_info(&mut self, path: &Path, len: u64, mtime: i64) -> FileInfo {
        if let Some((l, m, info)) = self.files.get(path) {
            if *l == len && *m == mtime {
                return info.clone();
            }
        }
        let info = parse_file(path, len);
        self.files.insert(path.to_path_buf(), (len, mtime, info.clone()));
        info
    }
}

fn parse_file(path: &Path, len: u64) -> FileInfo {
    let mut info = FileInfo::default();
    let mut head_len = HEAD;
    loop {
        let head = read_head(path, head_len).unwrap_or_default();
        info.cwd = str_field(&head, "cwd");
        info.desktop = str_field(&head, "entrypoint").is_some_and(|e| e == "claude-desktop");
        info.first_message = first_user_message(&head);
        if info.cwd.is_some() || head_len >= HEAD_MAX || head_len >= len {
            break;
        }
        head_len *= 4;
    }
    let tail = if len <= TAIL { read_head(path, TAIL) } else { read_tail(path, TAIL) }.unwrap_or_default();
    info.title = last_str_field(&tail, "customTitle").or_else(|| {
        // Older transcripts: {"type":"summary","summary":"..."}
        let i = tail.rfind("\"type\":\"summary\"")?;
        let line_end = tail[i..].find('\n').map_or(tail.len(), |e| i + e);
        let line_start = tail[..i].rfind('\n').map_or(0, |s| s + 1);
        str_field(&tail[line_start..line_end], "summary")
    });
    if info.cwd.is_none() {
        info.cwd = last_str_field(&tail, "cwd");
    }
    info.last = last_timestamp(&tail);
    info
}

/// Text of the first real user message in a piece of a transcript.
fn first_user_message(head: &str) -> Option<String> {
    for line in head.lines() {
        if !line.contains("\"type\":\"user\"") || line.contains("\"isMeta\":true") {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            let content = &v["message"]["content"];
            let text = match content {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Array(parts) => parts
                    .iter()
                    .find(|p| p["type"] == "text")
                    .and_then(|p| p["text"].as_str().map(str::to_string)),
                _ => None,
            };
            if let Some(t) = text.as_deref().and_then(title_from_text) {
                return Some(t);
            }
            continue;
        }
        // A line cut off at the end of the head.
        let at = line.find("\"message\"").unwrap_or(0);
        if let Some((t, _)) = str_field_from(line, "content", at) {
            if let Some(t) = title_from_text(&t) {
                return Some(t);
            }
        }
    }
    None
}

impl SessionSource for ClaudeCode {
    fn kind(&self) -> &'static str {
        "claude"
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        let mut roots = vec![self.projects.clone()];
        roots.extend(self.desktop_dirs());
        roots.retain(|p| p.is_dir());
        roots
    }

    fn scan(&mut self, opts: &ScanOptions) -> Vec<Session> {
        let desktop = self.desktop_index();
        self.desktop_files = desktop.files.clone();
        self.transcripts.clear();
        let mut out = Vec::new();
        let mut seen_files = HashSet::new();
        let mut found_ids = HashSet::new();

        let projects = match fs::read_dir(&self.projects) {
            Ok(r) => r.flatten().collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        };
        for project in projects {
            let Ok(entries) = fs::read_dir(project.path()) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    continue;
                }
                let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
                let Ok(meta) = entry.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                seen_files.insert(path.clone());
                let mtime = mtime_ms(&meta);
                let info = self.file_info(&path, meta.len(), mtime);
                let dir = path.with_extension("");
                let released = path.with_extension("desktop-released.json").exists();
                let dm = desktop.by_cli.get(&id);

                let title = dm
                    .and_then(|d| d.title.clone())
                    .or(info.title.clone())
                    .or_else(|| sidecar_title(&dir))
                    .or(info.first_message.clone())
                    .unwrap_or_else(|| "Unavngiven session".to_string());
                // The desktop app touches transcripts when it opens them, so the
                // file time is only a fallback for the newest message's time.
                let last_active = info.last.unwrap_or(mtime).max(dm.map_or(0, |d| d.last_active));
                let deleted = released || desktop.deleted.contains(&id);
                let archived = deleted
                    || match dm {
                        Some(d) => d.archived,
                        // A desktop chat the app no longer lists has been cleared away.
                        None if info.desktop && desktop.present => true,
                        None => opts.is_stale(last_active),
                    };
                found_ids.insert(id.clone());
                self.transcripts.insert(id.clone(), path.clone());
                out.push(Session {
                    id,
                    source: "claude",
                    title,
                    project: info.cwd.clone().or_else(|| dm.and_then(|d| d.cwd.clone())),
                    last_active,
                    archived,
                });
            }
        }
        // Desktop chats that have no transcript yet.
        for (id, d) in &desktop.by_cli {
            if found_ids.contains(id) || desktop.deleted.contains(id) {
                continue;
            }
            out.push(Session {
                id: id.clone(),
                source: "claude",
                title: d.title.clone().unwrap_or_else(|| "Ny chat".to_string()),
                project: d.cwd.clone(),
                last_active: d.last_active,
                archived: d.archived,
            });
        }
        self.files.retain(|p, _| seen_files.contains(p));
        out
    }

    /// Renames the way a terminal `/rename` does: a `custom-title` line in
    /// the transcript and `custom-title.json` with `by: "user"`, which the
    /// Claude engine and (where Anthropic has it switched on) the desktop
    /// app adopt while running. The desktop app's own metadata is written
    /// only once the app is closed, since it overwrites it from memory.
    fn rename(&mut self, id: &str, title: &str) -> io::Result<RenameOutcome> {
        let desktop = self.desktop_files.get(id).cloned();
        let running = desktop.as_ref().is_some_and(|(_, dir)| self.app_running(dir));
        if running && self.early.get(id).is_some_and(|t| t == title) {
            return Ok(RenameOutcome::Deferred("Claude-appen kører"));
        }
        let mut done = false;
        if let Some(t) = self.transcripts.get(id).cloned() {
            append_title(&t, id, title)?;
            let dir = t.with_extension("");
            if dir.is_dir() || desktop.is_some() {
                fs::create_dir_all(&dir)?;
                let side = serde_json::json!({ "customTitle": title, "by": "user", "at": iso_from_ms(now_ms()) });
                write_atomic(&dir.join("custom-title.json"), side.to_string().as_bytes())?;
            }
            done = true;
        }
        if running {
            self.early.insert(id.to_string(), title.to_string());
            return Ok(RenameOutcome::Deferred("Claude-appen kører"));
        }
        self.early.remove(id);
        if let Some((file, _)) = &desktop {
            write_desktop_title(file, title)?;
            done = true;
        }
        Ok(if done { RenameOutcome::Applied } else { RenameOutcome::Unsupported })
    }
}

/// Is the Claude desktop app running? It holds `lockfile` in its data folder
/// open without sharing (Windows) or keeps a `SingletonLock` link (macOS, Linux).
fn desktop_app_running(app_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let lock = app_dir.join("lockfile");
        if !lock.exists() {
            return false;
        }
        // ERROR_SHARING_VIOLATION, or anything else that keeps us out: assume running.
        fs::OpenOptions::new().read(true).share_mode(0).open(&lock).is_err()
    }
    #[cfg(not(windows))]
    {
        fs::symlink_metadata(app_dir.join("SingletonLock")).is_ok()
    }
}

/// Sets `title` in a desktop metadata file, keeping every other field.
fn write_desktop_title(file: &Path, title: &str) -> io::Result<()> {
    let bytes = fs::read(file)?;
    let mut v: serde_json::Value = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    let obj = v.as_object_mut().ok_or_else(|| io::Error::other("desktop metadata is not an object"))?;
    obj.insert("title".into(), serde_json::Value::String(title.to_string()));
    let text = serde_json::to_string_pretty(&v).map_err(io::Error::other)?;
    write_atomic(file, text.as_bytes())
}

/// Appends a `custom-title` line, starting on a fresh line.
fn append_title(transcript: &Path, id: &str, title: &str) -> io::Result<()> {
    let mut f = fs::OpenOptions::new().read(true).append(true).open(transcript)?;
    let len = f.metadata()?.len();
    let mut line = String::new();
    if len > 0 {
        let mut last = [0u8; 1];
        f.seek(SeekFrom::Start(len - 1))?;
        f.read_exact(&mut last)?;
        if last[0] != b'\n' {
            line.push('\n');
        }
    }
    line.push_str(&serde_json::json!({ "type": "custom-title", "customTitle": title, "sessionId": id }).to_string());
    line.push('\n');
    // One write, so a concurrent writer cannot split the line.
    f.write_all(line.as_bytes())
}

/// Writes a whole file via a temporary file and a rename.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("porden-tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn sidecar_title(dir: &Path) -> Option<String> {
    let b = fs::read(dir.join("custom-title.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&b).ok()?;
    v["customTitle"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_string)
}

/// Calls `f(path, file_name)` for every file under `root`, `depth` levels down.
fn walk(root: &Path, depth: u32, f: &mut dyn FnMut(&Path, &str)) {
    let Ok(rd) = fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_dir() {
            if depth > 0 {
                walk(&p, depth - 1, f);
            }
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            f(&p, name);
        }
    }
}

fn walk_dirs(root: &Path, depth: u32, f: &mut dyn FnMut(&Path)) {
    let Ok(rd) = fs::read_dir(root) else { return };
    for e in rd.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            let p = e.path();
            f(&p);
            if depth > 0 {
                walk_dirs(&p, depth - 1, f);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_message_from_cut_line() {
        let head = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Ret den flaky test i ci og";
        assert_eq!(first_user_message(head).as_deref(), Some("Ret den flaky test i ci og"));
    }

    #[cfg(windows)]
    #[test]
    fn detects_running_app_by_lockfile() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        assert!(!desktop_app_running(dir.path()), "no lockfile");
        let lock = dir.path().join("lockfile");
        fs::write(&lock, b"").unwrap();
        assert!(!desktop_app_running(dir.path()), "stale lockfile after the app quit");
        let held = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&lock).unwrap();
        assert!(desktop_app_running(dir.path()), "held like the running app does");
        drop(held);
        assert!(!desktop_app_running(dir.path()));
    }

    #[test]
    fn appends_on_a_fresh_line() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().join("s.jsonl");
        fs::write(&t, "{\"a\":1}").unwrap(); // no trailing newline
        append_title(&t, "s", "Ny").unwrap();
        let text = fs::read_to_string(&t).unwrap();
        assert_eq!(text, "{\"a\":1}\n{\"type\":\"custom-title\",\"customTitle\":\"Ny\",\"sessionId\":\"s\"}\n");
    }

    #[test]
    fn first_message_skips_meta() {
        let head = concat!(
            "{\"type\":\"user\",\"isMeta\":true,\"message\":{\"content\":\"caveat\"}}\n",
            "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Hej\"}]}}\n"
        );
        assert_eq!(first_user_message(head).as_deref(), Some("Hej"));
    }
}
