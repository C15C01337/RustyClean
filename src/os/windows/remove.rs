//! Race-free recursive deletion.
//!
//! The Windows twin of `os/linux/remove.rs`. Every entry is opened relative to
//! the open handle of its parent directory (`NtOpenFile` with a root directory)
//! and as itself, never following a link (`FILE_OPEN_REPARSE_POINT`). It is then
//! deleted *through that handle*. If something swaps a folder for a junction
//! while we are deleting, we remove the junction and never touch its target.
//!
//! Differences that matter on Windows:
//!
//! * A file another program has open often cannot be deleted. We carry on with
//!   the rest and report how many were left, instead of stopping at the first.
//! * A folder is opened for deletion *before* anything in it is touched, so a
//!   folder that is some process's working directory is refused in one piece.
//! * Read-only files (the Go module cache, `.git` objects) are deleted without
//!   changing their attributes first.

use super::dir;
use super::handle::{self, Kind, SHARE_ALL};
use crate::clean::CleanProgress;
use rayon::prelude::*;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_FILE, FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NtOpenFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_DIR_NOT_EMPTY, ERROR_FILE_NOT_FOUND, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
    ERROR_PATH_NOT_FOUND, HANDLE, RtlNtStatusToDosError, STATUS_DELETE_PENDING, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_TRAVERSE, FileDispositionInfo, FileDispositionInfoEx, SYNCHRONIZE,
    SetFileInformationByHandle,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

/// Directory levels deleted in parallel; deeper ones run sequentially, which
/// keeps the number of open handles bounded.
const PAR_DEPTH: u32 = 4;

/// What went wrong inside one tree: how many entries stayed, and the first error.
struct Tree<'a> {
    prog: &'a CleanProgress,
    left: AtomicU64,
    first: Mutex<Option<(PathBuf, io::Error)>>,
}

impl Tree<'_> {
    fn fail(&self, path: PathBuf, e: io::Error) {
        self.left.fetch_add(1, Relaxed);
        self.first.lock().unwrap().get_or_insert((path, e));
    }
}

/// Remove a file, a link (the link only) or a whole directory tree.
///
/// The caller must have validated `p` with the [`Guard`](crate::clean::Guard);
/// in particular its parent must already be a canonical path.
pub fn remove_path(p: &Path, prog: &CleanProgress) -> io::Result<()> {
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
        return Err(io::Error::other("refusing a path without a parent"));
    };
    let parent_dir = handle::open_target(&handle::verbatim(parent), FILE_TRAVERSE | FILE_READ_ATTRIBUTES)?;
    // The guard saw a link-free parent; make sure what we opened is still it.
    if handle::fold(&handle::final_path(parent_dir.as_raw_handle())?) != handle::fold(parent) {
        return Err(io::Error::other("the parent directory changed while cleaning"));
    }
    let name: Vec<u16> = name.encode_wide().collect();
    let kind = Kind::of(open_at(parent_dir.as_handle(), &name, FILE_READ_ATTRIBUTES, 0)?.as_handle())?;

    let tree = Tree { prog, left: AtomicU64::new(0), first: Mutex::new(None) };
    if kind.is_dir() {
        remove_dir(parent_dir.as_handle(), &name, p, 0, &tree);
    } else {
        match remove_entry(parent_dir.as_handle(), &name) {
            Ok(()) => {
                prog.files_removed.fetch_add(1, Relaxed);
            }
            Err(e) => tree.fail(p.to_path_buf(), e),
        }
    }
    match (tree.first.into_inner().unwrap(), tree.left.into_inner()) {
        (None, _) => Ok(()),
        (Some((at, e)), _) if at == p => Err(e),
        (Some((at, e)), n) => {
            let at = at.strip_prefix(p).unwrap_or(&at).display();
            let what = if n == 1 { "1 entry is".to_string() } else { format!("{n} entries are") };
            Err(io::Error::other(format!("{what} still in use or protected, e.g. {at}: {e}")))
        }
    }
}

/// Delete the directory `name` inside `parent` and everything below it.
/// Returns whether all of it is gone; failures are recorded in `tree`.
fn remove_dir(parent: BorrowedHandle<'_>, name: &[u16], path: &Path, depth: u32, tree: &Tree) -> bool {
    let access = DELETE | FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    let dir = match open_at(parent, name, access, FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT) {
        Ok(h) => h,
        Err(e) if is_gone(&e) => return true,
        Err(e) => {
            tree.fail(path.to_path_buf(), e);
            return false;
        }
    };
    match Kind::of(dir.as_handle()) {
        // Swapped for a link since it was listed: only the link itself goes.
        Ok(k) if k.is_link() => {
            return match delete(&dir) {
                Ok(()) => {
                    tree.prog.files_removed.fetch_add(1, Relaxed);
                    true
                }
                Err(e) => {
                    tree.fail(path.to_path_buf(), e);
                    false
                }
            };
        }
        Ok(k) if k.is_online_only() => {
            tree.fail(path.to_path_buf(), io::Error::other("online-only cloud folder; delete it in the cloud app"));
            return false;
        }
        Ok(_) => {}
        Err(e) => {
            tree.fail(path.to_path_buf(), e);
            return false;
        }
    }
    if !clear(dir.as_handle(), path, depth, tree) {
        return false;
    }
    // Another process (an indexer, an antivirus) may hold a deleted child for a
    // moment longer, during which the folder does not count as empty.
    for wait in [1, 5, 20, 60, 0] {
        match delete(&dir) {
            Ok(()) => return true,
            Err(e) if wait > 0 && e.raw_os_error() == Some(ERROR_DIR_NOT_EMPTY as i32) => {
                std::thread::sleep(Duration::from_millis(wait));
            }
            Err(e) => {
                tree.fail(path.to_path_buf(), e);
                return false;
            }
        }
    }
    false
}

