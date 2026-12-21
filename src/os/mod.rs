//! Everything that differs between Linux and Windows, behind one interface.
//!
//! The rest of the crate is portable and calls `os::…`; which implementation
//! that is gets decided here. Both sides provide the same items:
//!
//! | item | Linux | Windows |
//! |---|---|---|
//! | [`measure`] | `lstat` per entry, `st_blocks`, `st_nlink` | bulk directory listing by handle, `AllocationSize` |
//! | [`open_paths`] | `/proc/*/{cwd,exe,fd,maps}` | system handle table plus loaded modules |
//! | [`remove_path`] | `openat` / `unlinkat` | `NtOpenFile` relative to a directory handle, POSIX delete |
//! | [`delete_blocker`] | (ownership is checked with [`owner`]) | a trial open for `DELETE` access |
//! | [`fold`] | the path as text | lower-cased: Windows names ignore case |
//!
//! `unsafe` is forbidden on Linux. On Windows it is allowed only inside
//! `os/windows/`, which wraps the Win32 / NT calls std does not offer.

#[cfg(unix)]
#[path = "linux/mod.rs"]
mod imp;
#[cfg(windows)]
#[path = "windows/mod.rs"]
mod imp;

pub use imp::*;
