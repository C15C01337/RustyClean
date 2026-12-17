//! The append-only cleanup log (`~/.local/state/rustyclean/history.jsonl`).
//!
//! It lists every path rustyclean removed, which says a lot about your
//! projects, so it is private to you: the file is `0600` and any directory we
//! create for it is `0700`.

use super::{Job, JobResult};
use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Where the log lives for `home`. `$XDG_STATE_HOME` is honoured only when
/// `home` is the real `$HOME` (not a `--home` override).
pub fn history_path(home: &Path) -> PathBuf {
    let real_home = std::env::var_os("HOME").map(PathBuf::from).and_then(|h| h.canonicalize().ok());
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && real_home.as_deref() == Some(home))
        .unwrap_or_else(|| home.join(".local/state"))
        .join("rustyclean/history.jsonl")
}

pub(super) fn open(path: &Path) -> Option<Mutex<File>> {
    DirBuilder::new().recursive(true).mode(0o700).create(path.parent()?).ok()?;
    let file = OpenOptions::new().create(true).append(true).mode(0o600).open(path).ok()?;
    // Tighten a log created by an older version with the default umask.
    let _ = file.set_permissions(Permissions::from_mode(0o600));
    Some(Mutex::new(file))
}

pub(super) fn write(log: &Mutex<File>, job: &Job, r: &JobResult) {
    let line = serde_json::json!({
        "time": crate::fmtx::now(),
        "item": job.name,
        "rule": job.rule_id,
        "action": job.action.describe(),
        "paths": job.paths.iter().map(|(p, _)| p.to_string_lossy()).collect::<Vec<_>>(),
        "freed": r.freed,
        "ok": r.ok,
        "error": r.error,
    });
    if let Ok(mut f) = log.lock() {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::sandbox;
    use super::*;
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn log_is_private() {
        let root = sandbox("history");
        let path = root.join("state/rustyclean/history.jsonl");
        let log = open(&path).expect("log opens");
        drop(log);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777, 0o700);

        // An existing world-readable log is tightened.
        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        drop(open(&path));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        fs::remove_dir_all(&root).unwrap();
    }
}