/// Delete everything inside the open directory `dir`.
fn clear(dir: BorrowedHandle<'_>, path: &Path, depth: u32, tree: &Tree) -> bool {
    let mut files: Vec<Vec<u16>> = Vec::new();
    let mut subdirs: Vec<Vec<u16>> = Vec::new();
    let listed = dir::list(dir, |e| {
        let to = if e.kind.is_dir() { &mut subdirs } else { &mut files };
        to.push(e.name.to_vec());
    });
    if let Err(e) = listed {
        tree.fail(path.to_path_buf(), e);
        return false;
    }
    let child = |name: &[u16]| path.join(OsString::from_wide(name));
    let mut clean = true;
    let mut removed = 0;
    for name in &files {
        match remove_entry(dir, name) {
            Ok(()) => removed += 1,
            Err(e) => {
                tree.fail(child(name), e);
                clean = false;
            }
        }
    }
    tree.prog.files_removed.fetch_add(removed, Relaxed);

    let sub = |name: &Vec<u16>| remove_dir(dir, name, &child(name), depth + 1, tree);
    // No short-circuit: one busy folder must not keep its siblings around.
    let left = if depth < PAR_DEPTH {
        subdirs.par_iter().filter(|n| !sub(n)).count()
    } else {
        subdirs.iter().filter(|n| !sub(n)).count()
    };
    clean && left == 0
}

/// Delete one file or link.
fn remove_entry(dir: BorrowedHandle<'_>, name: &[u16]) -> io::Result<()> {
    match open_at(dir, name, DELETE, 0).and_then(|h| delete(&h)) {
        Err(e) if is_gone(&e) => Ok(()),
        r => r,
    }
}

fn is_gone(e: &io::Error) -> bool {
    matches!(e.raw_os_error().map(|c| c as u32), Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND))
}

/// Open `name` inside the open directory `dir`, never following a link.
fn open_at(dir: BorrowedHandle<'_>, name: &[u16], access: u32, options: u32) -> io::Result<OwnedHandle> {
    let bytes = u16::try_from(name.len() * 2).map_err(|_| io::Error::other("file name too long"))?;
    let object_name = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: name.as_ptr().cast_mut() };
    let attrs = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: dir.as_raw_handle(),
        ObjectName: &object_name,
        ..Default::default()
    };
    let mut h: HANDLE = null_mut();
    let mut io = IO_STATUS_BLOCK::default();
    let options = options | FILE_OPEN_REPARSE_POINT | FILE_OPEN_FOR_BACKUP_INTENT;
    // SAFETY: every pointer refers to a local that outlives the call, and the
    // system does not write through ObjectName.
    let status = unsafe { NtOpenFile(&mut h, access, &attrs, &mut io, SHARE_ALL, options) };
    if status == STATUS_DELETE_PENDING {
        // Already deleted, waiting for its last handle to close.
        return Err(io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND as i32));
    }
    if status < 0 {
        // SAFETY: a pure conversion.
        return Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32));
    }
    // SAFETY: a valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// Delete whatever `h` (opened with `DELETE` access) refers to.
fn delete(h: &OwnedHandle) -> io::Result<()> {
    // POSIX semantics: the name disappears right away, even if another program
    // still has the file open with delete sharing.
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    let e = match set(h, FileDispositionInfoEx, &info) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    match e.raw_os_error().map(|c| c as u32) {
        // FAT, exFAT, some network drives, Windows before 10 1809.
        Some(ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED | ERROR_INVALID_FUNCTION) => {
            set(h, FileDispositionInfo, &FILE_DISPOSITION_INFO { DeleteFile: true })
        }
        _ => Err(e),
    }
}

fn set<T>(h: &OwnedHandle, class: i32, info: &T) -> io::Result<()> {
    // SAFETY: `info` is the struct documented for `class` and is only read.
    let ok = unsafe {
        SetFileInformationByHandle(h.as_raw_handle(), class, (&raw const *info).cast(), size_of::<T>() as u32)
    };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
