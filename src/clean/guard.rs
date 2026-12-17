//! The last line of defence before anything is deleted.
//!
//! Every path is checked here right before removal, independent of how it was
//! found. A bug in a rule or in the planner can at worst produce a refused job,
//! never the deletion of a root, of `$HOME`, or of a credential store.

use crate::config::ScanConfig;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Home subdirectories no rule ever points into. Refusing anything *inside*
/// them is cheap insurance for keys, tokens and passwords.
const SENSITIVE_TREES: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".password-store",
    ".pki",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".config/gcloud",
    ".local/share/keyrings",
];

/// Home subdirectories that may contain cleanable children but must never be
/// deleted as a whole.
const PROTECTED_DIRS: &[&str] = &[
    ".config",
    ".local",
    ".local/share",
    ".local/state",
    ".cargo",
    ".rustup",
    "go",
    ".claude",
    ".codex",
    ".cursor-server",
    ".npm",
];

#[derive(Clone, Debug)]
pub struct Guard {
    home: PathBuf,
    allowed: Vec<PathBuf>,
    forbidden: Vec<PathBuf>,
    sensitive: Vec<PathBuf>,
}

impl Guard {
    pub fn new(cfg: &ScanConfig) -> Self {
        let home = cfg.home.clone();
        let mut forbidden = vec![PathBuf::from("/"), home.clone(), cfg.cache_dir.clone()];
        forbidden.extend(PROTECTED_DIRS.iter().map(|rel| home.join(rel)));
        forbidden.extend(cfg.roots());
        let sensitive = SENSITIVE_TREES.iter().map(|rel| home.join(rel)).collect();
        Guard { allowed: cfg.roots(), home, forbidden, sensitive }
    }

    /// `Ok` only for an absolute, normalized path strictly inside a scanned root,
    /// whose parent directories contain no symlink.
    pub fn check(&self, p: &Path) -> Result<(), String> {
        if !p.is_absolute() {
            return Err("refusing a relative path".into());
        }
        if p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
            return Err("refusing a path with . or ..".into());
        }
        if p.components().count() < 3 {
            return Err("refusing a path this close to /".into());
        }
        if self.forbidden.iter().any(|f| f == p) || self.home.starts_with(p) {
            return Err("refusing a protected directory".into());
        }
        if self.sensitive.iter().any(|s| p.starts_with(s)) {
            return Err("refusing a path inside a credential store".into());
        }
        if !self.allowed.iter().any(|r| p.starts_with(r) && p != r) {
            return Err("refusing a path outside the scanned roots".into());
        }
        // No symlinked parent: the parent must resolve to itself.
        if let Some(parent) = p.parent() {
            match fs::canonicalize(parent) {
                Ok(c) if c == parent => {}
                Ok(_) => return Err("refusing: a parent directory is a symlink".into()),
                Err(e) => return Err(format!("cannot resolve parent: {e}")),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{cfg_for, sandbox};
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn guard_rejects_dangerous_paths() {
        let root = sandbox("guard");
        fs::create_dir_all(root.join("home/proj/node_modules")).unwrap();
        fs::create_dir_all(root.join("home/.ssh/cache")).unwrap();
        fs::create_dir_all(root.join("tmp/x")).unwrap();
        let g = Guard::new(&cfg_for(&root));
        assert!(g.check(&root.join("home/proj/node_modules")).is_ok());
        assert!(g.check(&root.join("tmp/x")).is_ok());
        assert!(g.check(&root.join("home")).is_err(), "home itself");
        assert!(g.check(&root.join("tmp")).is_err(), "root itself");
        assert!(g.check(&root.join("home/.cache")).is_err(), "cache dir itself");
        assert!(g.check(&root.join("home/.config")).is_err(), "protected dir");
        assert!(g.check(&root.join("home/.ssh/cache")).is_err(), "inside a credential store");
        assert!(g.check(Path::new("/")).is_err());
        assert!(g.check(Path::new("/usr/lib")).is_err(), "outside roots");
        assert!(g.check(&root.join("home/../etc")).is_err(), "dot-dot");
        assert!(g.check(Path::new("relative/x")).is_err());
        // A symlinked parent pointing elsewhere is refused.
        symlink(root.join("home/proj"), root.join("tmp/sneaky")).unwrap();
        assert!(g.check(&root.join("tmp/sneaky/node_modules")).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
