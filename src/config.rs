//! Command line interface and the resolved scan configuration.

use clap::{Parser, Subcommand};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(
    name = "rustyclean",
    version,
    about = "Fast, safety-first disk cleaner for /tmp, AI-agent leftovers, dev caches, venvs, node_modules and Docker.",
    long_about = None
)]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Option<Cmd>,

    /// Home directory to analyse [default: $HOME]
    #[arg(long, global = true, value_name = "DIR")]
    pub home: Option<PathBuf>,

    /// Temp directory to analyse; repeatable [default: /tmp and /var/tmp]
    #[arg(long = "tmp", global = true, value_name = "DIR")]
    pub tmp: Vec<PathBuf>,

    /// Directory to search for project artifacts; repeatable [default: home]
    #[arg(long = "projects", global = true, value_name = "DIR")]
    pub projects: Vec<PathBuf>,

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
    pub uid: u32,
}

fn canon(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok().filter(|c| c.is_dir())
}

/// System trees that are never a temp directory. Every entry directly inside a
/// temp root is a deletion candidate, so pointing `--tmp` at one of these (or
/// anything inside it) would offer the whole system up for cleaning.
const SYSTEM_TREES: &[&str] =
    &["/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/proc", "/sbin", "/snap", "/sys", "/usr"];

/// Top-level directories that may *contain* temp dirs but are never one.
const SYSTEM_TOPS: &[&str] = &["/", "/home", "/media", "/mnt", "/opt", "/root", "/run", "/srv", "/var"];

/// Refuse temp roots whose direct children are not disposable.
fn check_tmp_root(p: &Path, home: &Path) -> Result<(), String> {
    let system = SYSTEM_TOPS.iter().any(|s| p == Path::new(s)) || SYSTEM_TREES.iter().any(|s| p.starts_with(s));
    if system || home.starts_with(p) {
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
            None => std::env::var_os("HOME").map(PathBuf::from).ok_or("HOME is not set; pass --home")?,
        };
        let home = canon(&home_raw).ok_or_else(|| format!("home directory {} does not exist", home_raw.display()))?;
        if home == Path::new("/") {
            return Err("refusing / as the home directory; pass --home DIR".into());
        }

        let cache_dir = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && !custom_home)
            .and_then(|p| canon(&p))
            .unwrap_or_else(|| home.join(".cache"));
        // ~/.cache is often a symlink to a bigger disk: work on the real location.
        let cache_dir = canon(&cache_dir).unwrap_or(cache_dir);

        let tmp_roots: Vec<PathBuf> = if self.tmp.is_empty() {
            ["/tmp", "/var/tmp"].iter().filter_map(|p| canon(Path::new(p))).collect()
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
        Ok(ScanConfig {
            home,
            cache_dir,
            tmp_roots: dedup(tmp_roots),
            project_roots: dedup(project_roots),
            docker: !self.no_docker,
            threads: self.threads.unwrap_or(cores * 2).clamp(2, 128),
            uid: rustix::process::geteuid().as_raw(),
        })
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
        dedup(v)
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
        let home = std::env::temp_dir().canonicalize().unwrap().join(format!("rc-config-{}", std::process::id()));
        std::fs::create_dir_all(home.join("scratch")).unwrap();
        let h = home.to_str().unwrap();

        for bad in ["/", "/usr", "/usr/share", "/etc", "/var", h] {
            let err = parse(&["--home", h, "--tmp", bad]).expect_err(bad);
            assert!(err.contains("refusing --tmp"), "{bad}: {err}");
        }
        let parent = home.parent().unwrap().to_str().unwrap();
        assert!(parse(&["--home", h, "--tmp", parent]).is_err(), "a parent of home");

        let ok = parse(&["--home", h, "--tmp", home.join("scratch").to_str().unwrap()]).unwrap();
        assert_eq!(ok.tmp_roots, vec![home.join("scratch")]);
        assert!(parse(&["--home", "/"]).unwrap_err().contains("refusing /"));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
