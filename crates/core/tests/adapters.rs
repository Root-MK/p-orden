//! Both adapters against anonymised fixture files.
//!
//! Fixtures are copied to a temporary folder first, so file times are fresh
//! and tests can add or remove files without touching the repository.

use porden_core::sources::claude_code::ClaudeCode;
use porden_core::sources::copilot::Copilot;
use porden_core::{open_sessions, ScanOptions, Session, SessionSource};
use std::fs;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            fs::copy(e.path(), &dest).unwrap();
        }
    }
}

/// 2026-12-10, a few days after the fixtures' message times.
const NOW: i64 = 1_796_900_000_000;

fn opts() -> ScanOptions {
    ScanOptions { stale_days: 30, now: NOW }
}

fn find<'a>(all: &'a [Session], id: &str) -> &'a Session {
    all.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} missing"))
}

fn claude() -> (tempfile::TempDir, ClaudeCode) {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixtures().join("claude"), tmp.path());
    let src = ClaudeCode::new(tmp.path().join("projects"), vec![tmp.path().join("desktop")]);
    (tmp, src)
}

fn id(c: char) -> String {
    let p = |n: usize| c.to_string().repeat(n);
    format!("{}-{}-{}-{}-{}", p(8), p(4), p(4), p(4), p(12))
}

#[test]
fn claude_reads_titles_and_paths() {
    let (_tmp, mut src) = claude();
    let all = src.scan(&opts());

    let s1 = find(&all, &id('1'));
    assert_eq!(s1.title, "Fix flaky CI-tests", "last custom-title wins");
    assert_eq!(s1.project.as_deref(), Some(r"C:\src\webapp"));
    assert_eq!(s1.source, "claude");
    assert!(!s1.archived);

    let s2 = find(&all, &id('2'));
    assert_eq!(s2.title, "Undersøg langsom opstart", "first user message");

    let s3 = find(&all, &id('3'));
    assert_eq!(s3.title, "Nyt filterpanel", "desktop title wins over transcript");
    assert!(!s3.archived);
    assert!(s3.last_active >= 1796935879433);
    assert_eq!(s1.last_active, 1_796_119_205_000, "newest message time, not the file time");

    assert_eq!(find(&all, &id('6')).title, "Dokumentér eksportformat");
    assert_eq!(find(&all, &id('6')).project.as_deref(), Some(r"C:\src\docs"));
    assert_eq!(find(&all, &id('7')).title, "Sidecar-titel");

    let no_transcript = find(&all, "88888888-8888-8888-8888-888888888888");
    assert_eq!(no_transcript.title, "Desktop-chat uden transskript");
    assert_eq!(no_transcript.project.as_deref(), Some(r"C:\src\services"));
    assert!(!no_transcript.archived);

    assert!(all.iter().all(|s| s.id != "agent-1"), "subagents are not sessions");
}

#[test]
fn claude_hides_archived_and_deleted() {
    let (_tmp, mut src) = claude();
    let all = src.scan(&opts());
    assert!(find(&all, &id('4')).archived, "desktop chat no longer listed by the app");
    assert!(find(&all, &id('5')).archived, "released by the desktop app");
    assert!(find(&all, "99999999-9999-9999-9999-999999999999").archived, "isArchived");
    assert!(find(&all, "10101010-1010-1010-1010-101010101010").archived, "archived-sessions.idx");
    assert!(all.iter().all(|s| s.id != "12121212-1212-1212-1212-121212121212"), "deleted_ marker");

    let mut sources: Vec<Box<dyn SessionSource>> = vec![Box::new(src)];
    let open: Vec<String> = open_sessions(&mut sources, &opts()).into_iter().map(|s| s.id).collect();
    assert_eq!(open.len(), 6, "{open:?}");
}

#[test]
fn claude_without_desktop_app_treats_desktop_transcripts_as_open() {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixtures().join("claude").join("projects"), &tmp.path().join("projects"));
    let mut src = ClaudeCode::new(tmp.path().join("projects"), vec![tmp.path().join("nothing")]);
    let all = src.scan(&opts());
    assert!(!find(&all, &id('4')).archived);
    assert_eq!(find(&all, &id('3')).title, "Titel i transskript");
}

#[test]
fn claude_stale_cli_sessions_close() {
    let (_tmp, mut src) = claude();
    // The fixture's last message is 2026-12-01; 31 days after that it is stale.
    let later = ScanOptions { stale_days: 30, now: 1_796_119_205_000 + 31 * 86_400_000 };
    let all = src.scan(&later);
    assert!(find(&all, &id('1')).archived, "CLI session idle for 31 days");
    let off = ScanOptions { stale_days: 0, ..later };
    assert!(!src.scan(&off).iter().find(|s| s.id == id('1')).unwrap().archived);
}

