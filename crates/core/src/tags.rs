//! Box tags in session titles: `"[AFVENTER] Lore planner"`.
//!
//! p-orden only ever adds or removes a leading `[TAG] ` prefix. It strips a
//! prefix only if it wrote that tag itself or the tag belongs to a box on the
//! board, so a user's own bracketed title such as `"[wip] idea"` is left alone.

/// `"[TAG] base"`, or `base` when `tag` is empty.
pub fn compose(base: &str, tag: &str) -> String {
    if tag.is_empty() {
        base.to_string()
    } else {
        format!("[{tag}] {base}")
    }
}

/// The title without leading `[TAG] ` prefixes whose tag is in `known`.
/// Several stacked prefixes (from an older run) are all removed.
pub fn strip<'a>(title: &'a str, known: &[&str]) -> &'a str {
    let mut rest = title.trim_start();
    loop {
        let Some(inner) = rest.strip_prefix('[') else { return rest };
        let Some(end) = inner.find(']') else { return rest };
        let tag = &inner[..end];
        if tag.is_empty() || !known.iter().any(|k| !k.is_empty() && k.eq_ignore_ascii_case(tag)) {
            return rest;
        }
        rest = inner[end + 1..].trim_start();
    }
}

/// What a session's title should be, given what the source shows now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The title without p-orden's prefix: what the board shows.
    pub base: String,
    /// The title the source should have.
    pub desired: String,
}

/// `current`: the title the source shows. `known`: tags p-orden may strip.
/// `want`: the tag the title should carry (empty: none).
pub fn plan(current: &str, known: &[&str], want: &str) -> Plan {
    let base = strip(current, known);
    let base = if base.is_empty() { current.trim() } else { base };
    Plan { base: base.to_string(), desired: compose(base, want) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_replaces_and_removes() {
        let known = ["AFVENTER", "REVIEW"];
        assert_eq!(plan("Lore planner", &known, "AFVENTER").desired, "[AFVENTER] Lore planner");
        assert_eq!(plan("[AFVENTER] Lore planner", &known, "REVIEW").desired, "[REVIEW] Lore planner");
        assert_eq!(plan("[AFVENTER] Lore planner", &known, "").desired, "Lore planner");
        assert_eq!(plan("[AFVENTER] Lore planner", &known, "AFVENTER").desired, "[AFVENTER] Lore planner");
    }

    #[test]
    fn keeps_users_own_brackets() {
        let known = ["AFVENTER"];
        assert_eq!(plan("[wip] idé", &known, "").desired, "[wip] idé");
        assert_eq!(plan("[wip] idé", &known, "AFVENTER").desired, "[AFVENTER] [wip] idé");
        assert_eq!(plan("[AFVENTER] [wip] idé", &known, "").base, "[wip] idé");
    }

    #[test]
    fn stacked_and_odd_prefixes() {
        let known = ["A", "B"];
        assert_eq!(strip("[A] [B] x", &known), "x");
        assert_eq!(strip("[a]x", &known), "x", "tags match case-insensitively");
        assert_eq!(strip("[] x", &known), "[] x");
        assert_eq!(strip("[A x", &known), "[A x");
        // A title that is only a tag keeps its text rather than becoming empty.
        assert_eq!(plan("[A]", &known, "").desired, "[A]");
    }
}
