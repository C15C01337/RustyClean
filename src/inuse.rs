//! Which paths are held by running processes (cwd, exe, open fds, mapped files).
//!
//! Anything a live process is using is marked LOCKED and never deleted: this is
//! what keeps an active agent session, a running dev server or a browser that is
//! still open from being pulled out from under its owner.

use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct InUse {
    /// Sorted, deduplicated (path, pid).
    paths: Vec<(String, u32)>,
    comms: HashMap<u32, String>,
}

impl InUse {
    /// Snapshot every process we may inspect, keeping only paths under `roots`.
    pub fn snapshot(roots: &[PathBuf]) -> Self {
        let roots: Vec<String> = roots.iter().map(|r| r.to_string_lossy().trim_end_matches('/').to_string()).collect();
        let pids: Vec<u32> = match fs::read_dir("/proc") {
            Ok(rd) => rd.flatten().filter_map(|e| e.file_name().to_str().and_then(|s| s.parse().ok())).collect(),
            Err(_) => return Self::default(),
        };

        let per_proc: Vec<(u32, String, Vec<String>)> =
            pids.par_iter().filter_map(|&pid| collect(pid, &roots)).collect();

        let mut paths = Vec::new();
        let mut comms = HashMap::new();
        for (pid, comm, ps) in per_proc {
            comms.insert(pid, comm);
            paths.extend(ps.into_iter().map(|p| (p, pid)));
        }
        paths.sort_unstable();
        paths.dedup_by(|a, b| a.0 == b.0);
        InUse { paths, comms }
    }

    /// The process using `p` or anything below it, as (pid, command name).
    pub fn holder(&self, p: &Path) -> Option<(u32, &str)> {
        let s = p.to_string_lossy();
        let s = s.trim_end_matches('/');
        // Exact match.
        let i = self.paths.partition_point(|(q, _)| q.as_str() < s);
        if let Some((q, pid)) = self.paths.get(i)
            && q == s
        {
            return Some((*pid, self.comm(*pid)));
        }
        // Anything strictly below: all such strings share the "s/" prefix and sort together.
        let prefix = format!("{s}/");
        let j = self.paths.partition_point(|(q, _)| q.as_str() < prefix.as_str());
        if let Some((q, pid)) = self.paths.get(j)
            && q.starts_with(&prefix)
        {
            return Some((*pid, self.comm(*pid)));
        }
        None
    }

    fn comm(&self, pid: u32) -> &str {
        self.comms.get(&pid).map(String::as_str).unwrap_or("?")
    }

    #[cfg(test)]
    pub fn from_paths(list: &[(&str, u32, &str)]) -> Self {
        let mut paths: Vec<(String, u32)> = list.iter().map(|(p, pid, _)| (p.to_string(), *pid)).collect();
        paths.sort_unstable();
        let comms = list.iter().map(|(_, pid, c)| (*pid, c.to_string())).collect();
        InUse { paths, comms }
    }
}

fn under_roots(p: &str, roots: &[String]) -> bool {
    roots.iter().any(|r| p.starts_with(r.as_str()) && (p.len() == r.len() || p.as_bytes()[r.len()] == b'/'))
}

fn collect(pid: u32, roots: &[String]) -> Option<(u32, String, Vec<String>)> {
    let base = PathBuf::from(format!("/proc/{pid}"));
    let comm = fs::read_to_string(base.join("comm")).ok()?.trim().to_string();
    let mut found: HashSet<String> = HashSet::new();
    let mut keep = |raw: &str| {
        let p = raw.strip_suffix(" (deleted)").unwrap_or(raw);
        if p.starts_with('/') && under_roots(p, roots) {
            found.insert(p.to_string());
        }
    };

    for link in ["cwd", "exe"] {
        if let Ok(t) = fs::read_link(base.join(link)) {
            keep(&t.to_string_lossy());
        }
    }
    if let Ok(rd) = fs::read_dir(base.join("fd")) {
        for e in rd.flatten() {
            if let Ok(t) = fs::read_link(e.path()) {
                keep(&t.to_string_lossy());
            }
        }
    }
    if let Ok(maps) = fs::read_to_string(base.join("maps")) {
        for line in maps.lines() {
            if let Some(i) = line.find('/') {
                keep(&line[i..]);
            }
        }
    }
    Some((pid, comm, found.into_iter().collect()))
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
        let cwd = std::env::current_dir().unwrap();
        let root = cwd.parent().unwrap().to_path_buf();
        let u = InUse::snapshot(&[root]);
        let (pid, _) = u.holder(&cwd).expect("our cwd must be in use");
        assert!(pid > 0);
    }

    #[test]
    fn root_boundaries() {
        let roots = vec!["/tmp".to_string()];
        assert!(under_roots("/tmp/x", &roots));
        assert!(under_roots("/tmp", &roots));
        assert!(!under_roots("/tmpfoo/x", &roots));
    }
}
