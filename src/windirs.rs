//! The well-known folders of a Windows machine, and which of them are off limits.

use crate::os;
use std::path::{Path, PathBuf};

/// Where Windows and its programs keep their data.
#[derive(Clone, Debug)]
pub struct WinDirs {
    /// `%LOCALAPPDATA%`: caches and data tied to this machine.
    pub local: PathBuf,
    /// `%APPDATA%`: settings, and the caches of Electron apps.
    pub roaming: PathBuf,
    /// Data of low-integrity (sandboxed) programs.
    pub local_low: PathBuf,
    /// Machine-wide folders; `None` with a `--home` override, so that such a
    /// scan stays inside the folder it was pointed at.
    pub system: Option<SystemDirs>,
}

#[derive(Clone, Debug)]
pub struct SystemDirs {
    /// `C:\Windows`
    pub windows: PathBuf,
    /// `C:\ProgramData`
    pub program_data: PathBuf,
    /// The drive Windows is on: `C:\`
    pub drive: PathBuf,
    /// The roots of every disk found.
    pub drives: Vec<PathBuf>,
    /// Running as administrator: system leftovers may be deleted.
    pub elevated: bool,
}

/// Folder names that mark a place for code when they sit at the top of a drive.
const CODE_FOLDERS: &[&str] =
    &["code", "dev", "develop", "git", "github", "projects", "repo", "repos", "source", "src", "work", "workspace"];

/// Is this top-level folder of a disk a place for code?
pub fn is_code_folder(name: &str) -> bool {
    CODE_FOLDERS.contains(&name.to_lowercase().as_str())
}

/// An environment variable that holds an existing absolute path.
pub fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).and_then(|p| os::canonical(&p).ok())
}

impl WinDirs {
    /// The folders inside some other home directory.
    pub fn under(home: &Path) -> Self {
        let data = home.join("AppData");
        WinDirs {
            local: data.join("Local"),
            roaming: data.join("Roaming"),
            local_low: data.join("LocalLow"),
            system: None,
        }
    }

    /// The folders of the current user, plus the machine-wide ones.
    pub fn of_this_machine(home: &Path) -> Self {
        let d = Self::under(home);
        let windows = os::windows_dir();
        let drive = windows.ancestors().last().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(r"C:\"));
        WinDirs {
            local: env_dir("LOCALAPPDATA").unwrap_or(d.local),
            roaming: env_dir("APPDATA").unwrap_or(d.roaming),
            local_low: d.local_low,
            system: Some(SystemDirs {
                program_data: os::program_data().unwrap_or_else(|| drive.join("ProgramData")),
                drives: os::disks().into_iter().map(|d| d.root).collect(),
                elevated: os::is_elevated(),
                windows,
                drive,
            }),
        }
    }

    /// `%TEMP%`, its low-integrity sibling and (as administrator) the one
    /// services use.
    pub fn default_temp(&self) -> Vec<PathBuf> {
        let Some(sys) = &self.system else { return vec![self.local.join("Temp")] };
        let mut v = vec![env_dir("TEMP").unwrap_or_else(|| self.local.join("Temp")), self.local_low.join("Temp")];
        if sys.elevated {
            v.push(sys.windows.join("Temp"));
        }
        v
    }

    /// The folders and files inside Windows' own trees that may be cleaned.
    /// Empty unless running as administrator.
    pub fn system_places(&self) -> Vec<crate::rules::Place> {
        match &self.system {
            Some(s) if s.elevated => crate::rules::system_places(s),
            _ => Vec::new(),
        }
    }
}

/// Is `p` a place whose direct children are not disposable? A drive, anything
/// that belongs to Windows or installed programs, and the profile folders.
pub fn is_system_dir(p: &Path, home: &Path) -> bool {
    let q = os::key(p);
    let is = |other: PathBuf| q == os::key(&other);
    let Some(sys) = WinDirs::of_this_machine(home).system else { return true };
    // C:\Windows\Temp is the one real temp folder in there.
    if is(sys.windows.join("Temp")) {
        return false;
    }
    let data = home.join("AppData");
    p.parent().is_none()
        || is(sys.drive.join("Users"))
        || is(data.clone())
        || ["Local", "Roaming", "LocalLow"].iter().any(|d| is(data.join(d)))
        || protected_trees(&sys).iter().any(|t| q.starts_with(os::key(t)))
}

/// Trees that belong to Windows or to installed programs. Nothing in them is
/// ever deleted, except what [`rules::system_places`](crate::rules::system_places)
/// lists.
pub fn protected_trees(sys: &SystemDirs) -> Vec<PathBuf> {
    let mut v = vec![sys.windows.clone(), sys.program_data.clone()];
    v.extend(os::program_files());
    for d in &sys.drives {
        // `$Recycle.Bin` is emptied with Windows' own command only.
        const NAMES: &[&str] = &[
            "$Recycle.Bin",
            "System Volume Information",
            "Recovery",
            "Boot",
            "EFI",
            "Program Files",
            "Program Files (x86)",
            "ProgramData",
            "Windows",
            "Windows.old",
            "WindowsApps",
            "WpSystem",
        ];
        v.extend(NAMES.iter().map(|n| d.join(n)));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_folders_are_never_temp_roots() {
        let home = Path::new(r"C:\Users\someone");
        for bad in [
            r"C:\",
            r"D:\",
            r"C:\WINDOWS",
            r"C:\Windows\System32",
            r"C:\Program Files\App",
            r"C:\ProgramData",
            r"C:\Users",
            r"C:\Users\someone\AppData\Local",
        ] {
            assert!(is_system_dir(Path::new(bad), home), "{bad}");
        }
        for ok in [r"C:\Windows\Temp", r"C:\tmp", r"D:\scratch", r"C:\Users\someone\AppData\Local\Temp"] {
            assert!(!is_system_dir(Path::new(ok), home), "{ok}");
        }
    }

    #[test]
    fn a_home_override_stays_inside_that_home() {
        let home = Path::new(r"C:\fixture\home");
        let d = WinDirs::under(home);
        assert!(d.system.is_none() && d.system_places().is_empty());
        assert!(d.default_temp().iter().chain([&d.local, &d.roaming, &d.local_low]).all(|p| p.starts_with(home)));
    }
}
