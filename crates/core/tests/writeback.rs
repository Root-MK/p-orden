//! Writing box tags back into the sources' titles, end to end against
//! copies of the fixtures.

use porden_core::sources::claude_code::ClaudeCode;
use porden_core::sources::copilot::Copilot;
use porden_core::writeback::{display_titles, reconcile, MIN_REWRITE_MS};
use porden_core::{open_sessions, BoardBox, CardTag, ScanOptions, Session, SessionSource, Store};
use std::fs;
use std::path::{Path, PathBuf};

const NOW: i64 = 1_796_900_000_000;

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

struct World {
    tmp: tempfile::TempDir,
    sources: Vec<Box<dyn SessionSource>>,
    store: Store,
    now: i64,
}

const CLI: &str = "11111111-1111-1111-1111-111111111111";
const DESKTOP: &str = "33333333-3333-3333-3333-333333333333";
const COPILOT: &str = "c0000001-0000-4000-8000-000000000001";
const COPILOT_BUSY: &str = "c0000006-0000-4000-8000-000000000006";

impl World {
    fn new(desktop_running: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        copy_dir(&fixtures().join("claude"), &tmp.path().join("claude"));
        copy_dir(&fixtures().join("copilot"), &tmp.path().join("copilot"));
        let copilot = Copilot::new(tmp.path().join("copilot"));
        let store = Store::open_in_memory().unwrap();
        store
            .upsert_box(&BoardBox { id: 0, name: "Til review".into(), tag: "REVIEW".into(), x: 0.0, y: 0.0, w: 1.0, h: 1.0 })
            .unwrap();
        let mut w = Self { tmp, sources: vec![Box::new(copilot)], store, now: NOW };
        w.sources.insert(0, Box::new(ClaudeCode::new(PathBuf::new(), vec![])));
        w.desktop_running(desktop_running);
        w
    }

    fn scan(&mut self) -> Vec<Session> {
        open_sessions(&mut self.sources, &ScanOptions { stale_days: 0, now: self.now })
    }

    fn raw(&mut self, id: &str) -> String {
        self.scan().into_iter().find(|s| s.id == id).unwrap().title
    }

    fn shown(&mut self, id: &str) -> String {
        let mut all = self.scan();
        display_titles(&mut all, &self.store).unwrap();
        all.into_iter().find(|s| s.id == id).unwrap().title
    }

    fn tags(&mut self, tags: &[(&str, &str, &str)]) {
        let list: Vec<CardTag> = tags
            .iter()
            .map(|(s, i, t)| CardTag { source: s.to_string(), id: i.to_string(), tag: t.to_string() })
            .collect();
        self.store.set_box_tags(&list).unwrap();
    }

    fn sync(&mut self, enabled: bool) -> porden_core::writeback::Report {
        // Each pass is a while later, past the rewrite guard.
        self.now += MIN_REWRITE_MS + 1;
        let open = self.scan();
        reconcile(&mut self.sources, &open, &self.store, enabled, self.now).unwrap()
    }

    /// Swaps in a Claude source that sees the desktop app as running or closed.
    fn desktop_running(&mut self, running: bool) {
        let mut c = ClaudeCode::new(self.path("claude/projects"), vec![self.path("claude/desktop")]);
        c.set_app_running_override(Some(running));
        self.sources[0] = Box::new(c);
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.tmp.path().join(rel)
    }
}

#[test]
fn off_by_default_touches_nothing() {
    let mut w = World::new(false);
    w.tags(&[("claude", CLI, "AFVENTER")]);
    let before = fs::read(w.path(&format!("claude/projects/C--src-webapp/{CLI}.jsonl"))).unwrap();
    let r = w.sync(false);
    assert_eq!(r.written, 0);
    assert_eq!(before, fs::read(w.path(&format!("claude/projects/C--src-webapp/{CLI}.jsonl"))).unwrap());
}

