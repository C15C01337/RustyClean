//! The last line of defence before anything is deleted.
//!
//! Every path is checked here right before removal, independent of how it was
//! found. A bug in a rule or in the planner can at worst produce a refused job,
//! never the deletion of a root, of the home directory, of a credential store,
//! or (on Windows) of anything that belongs to the system or to a program.

use crate::config::ScanConfig;
use crate::os;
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
    // Windows: saved credentials, the keys that encrypt them, certificates.
    "AppData/Roaming/Microsoft/Credentials",
    "AppData/Roaming/Microsoft/Crypto",
    "AppData/Roaming/Microsoft/Protect",
    "AppData/Roaming/Microsoft/SystemCertificates",
    "AppData/Roaming/Microsoft/Vault",
    "AppData/Roaming/gnupg",
    "AppData/Roaming/gcloud",
    "AppData/Local/Microsoft/Credentials",
    "AppData/Local/Microsoft/Vault",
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
    "AppData",
    "AppData/Local",
    "AppData/LocalLow",
    "AppData/Roaming",
    "AppData/Local/Microsoft",
    "AppData/Local/Packages",
    "AppData/Local/Programs",
    "AppData/Roaming/Microsoft",
    "Desktop",
    "Documents",
    "Downloads",
    "Music",
    "Pictures",
    "Videos",
    "OneDrive",
];

/// Names that hold logins, messages or settings of browsers and desktop apps.
/// They sit right next to the caches we do delete, so they are refused by name.
const APP_DATA_NAMES: &[&str] = &[
    "bookmarks",
    "cookies",
    "extensions",
    "history",
    "indexeddb",
    "local extension settings",
    "local state",
    "local storage",
    "login data",
    "network",
    "preferences",
    "session storage",
    "user data",
    "web data",
];

/// A path must have at least this many components (counting the root, and on
/// Windows the drive), so that nothing at the very top of a disk can go.
const MIN_COMPONENTS: usize = if cfg!(windows) { 4 } else { 3 };

/// All paths are kept as [`os::key`]s, so comparing them follows the rules of
/// the file system (Windows ignores case).
#[derive(Clone, Debug)]
pub struct Guard {
    home: PathBuf,
    /// Where the profiles of other users are (Windows).
    profiles: Option<PathBuf>,
    allowed: Vec<PathBuf>,
    forbidden: Vec<PathBuf>,
    sensitive: Vec<PathBuf>,
    /// Where programs keep their data; they can be moved (Windows).
    app_data: Vec<PathBuf>,
    /// Trees that belong to the system or to installed programs (Windows).
    system: Vec<PathBuf>,
    /// The few places inside those that may be emptied, and single files there.
    system_places: Vec<PathBuf>,
    system_files: Vec<PathBuf>,
}

impl Guard {
    pub fn new(cfg: &ScanConfig) -> Self {
        let keys = |v: Vec<PathBuf>| -> Vec<PathBuf> { v.iter().map(|p| os::key(p)).collect() };
        let in_home = |rels: &[&str]| -> Vec<PathBuf> { rels.iter().map(|rel| os::key(&cfg.home.join(rel))).collect() };
        let mut forbidden = vec![os::key(Path::new("/")), os::key(&cfg.home), os::key(&cfg.cache_dir)];
        forbidden.extend(in_home(PROTECTED_DIRS));
        forbidden.extend(keys(cfg.roots()));
        #[cfg(unix)]
        let (system, system_places, system_files) = Default::default();
        #[cfg(windows)]
        let (system, system_places, system_files) = {
            // Of this machine, whatever the scan was limited to.
            let machine = crate::windirs::WinDirs::of_this_machine(&cfg.home).system;
            let trees = machine.as_ref().map(crate::windirs::protected_trees).unwrap_or_default();
            let (mut places, mut files) = (cfg.tmp_roots.clone(), Vec::new());
            for p in cfg.win.system_places() {
                if p.contents { &mut places } else { &mut files }.push(p.path);
            }
            (keys(trees), keys(places), keys(files))
        };
        #[cfg(unix)]
        let app_data = Vec::new();
        #[cfg(windows)]
        let app_data = keys(vec![
            cfg.home.join("AppData"),
            cfg.win.local.clone(),
            cfg.win.roaming.clone(),
            cfg.win.local_low.clone(),
        ]);
        Guard {
            home: os::key(&cfg.home),
            profiles: cfg.profiles_dir().map(os::key),
            allowed: keys(cfg.roots()),
            forbidden,
            sensitive: in_home(SENSITIVE_TREES),
            app_data,
            system,
            system_places,
            system_files,
        }
    }

