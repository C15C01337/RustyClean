//! Command line interface and the resolved scan configuration.

use crate::os;
use clap::{Parser, Subcommand};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(
    name = "rustyclean",
    version,
    about = "Fast, safety-first disk cleaner for temp files, AI-agent leftovers, dev caches, venvs, node_modules and Docker.",
    long_about = None
)]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Option<Cmd>,

    /// Home directory to analyse [default: your own]
    #[arg(long, global = true, value_name = "DIR")]
    pub home: Option<PathBuf>,

    /// Temp directory to analyse; repeatable
    #[cfg_attr(unix, doc = "[default: /tmp and /var/tmp]")]
    #[cfg_attr(windows, doc = "[default: %TEMP%; as administrator also C:\\Windows\\Temp]")]
    #[arg(long = "tmp", global = true, value_name = "DIR")]
    pub tmp: Vec<PathBuf>,

    /// Directory to search for project artifacts; repeatable
    #[cfg_attr(unix, doc = "[default: home]")]
    #[cfg_attr(windows, doc = "[default: every chosen disk]")]
    #[arg(long = "projects", global = true, value_name = "DIR")]
    pub projects: Vec<PathBuf>,

    /// Disk to scan, like C or D:, or "all"; repeatable. Without it the UI
    /// asks, and `scan` and `clean` cover every disk
    #[cfg(windows)]
    #[arg(long = "disk", global = true, value_name = "DISK", conflicts_with = "home")]
    pub disk: Vec<String>,

    /// Skip Docker (do not call the docker CLI)
    #[arg(long, global = true)]
    pub no_docker: bool,

    /// Skip the project walk (node_modules, venvs, build dirs)
    #[arg(long, global = true)]
    pub no_projects: bool,

    /// Simulate only: never delete anything
    #[arg(long, global = true)]
    pub dry_run: bool,

    /// Scanner threads [default: 2 x CPU cores]
    #[arg(long, global = true, value_name = "N")]
    pub threads: Option<usize>,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Scan and print a prioritised report (no TUI)
    Scan {
        /// Emit JSON instead of a table
        #[arg(long)]
        json: bool,
        /// Rows to show in the table (0 = all)
        #[arg(long, default_value_t = 40)]
        limit: usize,
    },
    /// List every detection rule with its safety level and explanation
    Rules,
    /// Clean every SAFE item without the TUI (asks first unless --yes)
    Clean {
        /// Do not ask for confirmation
        #[arg(long, short)]
        yes: bool,
        /// Also clean items marked REVIEW
        #[arg(long)]
        include_review: bool,
    },
}

#[derive(Debug, Clone)]
pub struct ScanConfig {
    pub home: PathBuf,
    pub cache_dir: PathBuf,
    pub tmp_roots: Vec<PathBuf>,
    pub project_roots: Vec<PathBuf>,
    pub docker: bool,
    pub threads: usize,
    /// The effective user id (always 0 on Windows, which has none).
    pub uid: u32,
    /// The scope was not given on the command line: let the user pick a disk.
    pub ask_disk: bool,
    /// Only look at these disks (their roots). Empty means no restriction.
    pub disks: Vec<PathBuf>,
    /// Project roots were left at their default, so they follow the disks.
    pub whole_disks: bool,
    #[cfg(windows)]
    pub win: crate::windirs::WinDirs,
}

fn canon(p: &Path) -> Option<PathBuf> {
    os::canonical(p).ok().filter(|c| c.is_dir())
}

/// System trees that are never a temp directory. Every entry directly inside a
/// temp root is a deletion candidate, so pointing `--tmp` at one of these (or
/// anything inside it) would offer the whole system up for cleaning.
#[cfg(unix)]
const SYSTEM_TREES: &[&str] =
    &["/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/proc", "/sbin", "/snap", "/sys", "/usr"];

/// Top-level directories that may *contain* temp dirs but are never one.
#[cfg(unix)]
const SYSTEM_TOPS: &[&str] = &["/", "/home", "/media", "/mnt", "/opt", "/root", "/run", "/srv", "/var"];

/// Is `p` a place whose direct children are not disposable?
#[cfg(unix)]
fn is_system_dir(p: &Path, _home: &Path) -> bool {
    SYSTEM_TOPS.iter().any(|s| p == Path::new(s)) || SYSTEM_TREES.iter().any(|s| p.starts_with(s))
}

#[cfg(windows)]
use crate::windirs::is_system_dir;

/// Refuse temp roots whose direct children are not disposable.
fn check_tmp_root(p: &Path, home: &Path) -> Result<(), String> {
    if is_system_dir(p, home) || home.starts_with(p) {
        return Err(format!(
            "refusing --tmp {}: every entry directly inside a temp dir is offered for deletion, \
             and this is a system directory, your home or one of its parents",
            p.display()
        ));
    }
    Ok(())
}

