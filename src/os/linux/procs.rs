//! Paths held by running processes, from `/proc`.

use crate::inuse::{Held, under_roots};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

/// Every path under `roots` that a process we may inspect has open, has mapped,
/// runs from or uses as its working directory.
pub fn open_paths(roots: &[String]) -> Vec<Held> {
    let pids: Vec<u32> = match fs::read_dir("/proc") {
        Ok(rd) => rd.flatten().filter_map(|e| e.file_name().to_str().and_then(|s| s.parse().ok())).collect(),
        Err(_) => return Vec::new(),
    };
    pids.par_iter().filter_map(|&pid| collect(pid, roots)).collect()
}

fn collect(pid: u32, roots: &[String]) -> Option<Held> {
    let base = PathBuf::from(format!("/proc/{pid}"));
    let name = fs::read_to_string(base.join("comm")).ok()?.trim().to_string();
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
    Some(Held { pid, name, paths: found.into_iter().collect() })
}
