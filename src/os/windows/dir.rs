//! Directory listing and disk usage.
//!
//! `GetFileInformationByHandleEx(FileFullDirectoryInfo)` returns a 64 KB batch
//! of entries per call with everything the scanner needs: allocated size, times
//! and attributes. So a whole tree is measured with one open per *directory*
//! and none per file, which is what makes scanning fast on Windows.

use super::handle::{self, Kind};
use crate::model::Measure;
use crate::scan::Progress;
use rayon::prelude::*;
use std::cell::RefCell;
use std::fs::DirEntry;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    FILE_STANDARD_INFO, FileFullDirectoryInfo, FileFullDirectoryRestartInfo, GetFileInformationByHandle,
    GetFileInformationByHandleEx,
};

/// One directory entry. `name` borrows the listing buffer.
pub struct Entry<'a> {
    pub name: &'a [u16],
    pub kind: Kind,
    /// Allocated bytes on disk.
    pub alloc: u64,
    created: i64,
    written: i64,
    read: i64,
}

const BATCH: usize = 64 * 1024;

thread_local! {
    /// `u64` so that the entries, which are 8-byte aligned, can be read in place.
    static BUF: RefCell<Vec<u64>> = RefCell::new(vec![0; BATCH / 8]);
}

/// Call `each` for every entry of an open directory except `.` and `..`.
/// `each` must not list another directory (they share one buffer per thread).
pub fn list(dir: BorrowedHandle<'_>, mut each: impl FnMut(Entry<'_>)) -> io::Result<()> {
    BUF.with_borrow_mut(|buf| {
        let mut class = FileFullDirectoryRestartInfo;
        loop {
            // SAFETY: the buffer is writable for BATCH bytes and suitably aligned.
            let ok = unsafe {
                GetFileInformationByHandleEx(dir.as_raw_handle(), class, buf.as_mut_ptr().cast(), BATCH as u32)
            };
            if ok == 0 {
                let e = io::Error::last_os_error();
                return match e.raw_os_error().map(|c| c as u32) {
                    Some(ERROR_NO_MORE_FILES | ERROR_FILE_NOT_FOUND) => Ok(()),
                    _ => Err(e),
                };
            }
            class = FileFullDirectoryInfo;
            batch(buf, &mut each);
        }
    })
}

