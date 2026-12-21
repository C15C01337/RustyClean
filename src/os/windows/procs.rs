//! Paths held by running processes.
//!
//! Windows has no `/proc`, so this combines two sources, for every process we
//! may inspect (normally all of the user's own):
//!
//! * the system handle table: every open file, and also each process's working
//!   directory, which Windows keeps as an open handle;
//! * the list of loaded modules: the program itself and its DLLs / `.node`
//!   files, which are mapped and therefore have no open handle.
//!
//! Asking for the name behind a handle can block forever when it is a pipe with
//! a pending read. Names are therefore looked up on helper threads with a
//! watchdog; a helper that gets stuck is abandoned and replaced.

use super::handle::{final_path, fold};
use crate::inuse::{Held, under_roots};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE, STATUS_INFO_LENGTH_MISMATCH,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_DISK, GetFileType};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32,
};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_VM_READ, QueryFullProcessImageNameW,
};

/// `SystemExtendedHandleInformation`.
const EXTENDED_HANDLES: i32 = 64;

/// `SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX`.
#[repr(C)]
#[derive(Clone, Copy)]
struct HandleEntry {
    object: usize,
    pid: usize,
    value: usize,
    access: u32,
    creator: u16,
    kind: u16,
    attributes: u32,
    reserved: u32,
}

/// One name lookup: a handle value inside another process.
struct Job {
    pid: u32,
    process: Arc<OwnedHandle>,
    value: usize,
}

/// Every path under `roots` that a process we may inspect has open, has loaded,
/// runs from or uses as its working directory.
pub fn open_paths(roots: &[String]) -> Vec<Held> {
    // Opened before the snapshot, so that our own entry tells us which type
    // number means "file" on this version of Windows.
    let probe = std::env::current_exe().and_then(File::open).ok();
    let handles = handle_table();
    let me = std::process::id();
    let file_kind = probe.as_ref().and_then(|f| {
        let value = f.as_raw_handle() as usize;
        handles.iter().find(|h| h.pid == me as usize && h.value == value).map(|h| h.kind)
    });

    let mut files: HashMap<u32, Vec<usize>> = HashMap::new();
    for h in handles.iter().filter(|h| Some(h.kind) == file_kind) {
        files.entry(h.pid as u32).or_default().push(h.value);
    }

    let mut held: HashMap<u32, Held> = HashMap::new();
    let mut jobs: Vec<Job> = Vec::new();
    let opened: Vec<(u32, Option<OwnedHandle>, String, Vec<String>)> =
        pids().into_par_iter().filter_map(|pid| inspect(pid, roots)).collect();
    for (pid, process, name, paths) in opened {
        held.insert(pid, Held { pid, name, paths });
        if let (Some(process), Some(values)) = (process, files.remove(&pid)) {
            let process = Arc::new(process);
            jobs.extend(values.into_iter().map(|value| Job { pid, process: process.clone(), value }));
        }
    }
    for (pid, path) in lookup(jobs, roots) {
        if let Some(h) = held.get_mut(&pid) {
            h.paths.push(path);
        }
    }
    held.into_values().filter(|h| !h.paths.is_empty()).collect()
}

fn pids() -> Vec<u32> {
    let mut buf = vec![0u32; 8192];
    let mut used = 0u32;
    // SAFETY: the buffer is writable for the size passed.
    let ok = unsafe { K32EnumProcesses(buf.as_mut_ptr(), (buf.len() * 4) as u32, &mut used) };
    buf.truncate(if ok == 0 { 0 } else { used as usize / 4 });
    buf
}

/// The system-wide handle table (empty if the system does not provide it).
fn handle_table() -> Vec<HandleEntry> {
    let mut words = 1 << 19; // 4 MB: enough for ~100,000 handles
    for _ in 0..6 {
        // `u64` keeps the 8-byte alignment the records need.
        let mut buf: Vec<u64> = vec![0; words];
        let mut need = 0u32;
        // SAFETY: the buffer is writable for the size passed.
        let status = unsafe {
            NtQuerySystemInformation(EXTENDED_HANDLES, buf.as_mut_ptr().cast(), (words * 8) as u32, &mut need)
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            // The table grows while we look at it: leave some room.
            words = (need as usize / 8).max(words) * 5 / 4;
            continue;
        }
        if status < 0 {
            return Vec::new();
        }
        // Layout: count, reserved, then `count` records.
        let room = (words * 8 - 16) / size_of::<HandleEntry>();
        let count = (buf[0] as usize).min(room);
        // SAFETY: `count` records fit in the buffer after the 16-byte header,
        // they are plain integers, and the header keeps them 8-byte aligned.
        return unsafe { std::slice::from_raw_parts(buf.as_ptr().add(2).cast::<HandleEntry>(), count) }.to_vec();
    }
    Vec::new()
}

/// Open a process and list its program and modules. The handle is `None` when
/// we may look at the process but not duplicate its handles.
fn inspect(pid: u32, roots: &[String]) -> Option<(u32, Option<OwnedHandle>, String, Vec<String>)> {
    const FULL: u32 = PROCESS_DUP_HANDLE | PROCESS_QUERY_INFORMATION | PROCESS_VM_READ;
    let (process, full) = match open_process(pid, FULL) {
        Some(h) => (h, true),
        None => (open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION)?, false),
    };
    let exe = image_path(&process)?;
    let name = exe.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut found: HashSet<String> = HashSet::new();
    let mut keep = |p: &Path| {
        let p = fold(p);
        if under_roots(&p, roots) {
            found.insert(p);
        }
    };
    keep(&exe);
    if full {
        modules(pid, &mut keep);
    }
    Some((pid, full.then_some(process), name, found.into_iter().collect()))
}

