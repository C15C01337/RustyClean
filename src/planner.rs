//! Turns raw candidates into ranked, explained items.
//!
//! * `adjust` downgrades safety for things that are in use, owned by someone
//!   else, recently touched or recently used.
//! * `build` merges candidates into one item and computes its priority score.

use crate::fmtx::{self, DAY};
use crate::inuse::InUse;
use crate::model::{Candidate, Entry, Item, Safety};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::OnceLock;

pub struct Ctx<'a> {
    pub now: i64,
    pub uid: u32,
    pub inuse: &'a InUse,
    pub home: &'a Path,
}

/// Local account names from `/etc/passwd`, read once per run.
fn user_name(uid: u32) -> String {
    static NAMES: OnceLock<HashMap<u32, String>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        passwd
            .lines()
            .filter_map(|line| {
                let mut f = line.split(':');
                let (name, _, id) = (f.next()?, f.next()?, f.next()?);
                Some((id.parse().ok()?, name.to_string()))
            })
            .collect()
    });
    match (uid, names.get(&uid)) {
        (_, Some(name)) => name.clone(),
        (0, None) => "root".into(),
        (_, None) => format!("uid {uid}"),
    }
}

/// Apply context-dependent safety rules to a freshly measured candidate.
pub fn adjust(c: &mut Candidate, ctx: &Ctx) {
    if c.safety == Safety::Protected {
        return;
    }
    if let Some(owner) = c.owner
        && owner != ctx.uid
    {
        let who = user_name(owner);
        if ctx.uid != 0 {
            c.lock(format!("owned by {who}: you cannot delete it"));
            return;
        }
        // Root can delete it, but another user's data is never a one-click SAFE pick.
        c.downgrade(Safety::Review, format!("owned by {who}, not root: check before deleting someone else's files"));
    }
    if let Some((pid, comm)) = ctx.inuse.holder(c.scope.as_ref().unwrap_or(&c.path)) {
        c.lock(format!("in use by {comm} (pid {pid})"));
        return;
    }
    if let Some(why) = c.blocked.take() {
        c.lock(why);
        return;
    }
    if c.safety == Safety::Safe && c.recent_secs > 0 && c.m.newest > 0 {
        let age = ctx.now - c.m.newest;
        if age < c.recent_secs {
            c.downgrade(
                Safety::Review,
                format!("modified within the last {}: {}", fmtx::ago(c.recent_secs), c.recent_hint),
            );
        }
    }
    if let (Some(used), true) = (c.last_used, c.use_secs > 0) {
        let age = ctx.now - used;
        if age < c.use_secs && c.safety == Safety::Safe {
            c.downgrade(Safety::Review, format!("files were read {} ago: something still uses it", fmtx::ago(age)));
        }
    }
}

/// Priority score: bytes you get back, weighted by safety and staleness.
pub fn score(bytes: u64, safety: Safety, newest: i64, now: i64) -> f64 {
    let age_days = if newest > 0 { ((now - newest) as f64 / DAY as f64).clamp(0.0, 180.0) } else { 0.0 };
    let staleness = 1.0 + age_days / 60.0;
    bytes as f64 * safety.weight() * staleness
}

/// 0..=5 priority bars for display.
pub fn level(score: f64, safety: Safety) -> u8 {
    if safety == Safety::Protected {
        return 0;
    }
    const MB: f64 = 1024.0 * 1024.0;
    match score {
        s if s >= 5.0 * 1024.0 * MB => 5,
        s if s >= 1024.0 * MB => 4,
        s if s >= 200.0 * MB => 3,
        s if s >= 20.0 * MB => 2,
        _ => 1,
    }
}

fn common_parent(paths: &[&Path]) -> Option<PathBuf> {
    let mut acc: PathBuf = paths.first()?.parent()?.to_path_buf();
    for p in &paths[1..] {
        while !p.starts_with(&acc) {
            acc = acc.parent()?.to_path_buf();
        }
    }
    Some(acc)
}