/// Walk the chain of variable-length records in a filled buffer.
fn batch(buf: &[u64], each: &mut impl FnMut(Entry<'_>)) {
    let base = buf.as_ptr().cast::<u8>();
    let mut at = 0usize;
    while at + size_of::<FILE_FULL_DIR_INFO>() <= BATCH {
        // SAFETY: the system wrote a record at `at` (0, or the previous record's
        // NextEntryOffset), records are 8-byte aligned, and the header fits.
        let rec = unsafe { &*base.add(at).cast::<FILE_FULL_DIR_INFO>() };
        let start = at + std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
        let len = rec.FileNameLength as usize / 2;
        if start + len * 2 > BATCH {
            return;
        }
        // SAFETY: the name directly follows the header and was just bounds-checked.
        let name = unsafe { std::slice::from_raw_parts(base.add(start).cast::<u16>(), len) };
        const DOT: u16 = b'.' as u16;
        if name != [DOT] && name != [DOT, DOT] {
            each(Entry {
                name,
                // For a reparse point, EaSize holds the reparse tag (MS-FSCC 2.4.14).
                kind: Kind { attrs: rec.FileAttributes, tag: rec.EaSize },
                alloc: rec.AllocationSize.max(0) as u64,
                created: rec.CreationTime,
                written: rec.LastWriteTime,
                read: rec.LastAccessTime,
            });
        }
        if rec.NextEntryOffset == 0 {
            return;
        }
        at += rec.NextEntryOffset as usize;
    }
}

/// FILETIME (100 ns ticks since 1601) to unix seconds; 0 stays 0 (unknown).
fn unix(filetime: i64) -> i64 {
    if filetime <= 0 { 0 } else { filetime / 10_000_000 - 11_644_473_600 }
}

/// Is this entry a real directory the project walk may enter? Links are not
/// followed, and online-only cloud folders are not downloaded.
pub fn enterable(ent: &DirEntry) -> bool {
    // Both come from the directory listing itself: no extra system call.
    ent.file_type().is_ok_and(|t| t.is_dir())
        && ent.metadata().is_ok_and(|m| !Kind { attrs: m.file_attributes(), tag: 0 }.is_online_only())
}

fn add(m: &mut Measure, is_dir: bool, alloc: u64, [created, written, read]: [i64; 3]) {
    m.bytes += alloc;
    if !is_dir {
        m.files += 1;
        m.accessed = m.accessed.max(unix(read));
    }
    // Copying a file keeps its write time but not its creation time: counting
    // both means something that just arrived is never taken for old.
    m.newest = m.newest.max(unix(written)).max(unix(created));
}

/// Disk usage of a path (never follows links), parallel over subdirectories.
///
/// The listing does not say how many hard links a file has, and asking costs an
/// open per file. `links` turns that on for the stores that are built from hard
/// links (uv, pnpm, conda), whose size would otherwise be overstated.
pub fn measure(path: &Path, links: bool, prog: Option<&Progress>) -> Measure {
    let failed = || Measure { errors: 1, ..Default::default() };
    let w = handle::verbatim(path);
    let top = handle::open(&w, FILE_READ_ATTRIBUTES).and_then(|h| {
        let std: FILE_STANDARD_INFO = handle::query(h.as_handle())?;
        let basic: FILE_BASIC_INFO = handle::query(h.as_handle())?;
        Ok((Kind::of(h.as_handle())?, std, basic))
    });
    let mut m = Measure::default();
    let Ok((kind, std, basic)) = top else {
        // Files the system keeps open exclusively (hiberfil.sys) can still be
        // looked up in their directory.
        return match std::fs::symlink_metadata(path) {
            Ok(md) if md.is_file() => {
                let times = [md.creation_time(), md.last_write_time(), md.last_access_time()].map(|t| t as i64);
                add(&mut m, false, md.file_size(), times);
                m
            }
            _ => failed(),
        };
    };
    let times = [basic.CreationTime, basic.LastWriteTime, basic.LastAccessTime];
    if !kind.is_dir() {
        let alloc = std.AllocationSize.max(0) as u64 / u64::from(std.NumberOfLinks.max(1));
        add(&mut m, false, alloc, times);
        if let Some(p) = prog {
            p.files.fetch_add(1, Relaxed);
            p.bytes.fetch_add(m.bytes, Relaxed);
        }
        return m;
    }
    add(&mut m, true, 0, times);
    if kind.is_online_only() { m } else { m.merge(measure_dir(&w, links, prog)) }
}

/// `dir\name`, NUL-terminated, from a NUL-terminated `dir`.
fn child(dir: &[u16], name: &[u16]) -> Vec<u16> {
    let dir = &dir[..dir.len() - 1];
    let mut p = Vec::with_capacity(dir.len() + name.len() + 2);
    p.extend_from_slice(dir);
    if dir.last() != Some(&(b'\\' as u16)) {
        p.push(b'\\' as u16);
    }
    p.extend_from_slice(name);
    p.push(0);
    p
}

fn measure_dir(dir: &[u16], links: bool, prog: Option<&Progress>) -> Measure {
    /// Smaller files are not worth an extra open to count their links.
    const LINK_CHECK_MIN: u64 = 64 * 1024;
    if prog.is_some_and(Progress::cancelled) {
        return Measure { errors: 1, ..Default::default() };
    }
    let mut m = Measure::default();
    let mut subdirs: Vec<Vec<u16>> = Vec::new();
    let mut shared: Vec<(Vec<u16>, u64)> = Vec::new();
    let listed = handle::open(dir, FILE_LIST_DIRECTORY).and_then(|h| {
        list(h.as_handle(), |e| {
            let is_dir = e.kind.is_dir();
            add(&mut m, is_dir, e.alloc, [e.created, e.written, e.read]);
            if is_dir {
                if !e.kind.is_online_only() {
                    subdirs.push(child(dir, e.name));
                }
            } else if links && e.alloc >= LINK_CHECK_MIN {
                shared.push((child(dir, e.name), e.alloc));
            }
        })
    });
    if listed.is_err() {
        m.errors += 1;
    }
    for (path, alloc) in shared {
        // A hard-linked file is only freed when every link goes; share it out.
        m.bytes -= alloc - alloc / link_count(&path);
    }
    if let Some(p) = prog {
        p.files.fetch_add(m.files, Relaxed);
        p.bytes.fetch_add(m.bytes, Relaxed);
    }
    if !subdirs.is_empty() {
        let sub = subdirs.par_iter().map(|d| measure_dir(d, links, prog)).reduce(Measure::default, Measure::merge);
        m = m.merge(sub);
    }
    m
}

fn link_count(path: &[u16]) -> u64 {
    let Ok(h) = handle::open(path, 0) else { return 1 };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a valid handle and a struct of the documented type.
    let ok = unsafe { GetFileInformationByHandle(h.as_raw_handle(), &mut info) };
    if ok == 0 { 1 } else { u64::from(info.nNumberOfLinks.max(1)) }
}
