//! Writing box tags into the sources' own session titles (opt-in).
//!
//! The board decides which box tag each card carries; this module makes the
//! source title match: `"[AFVENTER] Lore planner"` while the card is in the
//! box, `"Lore planner"` again once it leaves. The base title always comes
//! from the source, so a rename made in Claude or Copilot is kept and gets
//! the tag back.

use crate::sources::{RenameOutcome, Session, SessionSource};
use crate::store::{Store, TitleState};
use crate::tags;
use std::collections::HashMap;

/// Do not write the same title again within this time. Guards against a tool
/// that keeps writing its own copy of the old title back. A different title
/// (the card moved to another box) is written at once.
pub const MIN_REWRITE_MS: i64 = 15_000;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Titles written in this pass.
    pub written: usize,
    /// Titles waiting for their app to close.
    pub pending: usize,
    pub errors: Vec<String>,
}

type Key = (String, String);

fn states(store: &Store) -> rusqlite::Result<HashMap<Key, TitleState>> {
    Ok(store
        .title_states()?
        .into_iter()
        .map(|t| ((t.source.clone(), t.id.clone()), t))
        .collect())
}

/// Board titles: the sources' titles without the prefix p-orden put there.
pub fn display_titles(sessions: &mut [Session], store: &Store) -> rusqlite::Result<()> {
    let st = states(store)?;
    let box_tags = store.box_tags()?;
    for s in sessions.iter_mut() {
        let Some(t) = st.get(&(s.source.to_string(), s.id.clone())) else { continue };
        if t.applied_tag.is_empty() && !t.pending {
            continue;
        }
        let mut known: Vec<&str> = box_tags.iter().map(String::as_str).collect();
        known.push(&t.applied_tag);
        s.title = tags::plan(&s.title, &known, "").base;
    }
    Ok(())
}

/// Brings the sources' titles in line with the board. `sessions` are the open
/// sessions with the titles the sources show now. With `enabled` false,
/// prefixes p-orden wrote earlier are removed again.
pub fn reconcile(
    sources: &mut [Box<dyn SessionSource>],
    sessions: &[Session],
    store: &Store,
    enabled: bool,
    now: i64,
) -> rusqlite::Result<Report> {
    let mut report = Report::default();
    let st = states(store)?;
    let box_tags = store.box_tags()?;
    for s in sessions {
        let key = (s.source.to_string(), s.id.clone());
        let mut t = st.get(&key).cloned().unwrap_or_else(|| TitleState {
            source: key.0.clone(),
            id: key.1.clone(),
            ..Default::default()
        });
        let want = if enabled { t.box_tag.clone() } else { String::new() };
        if want.is_empty() && t.applied_tag.is_empty() && !t.pending {
            continue; // never touched, nothing to add
        }
        let mut known: Vec<&str> = box_tags.iter().map(String::as_str).collect();
        known.push(&t.applied_tag);
        let plan = tags::plan(&s.title, &known, &want);
        if plan.desired == s.title {
            if t.applied_tag != want || t.pending {
                t.applied_tag = want;
                t.pending = false;
                store.save_title_state(&t)?;
            }
            continue;
        }
        if !t.pending && plan.desired == t.written_title && now - t.written_at < MIN_REWRITE_MS {
            continue;
        }
        let Some(src) = sources.iter_mut().find(|x| x.kind() == s.source) else { continue };
        match src.rename(&s.id, &plan.desired) {
            Ok(RenameOutcome::Applied) => {
                t.applied_tag = want;
                t.pending = false;
                t.written_at = now;
                t.written_title = plan.desired.clone();
                report.written += 1;
            }
            Ok(RenameOutcome::Deferred(_)) => {
                t.pending = true;
                report.pending += 1;
            }
            Ok(RenameOutcome::Unsupported) => {
                t.pending = false;
                t.written_at = now;
                t.written_title = plan.desired.clone();
            }
            Err(e) => {
                report.errors.push(format!("{} {}: {e}", s.source, s.id));
                t.written_at = now;
                t.written_title = plan.desired.clone();
            }
        }
        store.save_title_state(&t)?;
    }
    Ok(report)
}