#[test]
fn claude_follows_changes() {
    let (tmp, mut src) = claude();
    assert!(!find(&src.scan(&opts()), &id('2')).archived);

    let p = tmp.path().join("projects").join("C--src-webapp").join(format!("{}.jsonl", id('2')));
    let mut text = fs::read_to_string(&p).unwrap();
    text.push_str("{\"type\":\"custom-title\",\"customTitle\":\"Ny titel\"}\n");
    fs::write(&p, text).unwrap();
    assert_eq!(find(&src.scan(&opts()), &id('2')).title, "Ny titel");

    fs::remove_file(&p).unwrap();
    assert!(src.scan(&opts()).iter().all(|s| s.id != id('2')), "removed file disappears");

    let local = tmp.path().join("desktop/claude_profile/claude-code-sessions/acct/org/local_aaaaaaaa-0000-0000-0000-000000000001.json");
    let v = fs::read_to_string(&local).unwrap().replace("\"isArchived\": false", "\"isArchived\": true");
    fs::write(&local, v).unwrap();
    assert!(find(&src.scan(&opts()), &id('3')).archived, "archived in the desktop app");
}

#[test]
fn claude_watch_roots_exist() {
    let (tmp, src) = claude();
    let roots = src.watch_roots();
    assert_eq!(roots.len(), 2);
    assert!(roots[1].starts_with(tmp.path().join("desktop")));
    assert!(roots[1].ends_with("claude-code-sessions"));
}

// ---- Copilot ----

fn cid(n: u8) -> String {
    format!("c000000{n}-0000-4000-8000-00000000000{n}")
}

fn copilot() -> (tempfile::TempDir, Copilot) {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixtures().join("copilot"), tmp.path());
    let src = Copilot::new(tmp.path().to_path_buf());
    (tmp, src)
}

fn make_store(home: &Path) {
    let c = rusqlite::Connection::open(home.join("session-store.db")).unwrap();
    c.execute_batch(&format!(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, cwd TEXT, repository TEXT, host_type TEXT, branch TEXT, summary TEXT, created_at TEXT, updated_at TEXT);
         INSERT INTO sessions (id, cwd, summary) VALUES ('{}', '/home/dev/src/platform', 'Opgradér til .NET 9');
         INSERT INTO sessions (id, cwd, summary) VALUES ('c0000009-gone', '/x', 'Mappen er væk');",
        cid(6)
    ))
    .unwrap();
}

#[test]
fn copilot_reads_titles_and_paths() {
    let (_tmp, mut src) = copilot();
    let all = src.scan(&opts());

    let s1 = find(&all, &cid(1));
    assert_eq!(s1.title, "Refaktor import-pipeline", "workspace.yaml name");
    assert_eq!(s1.project.as_deref(), Some("/home/dev/src/services"), "workspace cwd wins over session.start");
    assert_eq!(s1.source, "copilot");
    assert_eq!(s1.last_active, 1_796_119_200_000, "newest event time");

    let s2 = find(&all, &cid(2));
    assert_eq!(s2.title, "Opdatér README med", "first user.message");
    assert_eq!(s2.project.as_deref(), Some("/home/dev/src/webapp"), "session.start context.cwd");

    assert!(all.iter().all(|s| s.id != cid(3)), "unused folder with only workspace.yaml");
    assert!(find(&all, &cid(4)).archived);

    let legacy = find(&all, &cid(5));
    assert_eq!(legacy.title, "Gammelt fladt format");
    assert_eq!(legacy.project.as_deref(), Some("/home/dev/legacy"));

    assert_eq!(find(&all, &cid(6)).title, "opgrader", "no store: first message");
}

#[test]
fn copilot_uses_session_store() {
    let (tmp, mut src) = copilot();
    make_store(tmp.path());
    let all = src.scan(&opts());
    assert_eq!(find(&all, &cid(6)).title, "Opgradér til .NET 9");
    assert!(all.iter().all(|s| s.id != "c0000009-gone"), "store rows without a folder are not shown");
}

#[test]
fn copilot_follows_changes() {
    let (tmp, mut src) = copilot();
    assert!(src.scan(&opts()).iter().any(|s| s.id == cid(2)));
    let ws = tmp.path().join("session-state").join(cid(2)).join("workspace.yaml");
    fs::write(&ws, "name: Omdøbt i Copilot\n").unwrap();
    assert_eq!(find(&src.scan(&opts()), &cid(2)).title, "Omdøbt i Copilot");
    fs::remove_dir_all(tmp.path().join("session-state").join(cid(2))).unwrap();
    assert!(src.scan(&opts()).iter().all(|s| s.id != cid(2)), "deleted folder disappears");
}

#[test]
fn copilot_missing_home_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let mut src = Copilot::new(tmp.path().join("nope"));
    assert!(src.scan(&opts()).is_empty());
    assert!(src.watch_roots().is_empty());
}