/// Merge candidates (all with the same rule, group key and safety) into an item.
pub fn build(id: usize, mut cands: Vec<Candidate>, ctx: &Ctx) -> Item {
    assert!(!cands.is_empty(), "build needs at least one candidate");
    cands.sort_unstable_by_key(|c| Reverse(c.m.bytes));
    let n = cands.len();
    let first = &cands[0];
    let grouped = first.group.is_some();

    let (mut bytes, mut files, mut newest, mut errors) = (0u64, 0u64, 0i64, 0u64);
    let mut last_used: Option<i64> = None;
    let mut notes: Vec<String> = Vec::new();
    for c in &cands {
        bytes += c.m.bytes;
        files += c.m.files;
        newest = newest.max(c.m.newest);
        errors += c.m.errors;
        if let Some(u) = c.last_used {
            last_used = Some(last_used.map_or(u, |l: i64| l.max(u)));
        }
        for note in &c.notes {
            if !notes.contains(note) {
                if notes.len() < 3 {
                    notes.push(note.clone());
                } else if notes.len() == 3 {
                    notes.push("…and more".into());
                }
            }
        }
    }

    let name = if !grouped {
        first.name.clone()
    } else if n == 1 {
        format!("{} · {}", first.name, crate::rules::file_name(&first.path))
    } else {
        format!("{} · {} entries", first.name, fmtx::count(n as u64))
    };

    let location = match (&first.display, n) {
        (Some(d), _) => d.clone(),
        (None, 1) => fmtx::tilde(&first.path, ctx.home),
        (None, _) => {
            let ps: Vec<&Path> = cands.iter().map(|c| c.path.as_path()).collect();
            common_parent(&ps)
                .map(|p| {
                    let dir = fmtx::tilde(&p, ctx.home);
                    format!("{}{MAIN_SEPARATOR} ({n} entries)", dir.trim_end_matches(MAIN_SEPARATOR))
                })
                .unwrap_or_default()
        }
    };

    let safety = first.safety;
    Item {
        id,
        rule: first.rule,
        name,
        location,
        entries: cands
            .iter()
            .map(|c| Entry { path: c.path.clone(), bytes: c.m.bytes, scope: c.scope.clone() })
            .collect(),
        bytes,
        files,
        newest,
        last_used,
        safety,
        notes,
        action: first.action.clone(),
        score: score(bytes, safety, newest, ctx.now),
        checked: false,
        partial: errors > 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Measure;
    use crate::rules;

    fn ctx<'a>(inuse: &'a InUse) -> Ctx<'a> {
        Ctx { now: 1_000_000_000, uid: 1000, inuse, home: Path::new("/home/u") }
    }

    fn cand(path: &str, bytes: u64, age: i64) -> Candidate {
        let mut c = Candidate::new(&rules::BROWSER_PROFILE, "Headless browser profiles", path)
            .grouped("profiles")
            .recent(6 * fmtx::HOUR, "may belong to an active session");
        c.m = Measure { bytes, files: 3, newest: 1_000_000_000 - age, ..Default::default() };
        c.owner = Some(1000);
        c
    }

    #[test]
    fn recent_items_need_review() {
        let inuse = InUse::default();
        let mut old = cand("/tmp/a", 10, 10 * DAY);
        let mut new = cand("/tmp/b", 10, 60);
        adjust(&mut old, &ctx(&inuse));
        adjust(&mut new, &ctx(&inuse));
        assert_eq!(old.safety, Safety::Safe);
        assert_eq!(new.safety, Safety::Review);
        assert!(new.notes[0].contains("active session"));
    }

    #[test]
    fn in_use_and_foreign_items_are_locked() {
        let inuse = InUse::from_paths(&[("/tmp/a/lib.so", 42, "chrome")]);
        let mut held = cand("/tmp/a", 10, 10 * DAY);
        adjust(&mut held, &ctx(&inuse));
        assert_eq!(held.safety, Safety::Protected);
        assert!(held.notes[0].contains("chrome"));

        // A sibling of what is held is in use as well when they belong together.
        let mut together = cand("/tmp/a/cache", 10, 10 * DAY).used_with("/tmp/a");
        adjust(&mut together, &ctx(&inuse));
        assert_eq!(together.safety, Safety::Protected);
        let mut apart = cand("/tmp/a/cache", 10, 10 * DAY);
        adjust(&mut apart, &ctx(&inuse));
        assert_eq!(apart.safety, Safety::Safe);

        let mut foreign = cand("/tmp/z", 10, 10 * DAY);
        foreign.owner = Some(0);
        adjust(&mut foreign, &ctx(&inuse));
        assert_eq!(foreign.safety, Safety::Protected);
        assert!(foreign.notes[0].contains("root"));

        let mut refused = cand("/tmp/y", 10, 10 * DAY);
        refused.blocked = Some("access denied".into());
        adjust(&mut refused, &ctx(&inuse));
        assert_eq!((refused.safety, refused.notes[0].as_str()), (Safety::Protected, "access denied"));
    }

    #[test]
    fn root_never_gets_other_users_files_as_safe() {
        let inuse = InUse::default();
        let root = Ctx { uid: 0, ..ctx(&inuse) };
        let mut theirs = cand("/tmp/theirs", 10, 10 * DAY);
        adjust(&mut theirs, &root);
        assert_eq!(theirs.safety, Safety::Review, "selectable, but never pre-selected");
        assert!(theirs.notes[0].contains("not root"));

        let mut own = cand("/tmp/own", 10, 10 * DAY);
        own.owner = Some(0);
        adjust(&mut own, &root);
        assert_eq!(own.safety, Safety::Safe);
    }

    #[test]
    fn builds_groups() {
        let inuse = InUse::default();
        let c = ctx(&inuse);
        let item = build(1, vec![cand("/tmp/a", 10, DAY), cand("/tmp/b", 30, DAY)], &c);
        assert_eq!(item.bytes, 40);
        assert_eq!(item.files, 6);
        assert_eq!(item.entries[0].path, PathBuf::from("/tmp/b"));
        assert_eq!(item.name, "Headless browser profiles · 2 entries");
        assert_eq!(item.location, format!("/tmp{MAIN_SEPARATOR} (2 entries)"));
    }

    #[test]
    fn scoring_prefers_safe_and_stale() {
        let now = 1_000_000_000;
        let safe = score(1 << 30, Safety::Safe, now - 90 * DAY, now);
        let review = score(1 << 30, Safety::Review, now - 90 * DAY, now);
        let fresh = score(1 << 30, Safety::Safe, now, now);
        assert!(safe > review && safe > fresh);
        assert_eq!(level(0.0, Safety::Protected), 0);
        assert_eq!(level(6.0 * (1u64 << 30) as f64, Safety::Safe), 5);
    }
}
