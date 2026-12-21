//! Which paths are held by running processes (working directory, program, open
//! and mapped files).
//!
//! Anything a live process is using is marked LOCKED and never deleted: this is
//! what keeps an active agent session, a running dev server or a browser that is
//! still open from being pulled out from under its owner. How the paths are
//! found is up to [`crate::os::open_paths`]; this module only looks them up.

use crate::os;
use std::collections::HashMap;
use std::path::{MAIN_SEPARATOR as SEP, Path, PathBuf};

/// The paths one process holds, as [`os::fold`]ed text.
pub struct Held {
    pub pid: u32,
    pub name: String,
    pub paths: Vec<String>,
}

#[derive(Default)]
pub struct InUse {
    /// Sorted, deduplicated (path, pid).
    paths: Vec<(String, u32)>,
    names: HashMap<u32, String>,
}

impl InUse {
    /// Snapshot every process we may inspect, keeping only paths under `roots`.
    pub fn snapshot(roots: &[PathBuf]) -> Self {
        let roots: Vec<String> = roots.iter().map(|r| os::fold(r).trim_end_matches(SEP).to_string()).collect();
        Self::from_held(os::open_paths(&roots))
    }

    fn from_held(held: Vec<Held>) -> Self {
        let mut paths = Vec::new();
        let mut names = HashMap::new();
        for h in held {
            names.insert(h.pid, h.name);
            paths.extend(h.paths.into_iter().map(|p| (p, h.pid)));
        }
        paths.sort_unstable();
        paths.dedup_by(|a, b| a.0 == b.0);
        InUse { paths, names }
    }

    /// The process using `p` or anything below it, as (pid, command name).
    pub fn holder(&self, p: &Path) -> Option<(u32, &str)> {
        let s = os::fold(p);
        let s = s.trim_end_matches(SEP);
        // Exact match.
        let i = self.paths.partition_point(|(q, _)| q.as_str() < s);
        if let Some((q, pid)) = self.paths.get(i)
            && q == s
        {
            return Some((*pid, self.name(*pid)));
        }
        // Anything strictly below: all such strings share the "s/" prefix and sort together.
        let prefix = format!("{s}{SEP}");
        let j = self.paths.partition_point(|(q, _)| q.as_str() < prefix.as_str());
        if let Some((q, pid)) = self.paths.get(j)
            && q.starts_with(&prefix)
        {
            return Some((*pid, self.name(*pid)));
        }
        None
    }

    fn name(&self, pid: u32) -> &str {
        self.names.get(&pid).map(String::as_str).unwrap_or("?")
    }

    #[cfg(test)]
    pub fn from_paths(list: &[(&str, u32, &str)]) -> Self {
        let held = |&(p, pid, name): &(&str, u32, &str)| Held {
            pid,
            name: name.to_string(),
            paths: vec![os::fold(Path::new(p))],
        };
        Self::from_held(list.iter().map(held).collect())
    }
}

/// Is the folded path `p` one of `roots` (folded, no trailing separator) or below one?
pub fn under_roots(p: &str, roots: &[String]) -> bool {
    roots.iter().any(|r| p.strip_prefix(r.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with(SEP)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_holders_by_prefix() {
        let u =
            InUse::from_paths(&[("/tmp/a/b/file.so", 10, "claude"), ("/tmp/abc", 11, "bash"), ("/tmp/a-b", 12, "x")]);
        assert_eq!(u.holder(Path::new("/tmp/a")).map(|h| h.0), Some(10));
        assert_eq!(u.holder(Path::new("/tmp/a/b")).map(|h| h.1), Some("claude"));
        assert_eq!(u.holder(Path::new("/tmp/abc")).map(|h| h.0), Some(11));
        assert!(u.holder(Path::new("/tmp/ab")).is_none());
        assert!(u.holder(Path::new("/tmp/a/c")).is_none());
        assert!(u.holder(Path::new("/tmp/zzz")).is_none());
    }

    #[test]
    fn sees_our_own_cwd() {
        let cwd = os::canonical(&std::env::current_dir().unwrap()).unwrap();
        let root = cwd.parent().unwrap().to_path_buf();
        let u = InUse::snapshot(&[root]);
        let (pid, _) = u.holder(&cwd).expect("our cwd must be in use");
        assert!(pid > 0);
    }

    #[test]
    fn root_boundaries() {
        let fold = |p: &str| os::fold(Path::new(p));
        let roots = vec![fold("/tmp")];
        assert!(under_roots(&fold("/tmp/x"), &roots));
        assert!(under_roots(&fold("/tmp"), &roots));
        assert!(!under_roots(&fold("/tmpfoo/x"), &roots));
    }
}
