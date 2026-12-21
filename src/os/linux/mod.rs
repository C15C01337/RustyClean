//! The Linux side of [`crate::os`]: `/proc`, `*at()` system calls and uids.

mod procs;
mod remove;

pub use procs::open_paths;
pub use remove::remove_path;

use crate::model::{Disk, Measure};
use crate::scan::Progress;
use rayon::prelude::*;
use std::fs::{self, DirBuilder, DirEntry, File, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

// ── paths ──────────────────────────────────────────────────────────────────

/// The real location of `p`, with every link resolved.
pub fn canonical(p: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(p)
}

/// `p` as text that compares equal exactly when the paths are the same.
pub fn fold(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `p` in a form that can be compared with `==` and `starts_with`.
pub fn key(p: &Path) -> PathBuf {
    p.to_path_buf()
}

/// Disks to choose from before scanning. (Windows only: Linux has one tree.)
pub fn disks() -> Vec<Disk> {
    Vec::new()
}

/// The user's home directory.
pub fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| "HOME is not set; pass --home".into())
}

/// Where the history log of `home` lives. `$XDG_STATE_HOME` is honoured only
/// when `home` is the real `$HOME` (not a `--home` override).
pub fn state_dir(home: &Path) -> PathBuf {
    let real_home = std::env::var_os("HOME").map(PathBuf::from).and_then(|h| h.canonicalize().ok());
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && real_home.as_deref() == Some(home))
        .unwrap_or_else(|| home.join(".local/state"))
        .join("rustyclean")
}

// ── user and permissions ───────────────────────────────────────────────────

/// The effective user id.
pub fn uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// The user who owns `path` itself (links are not followed).
pub fn owner(path: &Path) -> Option<u32> {
    fs::symlink_metadata(path).ok().map(|m| m.uid())
}

/// Why the system would refuse to delete `path`. On Linux the planner works
/// that out from [`owner`], so there is nothing to add.
pub fn delete_blocker(_path: &Path) -> Option<String> {
    None
}

/// May we run the program at `path`? Only one we own: as root with someone
/// else's `--home`, running their (writable) binary would hand them root.
pub fn may_run(path: &Path, uid: u32) -> bool {
    fs::metadata(path).is_ok_and(|md| md.is_file() && md.uid() == uid)
}

/// The docker client to run, if it is safe to run one.
pub fn docker_program() -> Option<String> {
    Some("docker".into())
}

/// Protect the process before it does anything. (Windows only.)
pub fn harden() {}

/// Can the program restart itself with administrator rights? (Windows only.)
pub fn can_elevate() -> bool {
    false
}

pub fn restart_elevated(_extra: &[String]) -> bool {
    false
}

/// Keep the window of a double-clicked program open. (Windows only.)
pub fn pause_if_standalone() {}

/// Do ANSI colour codes work on stdout, given that it is a terminal?
pub fn ansi_colors() -> bool {
    true
}

// ── scanning ───────────────────────────────────────────────────────────────

/// Is this entry a real directory the project walk may enter?
pub fn enterable(ent: &DirEntry) -> bool {
    ent.file_type().is_ok_and(|t| t.is_dir())
}

fn add(m: &mut Measure, md: &Metadata) {
    let alloc = md.blocks().saturating_mul(512);
    if md.is_dir() {
        m.bytes += alloc;
    } else {
        m.files += 1;
        let links = md.nlink().max(1);
        // A hard-linked file is only freed when every link goes; share it out.
        m.bytes += if links > 1 { alloc / links } else { alloc };
        if md.file_type().is_file() {
            m.accessed = m.accessed.max(md.atime());
        }
    }
    m.newest = m.newest.max(md.mtime());
}

/// Disk usage of a path (never follows symlinks), parallel over subdirectories.
/// Hard links are always shared out here, so `_links` makes no difference.
pub fn measure(path: &Path, _links: bool, prog: Option<&Progress>) -> Measure {
    let md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => return Measure { errors: 1, ..Default::default() },
    };
    let mut m = Measure::default();
    add(&mut m, &md);
    if md.is_dir() {
        m = m.merge(measure_dir(path, md.dev(), prog));
    } else if let Some(p) = prog {
        p.files.fetch_add(1, Relaxed);
        p.bytes.fetch_add(m.bytes, Relaxed);
    }
    m
}

fn measure_dir(dir: &Path, dev: u64, prog: Option<&Progress>) -> Measure {
    let rd = match fs::read_dir(dir) {
        Ok(r) if !prog.is_some_and(Progress::cancelled) => r,
        _ => return Measure { errors: 1, ..Default::default() },
    };
    let mut m = Measure::default();
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for ent in rd {
        let Ok(ent) = ent else {
            m.errors += 1;
            continue;
        };
        match ent.metadata() {
            Ok(md) => {
                add(&mut m, &md);
                // Stay on one filesystem: a mount inside a cache is not ours to count.
                if md.is_dir() && md.dev() == dev {
                    subdirs.push(ent.path());
                }
            }
            Err(_) => m.errors += 1,
        }
    }
    if let Some(p) = prog {
        p.files.fetch_add(m.files, Relaxed);
        p.bytes.fetch_add(m.bytes, Relaxed);
    }
    if !subdirs.is_empty() {
        let sub = subdirs.par_iter().map(|d| measure_dir(d, dev, prog)).reduce(Measure::default, Measure::merge);
        m = m.merge(sub);
    }
    m
}

// ── cleaning ───────────────────────────────────────────────────────────────

/// Deletion holds one directory handle per level of each tree in flight; make
/// sure a deep tree on a many-core machine does not run out of descriptors.
pub fn raise_handle_limit() {
    use rustix::process::{Resource, getrlimit, setrlimit};
    const WANT: u64 = 65_536;
    let mut lim = getrlimit(Resource::Nofile);
    if let (Some(cur), Some(max)) = (lim.current, lim.maximum) {
        let target = max.min(WANT);
        if cur < target {
            lim.current = Some(target);
            let _ = setrlimit(Resource::Nofile, lim);
        }
    }
}

/// Open `path` for appending, readable by its owner only: the file is `0600`
/// and any directory created for it is `0700`.
pub fn open_private_log(path: &Path) -> Option<File> {
    DirBuilder::new().recursive(true).mode(0o700).create(path.parent()?).ok()?;
    let file = OpenOptions::new().create(true).append(true).mode(0o600).open(path).ok()?;
    // Tighten a log created by an older version with the default umask.
    let _ = file.set_permissions(Permissions::from_mode(0o600));
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_counts_files_and_skips_symlinks() {
        let dir = std::env::temp_dir().join(format!("rc-measure-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("a/one"), vec![1u8; 10_000]).unwrap();
        fs::write(dir.join("a/b/two"), vec![2u8; 20_000]).unwrap();
        std::os::unix::fs::symlink("/usr", dir.join("link")).unwrap();
        let m = measure(&dir, false, None);
        assert_eq!(m.files, 3); // two files + the symlink itself
        assert!(m.bytes >= 30_000 && m.bytes < 1_000_000, "bytes={}", m.bytes);
        assert!(m.newest > 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn log_is_private() {
        let root = crate::clean::tests::sandbox("history");
        let path = root.join("state/rustyclean/history.jsonl");
        drop(open_private_log(&path).expect("log opens"));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777, 0o700);

        // An existing world-readable log is tightened.
        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        drop(open_private_log(&path));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        fs::remove_dir_all(&root).unwrap();
    }
}