fn open_process(pid: u32, access: u32) -> Option<OwnedHandle> {
    // SAFETY: no pointers involved.
    let h = unsafe { OpenProcess(access, 0, pid) };
    // SAFETY: a valid handle that nothing else owns.
    (!h.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
}

fn image_path(process: &OwnedHandle) -> Option<PathBuf> {
    let mut buf = [0u16; 4096];
    let mut len = buf.len() as u32;
    // SAFETY: the buffer is writable for `len` units; `len` is updated to what was written.
    let ok = unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize])))
}

/// Every module a process has loaded. (`GetModuleFileNameEx` would walk the
/// target's module list once per module; a snapshot walks it once.)
fn modules(pid: u32, keep: &mut impl FnMut(&Path)) {
    // SAFETY: no pointers involved.
    let h = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) };
    if h == INVALID_HANDLE_VALUE {
        return;
    }
    // SAFETY: a valid handle that nothing else owns.
    let h = unsafe { OwnedHandle::from_raw_handle(h) };
    let mut m = MODULEENTRY32W { dwSize: size_of::<MODULEENTRY32W>() as u32, ..Default::default() };
    // SAFETY: `m` has its size filled in, as documented.
    let mut more = unsafe { Module32FirstW(h.as_raw_handle(), &mut m) };
    while more != 0 {
        let len = m.szExePath.iter().position(|&c| c == 0).unwrap_or(m.szExePath.len());
        keep(Path::new(&std::ffi::OsString::from_wide(&m.szExePath[..len])));
        // SAFETY: as above.
        more = unsafe { Module32NextW(h.as_raw_handle(), &mut m) };
    }
}

// ── handle → path, with a watchdog ─────────────────────────────────────────

struct Lookup {
    jobs: Vec<Job>,
    roots: Vec<String>,
    next: AtomicUsize,
    found: Mutex<Vec<(u32, String)>>,
    started: Instant,
}

impl Lookup {
    /// Milliseconds since the start, never 0.
    fn clock(&self) -> u64 {
        self.started.elapsed().as_millis() as u64 + 1
    }
}

/// When a helper took on its current job ([`Lookup::clock`]; 0 = idle).
type Beat = Arc<AtomicU64>;

fn lookup(jobs: Vec<Job>, roots: &[String]) -> Vec<(u32, String)> {
    /// Longer than this on one handle means it is never coming back.
    const STUCK_MS: u64 = 200;
    const DEADLINE: Duration = Duration::from_secs(4);
    let total = jobs.len();
    if total == 0 {
        return Vec::new();
    }
    let work = Arc::new(Lookup {
        jobs,
        roots: roots.to_vec(),
        next: AtomicUsize::new(0),
        found: Mutex::new(Vec::new()),
        started: Instant::now(),
    });
    let helpers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let mut beats: Vec<Beat> = (0..helpers).filter_map(|_| spawn_helper(&work)).collect();
    // Finished when every job is taken and nobody is working on one. Helpers
    // raise their beat *before* taking a job, so this cannot miss one.
    while !(work.next.load(SeqCst) >= total && beats.iter().all(|b| b.load(SeqCst) == 0)) {
        if beats.is_empty() || work.started.elapsed() > DEADLINE {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
        let (now, before) = (work.clock(), beats.len());
        beats.retain(|b| {
            let since = b.load(SeqCst);
            since == 0 || now.saturating_sub(since) < STUCK_MS
        });
        for _ in beats.len()..before {
            beats.extend(spawn_helper(&work));
        }
    }
    std::mem::take(&mut *work.found.lock().unwrap())
}

fn spawn_helper(work: &Arc<Lookup>) -> Option<Beat> {
    let beat = Beat::default();
    let (work, mine) = (work.clone(), beat.clone());
    std::thread::Builder::new()
        .name("rc-handles".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            loop {
                mine.store(work.clock(), SeqCst);
                let Some(job) = work.jobs.get(work.next.fetch_add(1, SeqCst)) else { break };
                if let Some(path) = file_behind(job).map(|p| fold(&p)).filter(|p| under_roots(p, &work.roots)) {
                    work.found.lock().unwrap().push((job.pid, path));
                }
            }
            mine.store(0, SeqCst);
        })
        .ok()?;
    Some(beat)
}

fn file_behind(job: &Job) -> Option<PathBuf> {
    let mut h: HANDLE = null_mut();
    // SAFETY: duplicates into our own process; a stale value just fails.
    let ok = unsafe {
        DuplicateHandle(
            job.process.as_raw_handle(),
            job.value as HANDLE,
            GetCurrentProcess(),
            &mut h,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if ok == 0 || h.is_null() {
        return None;
    }
    // SAFETY: a valid handle that nothing else owns.
    let h = unsafe { OwnedHandle::from_raw_handle(h) };
    // SAFETY: a valid handle. Pipes, consoles and devices are left alone.
    if unsafe { GetFileType(h.as_raw_handle()) } != FILE_TYPE_DISK {
        return None;
    }
    final_path(h.as_raw_handle()).ok()
}