impl Cli {
    pub fn config(&self) -> Result<ScanConfig, String> {
        let custom_home = self.home.is_some();
        let home_raw = match &self.home {
            Some(h) => h.clone(),
            None => os::home_dir()?,
        };
        let home = canon(&home_raw).ok_or_else(|| format!("home directory {} does not exist", home_raw.display()))?;
        if home.parent().is_none() {
            return Err(format!("refusing {} as the home directory; pass --home DIR", home.display()));
        }

        let cache_dir = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && !custom_home)
            .and_then(|p| canon(&p))
            .unwrap_or_else(|| home.join(".cache"));
        // ~/.cache is often a symlink to a bigger disk: work on the real location.
        let cache_dir = canon(&cache_dir).unwrap_or(cache_dir);

        #[cfg(windows)]
        let win = if custom_home {
            crate::windirs::WinDirs::under(&home)
        } else {
            crate::windirs::WinDirs::of_this_machine(&home)
        };

        let tmp_roots: Vec<PathBuf> = if self.tmp.is_empty() {
            #[cfg(unix)]
            let defaults = ["/tmp", "/var/tmp"].map(PathBuf::from);
            // %TEMP% is whatever the user made it: hold it to the same rules as --tmp.
            #[cfg(windows)]
            let defaults = win.default_temp();
            // Checked at its real location, in case one of them is a link.
            defaults.into_iter().filter_map(|p| canon(&p)).filter(|p| check_tmp_root(p, &home).is_ok()).collect()
        } else {
            let mut v = Vec::new();
            for p in &self.tmp {
                let dir = canon(p).ok_or_else(|| format!("temp dir {} does not exist", p.display()))?;
                check_tmp_root(&dir, &home)?;
                v.push(dir);
            }
            v
        };

        let project_roots: Vec<PathBuf> = if self.no_projects {
            Vec::new()
        } else if self.projects.is_empty() {
            vec![home.clone()]
        } else {
            let mut v = Vec::new();
            for p in &self.projects {
                v.push(canon(p).ok_or_else(|| format!("projects dir {} does not exist", p.display()))?);
            }
            v
        };

        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        let cfg = ScanConfig {
            home,
            cache_dir,
            tmp_roots: dedup(tmp_roots),
            project_roots: dedup(project_roots),
            docker: !self.no_docker,
            threads: self.threads.unwrap_or(cores * 2).clamp(2, 128),
            uid: os::uid(),
            ask_disk: false,
            disks: Vec::new(),
            whole_disks: self.projects.is_empty() && !self.no_projects,
            #[cfg(windows)]
            win,
        };
        #[cfg(windows)]
        let cfg = self.choose_disks(cfg)?;
        Ok(cfg)
    }

    /// Apply `--disk`, or find out whether the user should be asked.
    #[cfg(windows)]
    fn choose_disks(&self, mut cfg: ScanConfig) -> Result<ScanConfig, String> {
        let Some(sys) = &cfg.win.system else { return Ok(cfg) }; // --home: a scope of its own
        let all = sys.drives.clone();
        if self.disk.is_empty() || self.disk.iter().any(|d| d.eq_ignore_ascii_case("all")) {
            cfg.ask_disk = self.disk.is_empty() && self.tmp.is_empty() && self.projects.is_empty();
            return Ok(cfg.on_disks(&all));
        }
        let mut chosen = Vec::new();
        for d in &self.disk {
            let root = PathBuf::from(format!("{}:\\", d.trim_end_matches(['\\', '/', ':']).to_ascii_uppercase()));
            if !all.contains(&root) {
                let names: Vec<_> = all.iter().map(|d| d.display().to_string()).collect();
                return Err(format!("no disk {d}; found: {}", names.join(" ")));
            }
            chosen.push(root);
        }
        Ok(cfg.on_disks(&dedup(chosen)))
    }
}

fn dedup(mut v: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    v.retain(|p| seen.insert(p.clone()));
    v
}