#[test]
fn claude_cli_tag_added_replaced_and_removed() {
    let mut w = World::new(false);
    let transcript = w.path(&format!("claude/projects/C--src-webapp/{CLI}.jsonl"));
    let lines_before = fs::read_to_string(&transcript).unwrap().lines().count();

    w.tags(&[("claude", CLI, "AFVENTER")]);
    assert_eq!(w.sync(true).written, 1);
    assert_eq!(w.raw(CLI), "[AFVENTER] Fix flaky CI-tests");
    assert_eq!(w.shown(CLI), "Fix flaky CI-tests", "the board shows the title without the prefix");
    let text = fs::read_to_string(&transcript).unwrap();
    assert_eq!(text.lines().count(), lines_before + 1, "one line appended, nothing else changed");
    assert!(text.lines().all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok()));

    // Stable: a second pass writes nothing.
    assert_eq!(w.sync(true).written, 0);

    // Moved to another tagged box: the prefix is replaced, not stacked.
    w.tags(&[("claude", CLI, "REVIEW")]);
    w.sync(true);
    assert_eq!(w.raw(CLI), "[REVIEW] Fix flaky CI-tests");

    // Dragged out of all boxes: back to the plain title.
    w.tags(&[]);
    w.sync(true);
    assert_eq!(w.raw(CLI), "Fix flaky CI-tests");
}

#[test]
fn rename_in_the_tool_is_kept() {
    let mut w = World::new(false);
    w.tags(&[("claude", CLI, "AFVENTER")]);
    w.sync(true);
    // The user renames the chat in Claude (which writes the same kind of line).
    let transcript = w.path(&format!("claude/projects/C--src-webapp/{CLI}.jsonl"));
    let mut text = fs::read_to_string(&transcript).unwrap();
    text.push_str("{\"type\":\"custom-title\",\"customTitle\":\"Helt nyt navn\"}\n");
    fs::write(&transcript, text).unwrap();
    w.sync(true);
    assert_eq!(w.raw(CLI), "[AFVENTER] Helt nyt navn");
}

#[test]
fn own_brackets_are_left_alone() {
    let mut w = World::new(false);
    let transcript = w.path(&format!("claude/projects/C--src-webapp/{CLI}.jsonl"));
    let mut text = fs::read_to_string(&transcript).unwrap();
    text.push_str("{\"type\":\"custom-title\",\"customTitle\":\"[wip] Fix\"}\n");
    fs::write(&transcript, text).unwrap();
    w.tags(&[("claude", CLI, "AFVENTER")]);
    w.sync(true);
    assert_eq!(w.raw(CLI), "[AFVENTER] [wip] Fix");
    w.tags(&[]);
    w.sync(true);
    assert_eq!(w.raw(CLI), "[wip] Fix");
}

#[test]
fn claude_desktop_waits_for_the_app_to_close() {
    let mut w = World::new(true);
    let meta = w.path("claude/desktop/claude_profile/claude-code-sessions/acct/org/local_aaaaaaaa-0000-0000-0000-000000000001.json");
    let before = fs::read(&meta).unwrap();
    w.tags(&[("claude", DESKTOP, "AFVENTER")]);

    let r = w.sync(true);
    assert_eq!((r.written, r.pending), (0, 1));
    assert_eq!(fs::read(&meta).unwrap(), before, "the app's metadata waits while the app runs");
    assert_eq!(w.raw(DESKTOP), "Nyt filterpanel");
    // Transcript and sidecar are written at once, as a terminal /rename would.
    let transcript = w.path(&format!("claude/projects/C--src-webapp/{DESKTOP}.jsonl"));
    let lines = fs::read_to_string(&transcript).unwrap().lines().count();
    assert!(fs::read_to_string(&transcript).unwrap().ends_with("\"customTitle\":\"[AFVENTER] Nyt filterpanel\",\"sessionId\":\"33333333-3333-3333-3333-333333333333\"}\n"));
    let side = fs::read_to_string(w.path(&format!("claude/projects/C--src-webapp/{DESKTOP}/custom-title.json"))).unwrap();
    assert!(side.contains("\"by\":\"user\""), "{side}");
    // Waiting passes do not append again.
    assert_eq!(w.sync(true).pending, 1);
    assert_eq!(fs::read_to_string(&transcript).unwrap().lines().count(), lines);

    w.desktop_running(false);
    let r = w.sync(true);
    assert_eq!((r.written, r.pending), (1, 0));
    assert_eq!(w.raw(DESKTOP), "[AFVENTER] Nyt filterpanel");
    let v: serde_json::Value = serde_json::from_slice(&fs::read(&meta).unwrap()).unwrap();
    assert_eq!(v["title"], "[AFVENTER] Nyt filterpanel");
    assert_eq!(v["model"], "x", "other fields kept");
    assert_eq!(v.as_object().unwrap().keys().next().map(String::as_str), Some("sessionId"), "field order kept");
    let side = fs::read_to_string(w.path(&format!("claude/projects/C--src-webapp/{DESKTOP}/custom-title.json"))).unwrap();
    assert!(side.contains("[AFVENTER] Nyt filterpanel"));
    assert_eq!(w.shown(DESKTOP), "Nyt filterpanel");
}

