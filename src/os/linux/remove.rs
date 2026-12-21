//! Race-free recursive deletion.
//!
//! Every step works on an open directory handle (`openat` / `unlinkat` with
//! `O_NOFOLLOW`), never on a path that is resolved again later. If something
//! swaps a directory for a symlink while we are deleting, we remove the link
//! itself and never touch what it points to. This is the approach
//! `std::fs::remove_dir_all` has taken since CVE-2022-21658, plus what a
//! cleaner needs on top: progress counting, read-only trees (the Go module
//! cache), unreadable directories, and never crossing a mount point.

use crate::clean::CleanProgress;
use rayon::prelude::*;
use rustix::fs::{self as rfs, AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;
use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

/// Directory levels deleted in parallel. Deeper levels run sequentially, which
/// keeps the number of open directory handles bounded (one per level).
const PAR_DEPTH: u32 = 4;

fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

/// Remove a file, a symlink (the link only) or a whole directory tree.
///
/// The caller must have validated `p` with the [`Guard`](crate::clean::Guard);
/// in particular its parent must already be a canonical path.
pub fn remove_path(p: &Path, prog: &CleanProgress) -> io::Result<()> {
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
        return Err(io::Error::other("refusing a path without a parent"));
    };
    let parent_fd = rfs::open(parent, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
    // The guard saw a symlink-free parent; make sure what we opened is still it.
    if fd_path(parent_fd.as_fd())? != parent {
        return Err(io::Error::other("the parent directory changed while cleaning"));
    }
    let name = CString::new(name.as_bytes()).map_err(|_| io::Error::other("path contains a NUL byte"))?;
    let st = rfs::statat(&parent_fd, &name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(st.st_mode) == FileType::Directory {
        remove_dir_at(parent_fd.as_fd(), &name, None, p, 0, prog)
    } else {
        unlink_at(parent_fd.as_fd(), &name, AtFlags::empty())?;
        prog.files_removed.fetch_add(1, Relaxed);
        Ok(())
    }
}

/// The path the kernel has for an open descriptor.
fn fd_path(fd: BorrowedFd<'_>) -> io::Result<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

/// Delete the directory `name` inside `parent` and everything below it.
///
/// `dev` is the filesystem we may work on; `None` means "whatever `name` is
/// on", which is how the top-level item sets the boundary.
fn remove_dir_at(
    parent: BorrowedFd<'_>,
    name: &CStr,
    dev: Option<u64>,
    path: &Path,
    depth: u32,
    prog: &CleanProgress,
) -> io::Result<()> {
    let dir = match open_dir(parent, name) {
        Ok(fd) => fd,
        // Swapped for a symlink or a file since it was listed: remove that, never follow it.
        Err(e) if e == Errno::LOOP || e == Errno::NOTDIR => {
            unlink_at(parent, name, AtFlags::empty())?;
            prog.files_removed.fetch_add(1, Relaxed);
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    let here = rfs::fstat(&dir)?.st_dev;
    if dev.is_some_and(|d| d != here) {
        return Err(io::Error::other(format!("{} is a mount point; not crossing it", path.display())));
    }
    clear(dir.as_fd(), here, path, depth, prog)?;
    drop(dir);
    unlink_at(parent, name, AtFlags::REMOVEDIR).map_err(Into::into)
}

/// Delete everything inside the open directory `dir`.
fn clear(dir: BorrowedFd<'_>, dev: u64, path: &Path, depth: u32, prog: &CleanProgress) -> io::Result<()> {
    let mut first_err: Option<io::Error> = None;
    let mut subdirs: Vec<CString> = Vec::new();
    let mut removed = 0u64;
    for (name, ft) in read_names(dir)? {
        let is_dir = match ft {
            FileType::Directory => true,
            // Some filesystems do not report d_type: ask, without following links.
            FileType::Unknown => rfs::statat(dir, &name, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|s| FileType::from_raw_mode(s.st_mode) == FileType::Directory),
            _ => false,
        };
        if is_dir {
            subdirs.push(name);
            continue;
        }
        match unlink_at(dir, &name, AtFlags::empty()) {
            Ok(()) => removed += 1,
            Err(e) => {
                first_err.get_or_insert(e.into());
            }
        }
    }
    prog.files_removed.fetch_add(removed, Relaxed);

    let sub = |name: &CString| {
        let child = path.join(std::ffi::OsString::from_vec(name.as_bytes().to_vec()));
        remove_dir_at(dir, name, Some(dev), &child, depth + 1, prog)
    };
    let sub_err = if depth < PAR_DEPTH {
        subdirs.par_iter().map(sub).find_any(Result::is_err)
    } else {
        subdirs.iter().map(sub).find(Result::is_err)
    };
    match first_err.or(sub_err.and_then(Result::err)) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Every entry of `dir` except `.` and `..`, with the type readdir reported.
fn read_names(dir: BorrowedFd<'_>) -> io::Result<Vec<(CString, FileType)>> {
    let mut out = Vec::new();
    for ent in Dir::read_from(dir)? {
        let ent = ent?;
        let name = ent.file_name();
        if name != c"." && name != c".." {
            out.push((name.to_owned(), ent.file_type()));
        }
    }
    Ok(out)
}

/// Open `name` inside `parent` as a directory, never following a symlink.
/// A directory we own but may not read (mode 0o000, ...) is made readable first.
fn open_dir(parent: BorrowedFd<'_>, name: &CStr) -> rustix::io::Result<OwnedFd> {
    match rfs::openat(parent, name, dir_flags(), Mode::empty()) {
        Err(e) if e == Errno::ACCESS => {
            // O_PATH needs no permission on the directory itself. Fix the mode of
            // that exact inode through /proc, then reopen the same inode.
            let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let pinned = rfs::openat(parent, name, flags, Mode::empty())?;
            let proc = format!("/proc/self/fd/{}", pinned.as_raw_fd());
            let mode = Mode::from_raw_mode(rfs::fstat(&pinned)?.st_mode);
            rfs::chmod(&proc, mode | Mode::RWXU)?;
            rfs::open(&proc, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())
        }
        r => r,
    }
}

/// `unlinkat`, retrying once after making a read-only directory writable
/// (the Go module cache stores everything read-only).
fn unlink_at(dir: BorrowedFd<'_>, name: &CStr, flags: AtFlags) -> rustix::io::Result<()> {
    match rfs::unlinkat(dir, name, flags) {
        Err(e) if (e == Errno::ACCESS || e == Errno::PERM) && make_writable(dir) => rfs::unlinkat(dir, name, flags),
        r => r,
    }
}

/// Add `u+rwx` to an open directory. Returns whether anything changed.
fn make_writable(dir: BorrowedFd<'_>) -> bool {
    let Ok(st) = rfs::fstat(dir) else { return false };
    let mode = Mode::from_raw_mode(st.st_mode);
    !mode.contains(Mode::RWXU) && rfs::fchmod(dir, mode | Mode::RWXU).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::tests::sandbox;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn never_follows_symlinks_and_handles_read_only_trees() {
        let root = sandbox("rm");
        let victim = root.join("tmp/junk");
        let precious = root.join("precious");
        fs::create_dir_all(victim.join("deep/er")).unwrap();
        fs::create_dir_all(&precious).unwrap();
        fs::write(precious.join("keep.txt"), b"keep").unwrap();
        fs::write(victim.join("deep/er/f"), b"x").unwrap();
        symlink(&precious, victim.join("link-to-precious")).unwrap();
        symlink(precious.join("keep.txt"), victim.join("deep/file-link")).unwrap();
        // Go-module-cache style read-only directory.
        let ro = victim.join("ro");
        fs::create_dir_all(&ro).unwrap();
        fs::write(ro.join("f"), b"x").unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        // A directory we own but cannot even list.
        let locked = victim.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("f"), b"x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let prog = CleanProgress::default();
        remove_path(&victim, &prog).unwrap();
        assert!(!victim.exists());
        assert!(precious.join("keep.txt").exists(), "symlink target must survive");
        assert_eq!(fs::read(precious.join("keep.txt")).unwrap(), b"keep");
        assert!(prog.files_removed.load(Relaxed) >= 5);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn removes_single_files_and_top_level_symlinks_only() {
        let root = sandbox("rm-file");
        let target = root.join("precious");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("keep.txt"), b"keep").unwrap();
        fs::create_dir_all(root.join("tmp")).unwrap();
        let link = root.join("tmp/link");
        symlink(&target, &link).unwrap();
        let file = root.join("tmp/file.log");
        fs::write(&file, b"x").unwrap();

        let prog = CleanProgress::default();
        remove_path(&link, &prog).unwrap();
        remove_path(&file, &prog).unwrap();
        assert!(fs::symlink_metadata(&link).is_err() && !file.exists());
        assert!(target.join("keep.txt").exists(), "the link's target is untouched");
        assert_eq!(prog.files_removed.load(Relaxed), 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deep_trees_beyond_the_parallel_depth() {
        let root = sandbox("rm-deep");
        let top = root.join("tmp/deep");
        let mut d = top.clone();
        for i in 0..(PAR_DEPTH + 6) {
            d = d.join(format!("level{i}"));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("f"), b"x").unwrap();
        }
        let prog = CleanProgress::default();
        remove_path(&top, &prog).unwrap();
        assert!(!top.exists());
        assert_eq!(prog.files_removed.load(Relaxed), u64::from(PAR_DEPTH + 6));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_a_non_canonical_parent() {
        let root = sandbox("rm-parent");
        fs::create_dir_all(root.join("real/victim")).unwrap();
        symlink(root.join("real"), root.join("alias")).unwrap();
        let err = remove_path(&root.join("alias/victim"), &CleanProgress::default()).unwrap_err();
        assert!(err.to_string().contains("parent directory changed"), "{err}");
        assert!(root.join("real/victim").exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
