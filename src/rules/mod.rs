//! What rustyclean recognises, and how.
//!
//! * [`catalog`] every [`Rule`](crate::model::Rule): label, safety, why, how it comes back
//! * [`tmp`]     classifies entries of temp directories
//! * [`home`]    fixed locations under `$HOME` and `~/.cache`
//! * [`project`] marker files and build / dependency folders in project trees
//! * [`windows`] fixed locations under `AppData`, `ProgramData` and `C:\Windows`
//!
//! Everything is re-exported here, so callers just use `rules::NODE_MODULES`,
//! `rules::classify_tmp`, ... without caring which file a matcher lives in.

mod catalog;
mod home;
mod project;
mod tmp;
#[cfg(windows)]
mod windows;

pub use catalog::*;
pub use home::*;
pub use project::*;
pub use tmp::*;
#[cfg(windows)]
pub use windows::*;

use std::path::{Path, PathBuf};

/// `base` followed by `rel`, which is written with `/` on every platform.
pub fn under(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    p.extend(rel.split('/'));
    p
}

/// The last component of `p` as a `String` (empty for `/`).
pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}
