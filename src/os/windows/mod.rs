//! The Windows side of [`crate::os`].
//!
//! This is the only place in the crate where `unsafe` is allowed. Each block is
//! one Win32 / NT call (or reads a buffer such a call just filled), and nothing
//! unsafe leaks out: the functions exported here are ordinary safe Rust.
//!
//! * [`handle`] opening paths, and turning handles back into paths
//! * [`dir`]    bulk directory listing and disk usage
//! * [`remove`] race-free deletion through directory handles
//! * [`procs`]  which paths running processes hold
//! * [`system`] the current user, administrator rights, drives, the console

#![allow(unsafe_code)]

mod dir;
mod handle;
mod procs;
mod remove;
mod system;

pub use dir::{enterable, measure};
pub use handle::{canonical, fold, key};
pub use procs::open_paths;
pub use remove::remove_path;
pub use system::*;

#[cfg(test)]
mod tests;