impl ScanConfig {
    /// Every root the scanner looks at; deletions must stay strictly inside one.
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut v = vec![self.home.clone()];
        if !self.cache_dir.starts_with(&self.home) {
            v.push(self.cache_dir.clone());
        }
        v.extend(self.tmp_roots.iter().cloned());
        v.extend(self.project_roots.iter().cloned());
        #[cfg(windows)]
        v.extend(self.win.system_places().into_iter().filter(|p| p.contents).map(|p| p.path));
        v.retain(|p| self.covers(p));
        dedup(v)
    }

    /// The same configuration, limited to some disks (given by their roots).
    pub fn on_disks(&self, disks: &[PathBuf]) -> Self {
        let mut c = self.clone();
        c.disks = disks.to_vec();
        if self.whole_disks {
            c.project_roots = disks.to_vec();
        }
        c
    }

    /// Is `p` on a disk that was chosen?
    pub fn covers(&self, p: &Path) -> bool {
        self.disks.is_empty() || self.disks.iter().any(|d| p.starts_with(d))
    }

    /// `C:\Users`: the folder our profile shares with those of other users.
    /// Windows does not tell the scanner whose files it found, so whatever is in
    /// there but not in our own home is left alone. (On Linux, ownership settles
    /// that in the planner.)
    pub fn profiles_dir(&self) -> Option<&Path> {
        // Next to a home at the top of a disk is the whole disk, not other homes.
        let shared = |dir: &&Path| cfg!(windows) && dir.parent().is_some() && !self.disks.iter().any(|d| d == dir);
        self.home.parent().filter(shared)
    }

    /// A configuration for tests: `home` with its `.cache`, and one temp root.
    #[cfg(test)]
    pub fn for_test(home: &Path, tmp: &Path) -> Self {
        ScanConfig {
            cache_dir: home.join(".cache"),
            tmp_roots: vec![tmp.to_path_buf()],
            project_roots: vec![home.to_path_buf()],
            docker: false,
            threads: 4,
            uid: 1000,
            ask_disk: false,
            disks: Vec::new(),
            whole_disks: false,
            #[cfg(windows)]
            win: crate::windirs::WinDirs::under(home),
            home: home.to_path_buf(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<ScanConfig, String> {
        let mut argv = vec!["rustyclean"];
        argv.extend_from_slice(args);
        Cli::try_parse_from(argv).expect("valid arguments").config()
    }

    #[test]
    fn refuses_temp_roots_that_are_not_disposable() {
        let home = os::canonical(&std::env::temp_dir()).unwrap().join(format!("rc-config-{}", std::process::id()));
        std::fs::create_dir_all(home.join("scratch")).unwrap();
        let h = home.to_str().unwrap();

        #[cfg(unix)]
        let system = ["/", "/usr", "/usr/share", "/etc", "/var"];
        #[cfg(windows)]
        let system = ["C:\\", "C:\\Windows", "C:\\windows\\system32", "C:\\Program Files", "C:\\Users"];
        for bad in system.into_iter().chain([h]) {
            let err = parse(&["--home", h, "--tmp", bad]).expect_err(bad);
            assert!(err.contains("refusing --tmp"), "{bad}: {err}");
        }
        let parent = home.parent().unwrap().to_str().unwrap();
        assert!(parse(&["--home", h, "--tmp", parent]).is_err(), "a parent of home");

        let ok = parse(&["--home", h, "--tmp", home.join("scratch").to_str().unwrap()]).unwrap();
        assert_eq!(ok.tmp_roots, vec![home.join("scratch")]);
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        assert!(parse(&["--home", root]).unwrap_err().contains(&format!("refusing {root}")));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn choosing_a_disk_limits_every_root() {
        let base =
            ScanConfig { whole_disks: true, ..ScanConfig::for_test(Path::new("/one/home"), Path::new("/two/tmp")) };
        let c = base.on_disks(&[PathBuf::from("/two")]);
        assert_eq!(c.project_roots, vec![PathBuf::from("/two")]);
        assert_eq!(c.roots(), vec![PathBuf::from("/two/tmp"), PathBuf::from("/two")], "nothing on the other disk");
        assert!(c.covers(Path::new("/two/x")) && !c.covers(Path::new("/one/home")));

        // --projects given: the disks narrow the roots but do not add any.
        let c = ScanConfig { whole_disks: false, ..base }.on_disks(&[PathBuf::from("/one")]);
        assert_eq!(c.roots(), vec![PathBuf::from("/one/home")]);
    }

    #[cfg(windows)]
    #[test]
    fn disk_argument() {
        let system = std::env::var("SystemRoot").unwrap()[..1].to_string();
        for arg in [system.clone(), system.to_lowercase(), format!("{system}:"), format!("{system}:\\")] {
            let c = parse(&["--disk", &arg]).unwrap();
            assert_eq!(c.disks, vec![PathBuf::from(format!("{system}:\\"))]);
            assert!(!c.ask_disk);
        }
        assert!(parse(&[]).unwrap().ask_disk && !parse(&["--disk", "all"]).unwrap().ask_disk);
        assert!(parse(&["--disk", "?"]).unwrap_err().contains("no disk"));
    }
}
