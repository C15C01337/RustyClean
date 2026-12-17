//! End-to-end tests: run the real binary against a synthetic home and temp dir.
//!
//! Every invocation passes `--home`, `--tmp` and `--no-docker`, so these tests
//! never look at (let alone clean) the machine they run on.

use serde_json::Value;
use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

const DAY: u64 = 86_400;

/// A throw-away home + tmp pair, removed on drop.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!("rc-e2e-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("home")).unwrap();
        fs::create_dir_all(root.join("tmp")).unwrap();
        Fixture { root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// Create a file (and its parents) with `len` bytes.
    fn file(&self, rel: &str, len: usize) -> PathBuf {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![b'x'; len]).unwrap();
        p
    }

    fn run(&self, args: &[&str]) -> Output {
        let (home, tmp) = (self.home(), self.tmp());
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustyclean"));
        cmd.arg("--home").arg(&home).arg("--tmp").arg(&tmp).arg("--no-docker").args(args);
        cmd.env_remove("XDG_CACHE_HOME").env_remove("XDG_STATE_HOME");
        cmd.output().expect("binary runs")
    }

    fn scan(&self) -> Vec<Value> {
        let out = self.run(&["scan", "--json"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let doc: Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
        doc["items"].as_array().expect("items array").clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Set atime and mtime of everything under `p` (children first) to `days` ago.
fn age(p: &Path, days: u64) {
    let t = SystemTime::now() - Duration::from_secs(days * DAY);
    let times = FileTimes::new().set_accessed(t).set_modified(t);
    let md = fs::symlink_metadata(p).unwrap();
    if md.is_dir() {
        for e in fs::read_dir(p).unwrap() {
            age(&e.unwrap().path(), days);
        }
    }
    if !md.file_type().is_symlink() {
        File::open(p).unwrap().set_times(times).unwrap();
    }
}

fn find<'a>(items: &'a [Value], rule: &str, path: &Path) -> Option<&'a Value> {
    let path = path.to_str().unwrap();
    items.iter().find(|it| it["rule"] == rule && it["paths"].as_array().unwrap().iter().any(|p| p == path))
}

fn safety(items: &[Value], rule: &str, path: &Path) -> String {
    find(items, rule, path).unwrap_or_else(|| panic!("no {rule} item for {}: {items:#?}", path.display()))["safety"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A home with one example of each safety outcome.
fn populated(tag: &str) -> Fixture {
    let fx = Fixture::new(tag);
    fx.file("home/code/webapp/package.json", 20);
    fx.file("home/code/webapp/node_modules/left-pad/index.js", 64 * 1024);
    fx.file("home/code/api/Cargo.toml", 20);
    fx.file("home/code/api/target/debug/api", 256 * 1024);
    fx.file("home/code/notebook/.venv/pyvenv.cfg", 40);
    fx.file("home/code/notebook/.venv/lib/site.py", 8 * 1024);
    fx.file("home/.cache/pip/http/wheel.bin", 128 * 1024);
    fx.file("tmp/stale-export/data.bin", 2 * 1024 * 1024);
    fx.file("tmp/clone/.git/HEAD", 20);
    fx.file("tmp/.X11-unix/X0", 0);
    age(&fx.root, 40);
    // Touched today: the project someone is working on right now.
    fx.file("home/code/live/package.json", 20);
    fx.file("home/code/live/node_modules/react/index.js", 32 * 1024);
    fx
}

#[test]
fn scan_reports_items_with_the_right_safety() {
    let fx = populated("scan");
    let items = fx.scan();
    let (h, t) = (fx.home(), fx.tmp());

    assert_eq!(safety(&items, "NODE_MODULES", &h.join("code/webapp/node_modules")), "safe");
    assert_eq!(safety(&items, "RUST_TARGET", &h.join("code/api/target")), "safe");
    assert_eq!(safety(&items, "PIP_CACHE", &h.join(".cache/pip")), "safe");
    assert_eq!(safety(&items, "TMP_STALE", &t.join("stale-export")), "safe");
    // No requirements.txt / pyproject.toml next to it: maybe not reproducible.
    assert_eq!(safety(&items, "PY_VENV", &h.join("code/notebook/.venv")), "review");
    // Modified today.
    assert_eq!(safety(&items, "NODE_MODULES", &h.join("code/live/node_modules")), "review");
    // A git checkout may hold unpushed work.
    assert_eq!(safety(&items, "TMP_GIT", &t.join("clone")), "review");
    assert_eq!(safety(&items, "SYSTEM_TMP", &t.join(".X11-unix")), "locked");

    for it in &items {
        for key in ["name", "rule", "category", "safety", "bytes", "why", "regen", "paths", "action"] {
            assert!(!it[key].is_null(), "{key} missing in {it}");
        }
    }
}

#[test]
fn clean_deletes_only_safe_items_and_dry_run_deletes_nothing() {
    let fx = populated("clean");
    let (h, t) = (fx.home(), fx.tmp());
    let safe =
        [h.join("code/webapp/node_modules"), h.join("code/api/target"), h.join(".cache/pip"), t.join("stale-export")];
    let kept = [h.join("code/notebook/.venv"), h.join("code/live/node_modules"), t.join("clone"), t.join(".X11-unix")];
    let sources = [h.join("code/webapp/package.json"), h.join("code/api/Cargo.toml")];

    let out = fx.run(&["--dry-run", "clean", "--yes"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("Would free"));
    assert!(safe.iter().chain(&kept).all(|p| p.exists()), "dry run deleted something");

    let out = fx.run(&["clean", "--yes"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    for p in &safe {
        assert!(!p.exists(), "{} should be gone\n{stdout}", p.display());
    }
    for p in kept.iter().chain(&sources) {
        assert!(p.exists(), "{} must survive", p.display());
    }

    let log = h.join(".local/state/rustyclean/history.jsonl");
    let text = fs::read_to_string(&log).expect("history written");
    assert_eq!(text.lines().count(), safe.len());
    use std::os::unix::fs::MetadataExt;
    assert_eq!(fs::metadata(&log).unwrap().mode() & 0o777, 0o600, "history is private");
}

#[test]
fn clean_never_follows_a_symlink_out_of_the_tree() {
    let fx = Fixture::new("symlink");
    let precious = fx.file("outside/precious.txt", 10);
    fx.file("home/code/app/package.json", 20);
    fx.file("home/code/app/node_modules/pkg/index.js", 4096);
    std::os::unix::fs::symlink(precious.parent().unwrap(), fx.home().join("code/app/node_modules/escape")).unwrap();
    age(&fx.root, 40);

    // The fresh symlink itself makes the tree look "modified today" (REVIEW),
    // which is correct; include REVIEW items so the deletion path is exercised.
    let out = fx.run(&["clean", "--yes", "--include-review"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!fx.home().join("code/app/node_modules").exists());
    assert_eq!(fs::read(&precious).unwrap(), vec![b'x'; 10], "symlink target untouched");
}

#[test]
fn refuses_roots_that_would_expose_the_system_or_home() {
    let fx = Fixture::new("roots");
    let home = fx.home();
    for tmp in [Path::new("/"), Path::new("/usr"), Path::new("/etc"), home.as_path()] {
        let out = Command::new(env!("CARGO_BIN_EXE_rustyclean"))
            .arg("--home")
            .arg(&home)
            .arg("--tmp")
            .arg(tmp)
            .args(["--no-docker", "scan"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "--tmp {} must be refused", tmp.display());
        assert!(String::from_utf8_lossy(&out.stderr).contains("refusing --tmp"));
    }
}

#[test]
fn terminal_escapes_in_file_names_are_neutralised() {
    // Any local user can name a file in a shared temp dir; printing that name
    // raw would let them drive the terminal (retitle it, write the clipboard).
    let fx = Fixture::new("escape");
    fx.file("tmp/evil\u{1b}]0;pwned\u{7}name.bin", 2 * 1024 * 1024);
    age(&fx.root, 40);
    let out = fx.run(&["scan", "--limit", "0"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(!stdout.contains('\u{1b}') && !stdout.contains('\u{7}'), "raw control characters printed");
    assert!(stdout.contains("evil\\u{1b}]0;pwned\\u{7}name.bin"), "{stdout}");
}

#[test]
fn conda_cache_is_cleaned_with_conda_only_when_we_own_it() {
    let fx = Fixture::new("conda");
    fx.file("home/miniconda3/pkgs/numpy-2.0/lib.so", 64 * 1024);
    let conda = fx.file("home/miniconda3/bin/conda", 10);
    age(&fx.root, 40);
    let items = fx.scan();
    let it = find(&items, "CONDA_PKGS", &fx.home().join("miniconda3/pkgs")).expect("conda pkgs found");
    assert_eq!(it["action"]["type"], "command");
    assert_eq!(it["action"]["program"], conda.to_str().unwrap());
    assert_eq!(it["safety"], "safe");
}

#[test]
fn rules_lists_the_whole_catalog() {
    let out = Command::new(env!("CARGO_BIN_EXE_rustyclean")).arg("rules").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for cat in ["AI Agents", "Browser Automation", "Temp Files", "node_modules", "Docker", "ML Models"] {
        assert!(text.contains(cat), "{cat} missing");
    }
}
