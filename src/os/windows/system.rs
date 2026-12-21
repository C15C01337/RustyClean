//! The current user, administrator rights, drives and the console.

use super::handle::{canonical, open, plain, verbatim, wide};
use crate::model::Disk;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Console::GetConsoleProcessList;
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetErrorMode};
use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::core::GUID;

// ── the user ───────────────────────────────────────────────────────────────

/// Windows has no numeric user ids. Whether something is ours to delete is
/// answered by [`delete_blocker`] instead, and [`owner`] is always `None`.
pub fn uid() -> u32 {
    0
}

pub fn owner(_path: &Path) -> Option<u32> {
    None
}

/// Why Windows would refuse to delete `path` right now, found by asking for
/// `DELETE` access and closing the handle again (which changes nothing).
pub fn delete_blocker(path: &Path) -> Option<String> {
    match open(&verbatim(path), DELETE).err()?.raw_os_error()? as u32 {
        ERROR_ACCESS_DENIED => Some("Windows does not let you delete it (access denied)".into()),
        ERROR_SHARING_VIOLATION => Some("open in another program: close that first".into()),
        _ => None,
    }
}

fn token() -> Option<OwnedHandle> {
    let mut h: HANDLE = null_mut();
    // SAFETY: our own process; `h` receives a new handle.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut h) };
    // SAFETY: a valid handle that nothing else owns.
    (ok != 0).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
}

/// Are we running as administrator (elevated, not just a member of the group)?
pub fn is_elevated() -> bool {
    static ELEVATED: OnceLock<bool> = OnceLock::new();
    *ELEVATED.get_or_init(|| {
        let Some(t) = token() else { return false };
        let mut info = TOKEN_ELEVATION::default();
        let mut used = 0;
        // SAFETY: `info` is the struct documented for TokenElevation.
        let ok = unsafe {
            let size = size_of::<TOKEN_ELEVATION>() as u32;
            GetTokenInformation(t.as_raw_handle(), TokenElevation, (&raw mut info).cast(), size, &mut used)
        };
        ok != 0 && info.TokenIsElevated != 0
    })
}

/// The user's security id as text (`S-1-5-21-…`): the name of their folder in
/// `$Recycle.Bin`.
pub fn user_sid() -> Option<String> {
    let t = token()?;
    let mut buf = [0u64; 32]; // TOKEN_USER plus the largest possible SID
    let mut used = 0;
    // SAFETY: the buffer is writable for the size passed and 8-byte aligned.
    let ok = unsafe {
        GetTokenInformation(t.as_raw_handle(), TokenUser, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut used)
    };
    if ok == 0 {
        return None;
    }
    let mut text: *mut u16 = null_mut();
    // SAFETY: on success the buffer starts with a TOKEN_USER whose SID pointer
    // points into the same buffer; `text` receives a NUL-terminated string that
    // we copy and then free the documented way.
    unsafe {
        let sid = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
            return None;
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Some(s)
    }
}

/// May we run the program at `path`? Not as administrator: a program in a
/// user-writable folder would then run with rights its author never had.
pub fn may_run(path: &Path, _uid: u32) -> bool {
    path.is_file() && !is_elevated()
}

/// The docker client to run, as a full path. As administrator only the one in
/// Program Files, never whatever a user-writable folder in `PATH` offers.
pub fn docker_program() -> Option<String> {
    let installed = program_files().into_iter().map(|p| p.join(r"Docker\Docker\resources\bin\docker.exe"));
    let on_path = || if is_elevated() { None } else { find_in(&std::env::var_os("PATH")?, "docker.exe") };
    let found = installed.into_iter().find(|p| p.is_file()).or_else(on_path)?;
    Some(found.to_string_lossy().into_owned())
}

/// Look for a program in the folders of `path`. Never start one by its bare
/// name: Windows tries the folder *this* program is in first, and that is
/// often Downloads, where a web page can put files.
pub(super) fn find_in(path: &OsStr, program: &str) -> Option<PathBuf> {
    std::env::split_paths(path).filter(|dir| dir.is_absolute()).map(|dir| dir.join(program)).find(|p| p.is_file())
}

/// Load system libraries from `System32` only, for the same reason. Called
/// first thing in `main`.
pub fn harden() {
    // SAFETY: no pointers.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

// ── folders ────────────────────────────────────────────────────────────────

/// The user's home directory.
pub fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("USERPROFILE").map(PathBuf::from).ok_or_else(|| "USERPROFILE is not set; pass --home".into())
}

/// `C:\Windows`. Asked from Windows rather than read from a variable: users can
/// override those, and what must not be deleted depends on this.
pub fn windows_dir() -> PathBuf {
    let mut buf = [0u16; 261];
    // SAFETY: the buffer is writable for the length passed.
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return PathBuf::from(r"C:\Windows");
    }
    let dir = plain(&buf[..n]);
    canonical(&dir).unwrap_or(dir)
}

/// `C:\ProgramData`
pub fn program_data() -> Option<PathBuf> {
    known_folder(&FOLDERID_ProgramData)
}