    /// `Ok` only for an absolute, normalized path strictly inside a scanned root,
    /// whose parent directories contain no link.
    pub fn check(&self, path: &Path) -> Result<(), String> {
        if !path.is_absolute() {
            return Err("refusing a relative path".into());
        }
        if path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
            return Err("refusing a path with . or ..".into());
        }
        if path.components().count() < MIN_COMPONENTS && !self.system_files.contains(&os::key(path)) {
            return Err("refusing a path this close to the top of the disk".into());
        }
        let p = os::key(path);
        if self.forbidden.contains(&p) || self.home.starts_with(&p) {
            return Err("refusing a protected directory".into());
        }
        if cfg!(windows) && p.parent() == self.home.parent() {
            return Err("refusing a user's whole profile".into());
        }
        if self.in_other_profile(&p) {
            return Err("refusing something in the profile of another user".into());
        }
        if self.sensitive.iter().any(|s| p.starts_with(s) || s.starts_with(&p)) {
            return Err("refusing a path inside a credential store".into());
        }
        let inside = |roots: &[PathBuf]| roots.iter().any(|r| p.starts_with(r) && p != *r);
        if self.system.iter().any(|t| p.starts_with(t) || t.starts_with(&p))
            && !inside(&self.system_places)
            && !self.system_files.contains(&p)
        {
            return Err("refusing something that belongs to Windows or to an installed program".into());
        }
        if self.app_data.iter().any(|d| p.starts_with(d))
            && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| APP_DATA_NAMES.contains(&n))
        {
            return Err("refusing an app's own data".into());
        }
        if !inside(&self.allowed) && !self.system_files.contains(&p) {
            return Err("refusing a path outside the scanned roots".into());
        }
        // No linked parent: the parent must resolve to itself.
        if let Some(parent) = path.parent() {
            match os::canonical(parent) {
                Ok(c) if os::key(&c) == os::key(parent) => {}
                Ok(_) => return Err("refusing: a parent directory is a link".into()),
                Err(e) => return Err(format!("cannot resolve parent: {e}")),
            }
        }
        Ok(())
    }

    /// Next to our own profile rather than in it, and not because a scan root
    /// was pointed there.
    fn in_other_profile(&self, p: &Path) -> bool {
        let Some(users) = &self.profiles else { return false };
        let asked_for = |r: &PathBuf| r.starts_with(users) && r != users && p.starts_with(r);
        p.starts_with(users) && !p.starts_with(&self.home) && !self.allowed.iter().any(asked_for)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{cfg_for, sandbox};
    use super::*;
    use std::fs;

    #[test]
    fn guard_rejects_dangerous_paths() {
        let root = sandbox("guard");
        fs::create_dir_all(root.join("home/proj/node_modules")).unwrap();
        fs::create_dir_all(root.join("home/.ssh/cache")).unwrap();
        fs::create_dir_all(root.join("home/Documents")).unwrap();
        fs::create_dir_all(root.join("tmp/x")).unwrap();
        let g = Guard::new(&cfg_for(&root));
        assert!(g.check(&root.join("home/proj/node_modules")).is_ok());
        assert!(g.check(&root.join("tmp/x")).is_ok());
        assert!(g.check(&root.join("home")).is_err(), "home itself");
        assert!(g.check(&root.join("tmp")).is_err(), "root itself");
        assert!(g.check(&root.join("home/.cache")).is_err(), "cache dir itself");
        assert!(g.check(&root.join("home/.config")).is_err(), "protected dir");
        assert!(g.check(&root.join("home/Documents")).is_err(), "protected dir");
        assert!(g.check(&root.join("home/.ssh/cache")).is_err(), "inside a credential store");
        assert!(g.check(Path::new("/")).is_err());
        assert!(g.check(Path::new("/usr/lib")).is_err(), "outside roots");
        assert!(g.check(&root.join("home/../etc")).is_err(), "dot-dot");
        assert!(g.check(Path::new("relative/x")).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn guard_rejects_a_linked_parent() {
        let root = sandbox("guard-link");
        fs::create_dir_all(root.join("home/proj/node_modules")).unwrap();
        fs::create_dir_all(root.join("tmp")).unwrap();
        std::os::unix::fs::symlink(root.join("home/proj"), root.join("tmp/sneaky")).unwrap();
        let g = Guard::new(&cfg_for(&root));
        assert!(g.check(&root.join("tmp/sneaky/node_modules")).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn guard_knows_windows() {
        use crate::windirs::WinDirs;
        let home = crate::os::canonical(&crate::os::home_dir().unwrap()).unwrap();
        let mut cfg = ScanConfig::for_test(&home, &home.join("AppData").join("Local").join("Temp"));
        cfg.win = WinDirs::of_this_machine(&home);
        cfg.win.system.as_mut().unwrap().elevated = true; // the most permissive case
        let drive = cfg.win.system.as_ref().unwrap().drive.clone();
        cfg.whole_disks = true;
        let g = Guard::new(&cfg.on_disks(std::slice::from_ref(&drive)));

        let why = |p: PathBuf| g.check(&p).expect_err(&p.display().to_string());
        for rel in [
            r"Windows\System32",
            r"WINDOWS\winsxs\x",
            r"Windows\Installer\1.msi",
            r"windows\SoftwareDistribution\DataStore",
            r"Windows\SoftwareDistribution\Download", // only what is inside it
            r"Program Files\App\node_modules",
            r"PROGRAM FILES (x86)\App\cache",
            r"ProgramData\Package Cache\x",
            r"$Recycle.Bin\S-1-5-21\x",
        ] {
            let e = why(drive.join(rel));
            assert!(e.contains("belongs to Windows") || e.contains("protected directory"), "{rel}: {e}");
        }
        assert!(why(drive.join("projects")).contains("close to the top"));
        // The same with `--home`, which looks at no system folder itself.
        let mut closed = ScanConfig::for_test(&home.join("fixture"), &home.join("fixture-tmp"));
        closed.project_roots = vec![drive.clone()];
        for rel in [r"Windows\System32\x", r"Program Files\App\node_modules"] {
            let e = Guard::new(&closed).check(&drive.join(rel)).unwrap_err();
            assert!(e.contains("belongs to Windows"), "{rel}: {e}");
        }
        assert!(why(home.with_file_name("someone-else")).contains("whole profile"));
        for rel in [r"AppData\Roaming\Discord\Local Storage", r"APPDATA\Local\Google\Chrome\User Data\Default\History"]
        {
            assert!(why(home.join(rel)).contains("app's own data"), "{rel}");
        }
        assert!(why(home.join(r"AppData\Roaming\Microsoft\Protect\S-1-5")).contains("credential"));
        assert!(why(home.join(r"appdata\local")).contains("protected directory"));
    }
}
