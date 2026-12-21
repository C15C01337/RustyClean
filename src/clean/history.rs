//! The append-only cleanup log: `~/.local/state/rustyclean/history.jsonl` on
//! Linux, `%LOCALAPPDATA%\RustyClean\history.jsonl` on Windows.
//!
//! It lists every path rustyclean removed, which says a lot about your
//! projects, so it is private to you: see [`os::open_private_log`].

use super::{Job, JobResult};
use crate::os;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Where the log lives for `home`.
pub fn history_path(home: &Path) -> PathBuf {
    os::state_dir(home).join("history.jsonl")
}

pub(super) fn open(path: &Path) -> Option<Mutex<File>> {
    os::open_private_log(path).map(Mutex::new)
}

pub(super) fn write(log: &Mutex<File>, job: &Job, r: &JobResult) {
    let line = serde_json::json!({
        "time": crate::fmtx::now(),
        "item": job.name,
        "rule": job.rule_id,
        "action": job.action.describe(),
        "paths": job.paths.iter().map(|e| e.path.to_string_lossy()).collect::<Vec<_>>(),
        "freed": r.freed,
        "ok": r.ok,
        "error": r.error,
    });
    if let Ok(mut f) = log.lock() {
        let _ = writeln!(f, "{line}");
    }
}