/// `C:\Program Files` and `C:\Program Files (x86)`
pub fn program_files() -> Vec<PathBuf> {
    [&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86].into_iter().filter_map(known_folder).collect()
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut text: *mut u16 = null_mut();
    // SAFETY: on success `text` receives a NUL-terminated string that we copy.
    // It has to be freed the documented way in either case; null is allowed.
    let dir = unsafe {
        let ok = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT as u32, null_mut(), &mut text) >= 0 && !text.is_null();
        let dir = ok.then(|| {
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            plain(std::slice::from_raw_parts(text, len))
        });
        CoTaskMemFree(text.cast());
        dir
    }?;
    canonical(&dir).ok()
}

/// Where the history log of `home` lives. The folder is inside the profile, so
/// only the user, administrators and the system can read it.
pub fn state_dir(home: &Path) -> PathBuf {
    let real = home_dir().ok().and_then(|h| canonical(&h).ok());
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && real.as_deref() == Some(home))
        .unwrap_or_else(|| home.join("AppData").join("Local"))
        .join("RustyClean")
}

/// Open `path` for appending. The profile folder's permissions keep it private.
pub fn open_private_log(path: &Path) -> Option<File> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Every built-in, external and USB disk that has a drive letter and can be
/// read. Network drives, CD-ROMs and locked BitLocker volumes are left out.
pub fn disks() -> Vec<Disk> {
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: no pointers. Keeps an empty card reader from popping up a dialog.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS) };
    let windows = windows_dir();
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let letter = char::from(b'A' + i);
            let root = format!("{letter}:\\");
            let path = wide(OsStr::new(&root));
            // SAFETY: a NUL-terminated string that outlives the call.
            let kind = unsafe { GetDriveTypeW(path.as_ptr()) };
            if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
                return None;
            }
            let (label, fs) = volume_names(&path)?;
            let (total, free) = disk_space(&path)?;
            Some(Disk {
                root: PathBuf::from(&root),
                label,
                fs,
                total,
                free,
                removable: kind == DRIVE_REMOVABLE,
                system: windows.starts_with(&root),
            })
        })
        .collect()
}

/// Label and file system of the volume at `root` (NUL-terminated).
fn volume_names(root: &[u16]) -> Option<(String, String)> {
    let (mut label, mut fs) = ([0u16; 261], [0u16; 261]);
    // SAFETY: both buffers are writable for the lengths passed; the numbers may be null.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            null_mut(),
            null_mut(),
            null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        )
    };
    let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]);
    (ok != 0).then(|| (text(&label), text(&fs)))
}

/// Total and free bytes of the disk at `root` (NUL-terminated).
fn disk_space(root: &[u16]) -> Option<(u64, u64)> {
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: a NUL-terminated string and two writable integers; the last may be null.
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, null_mut()) };
    (ok != 0 && total > 0).then_some((total, free))
}

/// Windows has no per-process limit that deletion could run into.
pub fn raise_handle_limit() {}

// ── running as administrator ───────────────────────────────────────────────

/// Would restarting as administrator unlock anything?
pub fn can_elevate() -> bool {
    !is_elevated()
}

/// Start this program again with administrator rights, the same arguments and
/// `extra` ones. Windows asks the user; returns whether the new window started.
pub fn restart_elevated(extra: &[String]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut args = OsString::new();
    for a in std::env::args_os().skip(1).chain(extra.iter().map(OsString::from)) {
        if !args.is_empty() {
            args.push(" ");
        }
        args.push(quote(&a));
    }
    let (verb, exe, args) = (wide(OsStr::new("runas")), wide(exe.as_os_str()), wide(&args));
    // SAFETY: NUL-terminated strings that outlive the call; the rest may be null.
    let r = unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), exe.as_ptr(), args.as_ptr(), null(), SW_SHOWNORMAL) };
    r as usize > 32 // documented: anything up to 32 is an error code
}

/// Quote one argument the way the C runtime splits a command line.
pub(super) fn quote(arg: &OsStr) -> OsString {
    use std::os::windows::ffi::OsStringExt;
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    let mut out = vec![QUOTE];
    let mut slashes = 0;
    for c in arg.encode_wide() {
        if c == QUOTE {
            // Backslashes before a quote count double, and the quote needs one more.
            out.extend(std::iter::repeat_n(BACKSLASH, slashes + 1));
        }
        slashes = if c == BACKSLASH { slashes + 1 } else { 0 };
        out.push(c);
    }
    out.extend(std::iter::repeat_n(BACKSLASH, slashes));
    out.push(QUOTE);
    OsString::from_wide(&out)
}

// ── console ────────────────────────────────────────────────────────────────

/// Started by double-click, the console window closes with us. Give the user a
/// chance to read the message first.
pub fn pause_if_standalone() {
    let mut pids = [0u32; 2];
    // SAFETY: the buffer is writable for the length passed.
    let attached = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), 2) };
    if attached == 1 {
        eprintln!("\nPress Enter to close this window.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

/// Turn on ANSI colour codes for a classic console window, if it has them.
pub fn ansi_colors() -> bool {
    ratatui::crossterm::ansi_support::supports_ansi()
}