#[test]
fn turning_it_off_cleans_up() {
    let mut w = World::new(false);
    w.tags(&[("claude", CLI, "AFVENTER"), ("copilot", COPILOT, "REVIEW")]);
    w.sync(true);
    assert_eq!(w.raw(COPILOT), "[REVIEW] Refaktor import-pipeline");
    let r = w.sync(false);
    assert_eq!(r.written, 2);
    assert_eq!(w.raw(CLI), "Fix flaky CI-tests");
    assert_eq!(w.raw(COPILOT), "Refaktor import-pipeline");
}

#[test]
fn copilot_yaml_and_busy_sessions() {
    let mut w = World::new(false);
    w.tags(&[("copilot", COPILOT, "AFVENTER"), ("copilot", COPILOT_BUSY, "AFVENTER")]);
    let r = w.sync(true);
    assert_eq!((r.written, r.pending), (1, 1), "c6 has an inuse lock");
    let yaml = fs::read_to_string(w.path(&format!("copilot/session-state/{COPILOT}/workspace.yaml"))).unwrap();
    assert!(yaml.contains("name: '[AFVENTER] Refaktor import-pipeline'"), "{yaml}");
    assert!(yaml.contains("repository: example/services"), "other keys kept");

    fs::remove_file(w.path(&format!("copilot/session-state/{COPILOT_BUSY}/inuse.1234.lock"))).unwrap();
    let r = w.sync(true);
    assert_eq!((r.written, r.pending), (1, 0));
    assert_eq!(w.raw(COPILOT_BUSY), "[AFVENTER] opgrader");
}

#[test]
fn rewrite_guard_stops_fights() {
    let mut w = World::new(false);
    w.tags(&[("claude", CLI, "AFVENTER")]);
    w.sync(true);
    // The tool writes its old title back right away.
    let transcript = w.path(&format!("claude/projects/C--src-webapp/{CLI}.jsonl"));
    let mut text = fs::read_to_string(&transcript).unwrap();
    text.push_str("{\"type\":\"custom-title\",\"customTitle\":\"Fix flaky CI-tests\"}\n");
    fs::write(&transcript, text).unwrap();
    let open = w.scan();
    let r = reconcile(&mut w.sources, &open, &w.store, true, w.now + 1000).unwrap();
    assert_eq!(r.written, 0, "not again within the guard time");
}

#[test]
fn quick_moves_are_written_at_once() {
    let mut w = World::new(false);
    w.tags(&[("claude", CLI, "AFVENTER")]);
    w.sync(true);
    // Moved to another box a second later: no waiting for the guard.
    w.tags(&[("claude", CLI, "REVIEW")]);
    let open = w.scan();
    let r = reconcile(&mut w.sources, &open, &w.store, true, w.now + 1000).unwrap();
    assert_eq!(r.written, 1);
    assert_eq!(w.raw(CLI), "[REVIEW] Fix flaky CI-tests");
}
