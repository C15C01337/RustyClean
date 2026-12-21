//! Paths and handles.
//!
//! Everywhere outside this module paths are in their plain form (`C:\x\y`).
//! They are turned into `\\?\C:\x\y` right before a system call: that form has
//! no 260-character limit and no special names, so a file really called `nul`
//! or `trailing.` (AI agents do create those) can be measured and deleted.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_INFO_BY_HANDLE_CLASS, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileAttributeTagInfo, FileBasicInfo, FileStandardInfo,
    GetFileInformationByHandleEx, GetFinalPathNameByHandleW, OPEN_EXISTING,
};

pub const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const SLASH: u16 = b'/' as u16;
const BACKSLASH: u16 = b'\\' as u16;

/// `s` as NUL-terminated UTF-16.
pub fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// An absolute path in `\\?\` form, NUL-terminated.
pub fn verbatim(p: &Path) -> Vec<u16> {
    let mut w: Vec<u16> = p.as_os_str().encode_wide().map(|c| if c == SLASH { BACKSLASH } else { c }).collect();
    let starts =
        |w: &[u16], s: &str| w.len() >= s.len() && w.iter().copied().zip(s.encode_utf16()).all(|(a, b)| a == b);
    if !starts(&w, r"\\?\") {
        let (skip, prefix) = if starts(&w, r"\\") { (2, r"\\?\UNC\") } else { (0, r"\\?\") };
        w.splice(..skip, prefix.encode_utf16());
    }
    w.push(0);
    w
}

/// The plain form of a path the system returned (`\\?\C:\x` → `C:\x`).
pub fn plain(p: &[u16]) -> PathBuf {
    let s = OsString::from_wide(p);
    if let Some(t) = s.to_str() {
        if let Some(rest) = t.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = t.strip_prefix(r"\\?\").filter(|r| r.as_bytes().get(1) == Some(&b':')) {
            return PathBuf::from(rest);
        }
    }
    PathBuf::from(s)
}

/// The real location of `p`: links resolved, short (8.3) names expanded and
/// letter case as it is on disk.
pub fn canonical(p: &Path) -> io::Result<PathBuf> {
    let real = std::fs::canonicalize(p)?;
    let wide: Vec<u16> = real.as_os_str().encode_wide().collect();
    Ok(plain(&wide))
}

/// `p` as text that compares equal exactly when the paths are the same:
/// Windows file names ignore case and accept both slashes.
pub fn fold(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// `p` in a form that can be compared with `==` and `starts_with`.
pub fn key(p: &Path) -> PathBuf {
    PathBuf::from(fold(p))
}

/// Open an existing file or directory itself, never what a link points to.
/// `path` is NUL-terminated, from [`verbatim`].
pub fn open(path: &[u16], access: u32) -> io::Result<OwnedHandle> {
    open_with(path, access, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
}

/// Open a directory, following links.
pub fn open_target(path: &[u16], access: u32) -> io::Result<OwnedHandle> {
    open_with(path, access, FILE_FLAG_BACKUP_SEMANTICS)
}

fn open_with(path: &[u16], access: u32, flags: u32) -> io::Result<OwnedHandle> {
    debug_assert_eq!(path.last(), Some(&0));
    // SAFETY: `path` is NUL-terminated and outlives the call; the other pointers may be null.
    let h =
        unsafe { CreateFileW(path.as_ptr(), access, SHARE_ALL, null(), OPEN_EXISTING, flags, std::ptr::null_mut()) };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// The path the system has for an open handle, in plain form.
pub fn final_path(h: HANDLE) -> io::Result<PathBuf> {
    let mut buf = [0u16; 1024];
    // SAFETY: the buffer is valid for the length passed; flags 0 = normalized DOS name.
    let n = unsafe { GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
    if n == 0 {
        return Err(io::Error::last_os_error());
    }
    if n < buf.len() {
        return Ok(plain(&buf[..n]));
    }
    // `n` is the size needed, including the NUL.
    let mut buf = vec![0u16; n + 1];
    // SAFETY: as above.
    let n = unsafe { GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(plain(&buf[..n]))
}

/// What an entry is, from its attributes and reparse tag.
#[derive(Clone, Copy)]
pub struct Kind {
    pub attrs: u32,
    pub tag: u32,
}

impl Kind {
    /// Symlinks, junctions and mounted folders: anything that stands for
    /// another place. An unknown tag counts as one, so it is never followed.
    pub fn is_link(self) -> bool {
        const NAME_SURROGATE: u32 = 0x2000_0000;
        self.attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 && (self.tag == 0 || self.tag & NAME_SURROGATE != 0)
    }

    pub fn is_dir(self) -> bool {
        self.attrs & FILE_ATTRIBUTE_DIRECTORY != 0 && !self.is_link()
    }

    /// OneDrive and other cloud placeholders whose content is not on this disk.
    /// Listing such a folder would download it.
    pub fn is_online_only(self) -> bool {
        const MASK: u32 = FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_OFFLINE;
        self.attrs & MASK != 0
    }

    /// Ask an open handle.
    pub fn of(h: BorrowedHandle<'_>) -> io::Result<Kind> {
        let info: FILE_ATTRIBUTE_TAG_INFO = query(h)?;
        Ok(Kind { attrs: info.FileAttributes, tag: info.ReparseTag })
    }
}

/// A plain C struct that `GetFileInformationByHandleEx` fills in, with the
/// class it is documented for.
pub trait FileInfo: Default {
    const CLASS: FILE_INFO_BY_HANDLE_CLASS;
}

impl FileInfo for FILE_ATTRIBUTE_TAG_INFO {
    const CLASS: FILE_INFO_BY_HANDLE_CLASS = FileAttributeTagInfo;
}

impl FileInfo for FILE_BASIC_INFO {
    const CLASS: FILE_INFO_BY_HANDLE_CLASS = FileBasicInfo;
}

impl FileInfo for FILE_STANDARD_INFO {
    const CLASS: FILE_INFO_BY_HANDLE_CLASS = FileStandardInfo;
}

pub fn query<T: FileInfo>(h: BorrowedHandle<'_>) -> io::Result<T> {
    let mut info = T::default();
    // SAFETY: `info` is the struct documented for its class, of the size passed.
    let ok = unsafe {
        GetFileInformationByHandleEx(h.as_raw_handle(), T::CLASS, (&raw mut info).cast(), size_of::<T>() as u32)
    };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(info) }
}
