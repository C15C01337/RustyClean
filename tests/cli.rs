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

/// The program under test. `RUSTYCLEAN_BIN` overrides it, to run these tests on
/// another machine than the one that built them.
fn rustyclean() -> Command {
    Command::new(std::env::var_os("RUSTYCLEAN_BIN").unwrap_or_else(|| env!("CARGO_BIN_EXE_rustyclean").into()))
}

/// The real location of `p`, without the `\\?\` that Windows puts in front.
fn real(p: &Path) -> PathBuf {
    let p = p.canonicalize().unwrap();
    p.to_str().unwrap().strip_prefix(r"\\?\").map(PathBuf::from).unwrap_or(p.clone())
}

/// A directory link that must never be followed.
fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    // A junction: unlike a symlink it needs no special rights.
    #[cfg(windows)]
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap().status.success());
}

/// Running as administrator on Windows (at a high integrity level)?
fn elevated() -> bool {
    cfg!(windows) && {
        let out = Command::new("whoami").arg("/groups").output().unwrap();
        String::from_utf8_lossy(&out.stdout).contains("S-1-16-12288")
    }
}

/// A throw-away home + tmp pair, removed on drop.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let root = real(&std::env::temp_dir()).join(format!("rc-e2e-{tag}-{}", std::process::id()));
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

    /// `rel` is written with `/` on every platform.
    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.root.clone(), |p, c| p.join(c))
    }

    /// Create a file (and its parents) with `len` bytes.
    fn file(&self, rel: &str, len: usize) -> PathBuf {
        let p = self.path(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![b'x'; len]).unwrap();
        p
    }

    fn run(&self, args: &[&str]) -> Output {
        let (home, tmp) = (self.home(), self.tmp());
        let mut cmd = rustyclean();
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

/// Set the times of everything under `p` (children first) to `days` ago.
fn age(p: &Path, days: u64) {
    let t = SystemTime::now() - Duration::from_secs(days * DAY);
    let times = FileTimes::new().set_accessed(t).set_modified(t);
    #[cfg(windows)]
    let times = std::os::windows::fs::FileTimesExt::set_created(times, t);
    let md = fs::symlink_metadata(p).unwrap();
    if md.is_dir() {
        for e in fs::read_dir(p).unwrap() {
            age(&e.unwrap().path(), days);
        }
    }
    if !md.file_type().is_symlink() {
        open_for_times(p).set_times(times).unwrap();
    }
}

#[cfg(unix)]
fn open_for_times(p: &Path) -> File {
    File::open(p).unwrap()
}

#[cfg(windows)]
fn open_for_times(p: &Path) -> File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000; // needed to open a folder
    let mut o = fs::OpenOptions::new();
    o.access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(p).unwrap()
}

/// `base/rel`, with the separators of this platform.
fn under(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(base.to_path_buf(), |p, c| p.join(c))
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

    assert_eq!(safety(&items, "NODE_MODULES", &under(&h, "code/webapp/node_modules")), "safe");
    assert_eq!(safety(&items, "RUST_TARGET", &under(&h, "code/api/target")), "safe");
    assert_eq!(safety(&items, "PIP_CACHE", &under(&h, ".cache/pip")), "safe");
    assert_eq!(safety(&items, "TMP_STALE", &t.join("stale-export")), "safe");
    // No requirements.txt / pyproject.toml next to it: maybe not reproducible.
    assert_eq!(safety(&items, "PY_VENV", &under(&h, "code/notebook/.venv")), "review");
    // Modified today.
    assert_eq!(safety(&items, "NODE_MODULES", &under(&h, "code/live/node_modules")), "review");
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
    let safe = [
        under(&h, "code/webapp/node_modules"),
        under(&h, "code/api/target"),
        under(&h, ".cache/pip"),
        t.join("stale-export"),
    ];
    let kept =
        [under(&h, "code/notebook/.venv"), under(&h, "code/live/node_modules"), t.join("clone"), t.join(".X11-unix")];
    let sources = [under(&h, "code/webapp/package.json"), under(&h, "code/api/Cargo.toml")];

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

    let rel = if cfg!(windows) { "AppData/Local/RustyClean" } else { ".local/state/rustyclean" };
    let log = under(&h, rel).join("history.jsonl");
    let text = fs::read_to_string(&log).expect("history written");
    assert_eq!(text.lines().count(), safe.len());
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::MetadataExt::mode(&fs::metadata(&log).unwrap()) & 0o777, 0o600, "history is private");
}

#[test]
fn clean_never_follows_a_link_out_of_the_tree() {
    let fx = Fixture::new("symlink");
    let precious = fx.file("outside/precious.txt", 10);
    fx.file("home/code/app/package.json", 20);
    fx.file("home/code/app/node_modules/pkg/index.js", 4096);
    link_dir(precious.parent().unwrap(), &fx.path("home/code/app/node_modules/escape"));
    age(&fx.root, 40);

    // The fresh link itself makes the tree look "modified today" (REVIEW),
    // which is correct; include REVIEW items so the deletion path is exercised.
    let out = fx.run(&["clean", "--yes", "--include-review"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!fx.path("home/code/app/node_modules").exists());
    assert_eq!(fs::read(&precious).unwrap(), vec![b'x'; 10], "link target untouched");
}

#[test]
fn refuses_roots_that_would_expose_the_system_or_home() {
    let fx = Fixture::new("roots");
    let home = fx.home();
    let system =
        if cfg!(windows) { [r"C:\", r"C:\Windows", r"C:\Program Files"] } else { ["/", "/usr", "/etc"] }.map(Path::new);
    for tmp in system.into_iter().chain([home.as_path()]) {
        let out =
            rustyclean().arg("--home").arg(&home).arg("--tmp").arg(tmp).args(["--no-docker", "scan"]).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "--tmp {} must be refused", tmp.display());
        assert!(String::from_utf8_lossy(&out.stderr).contains("refusing --tmp"));
    }
}

#[cfg(unix)] // Windows does not allow control characters in file names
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
    let conda =
        fx.file(if cfg!(windows) { "home/miniconda3/Scripts/conda.exe" } else { "home/miniconda3/bin/conda" }, 10);
    age(&fx.root, 40);
    let items = fx.scan();
    let it = find(&items, "CONDA_PKGS", &fx.path("home/miniconda3/pkgs")).expect("conda pkgs found");
    if elevated() {
        // An administrator does not run a program from a user-writable folder.
        assert_eq!((&it["action"]["type"], &it["safety"]), (&"delete".into(), &"review".into()));
        return;
    }
    assert_eq!(it["action"]["type"], "command");
    assert_eq!(it["action"]["program"], conda.to_str().unwrap());
    assert_eq!(it["safety"], "safe");
}

#[test]
fn rules_lists_the_whole_catalog() {
    let out = rustyclean().arg("rules").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for cat in ["AI Agents", "Browser Automation", "Temp Files", "node_modules", "Docker", "ML Models"] {
        assert!(text.contains(cat), "{cat} missing");
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    /// A profile with the caches of a few programs, right next to their data.
    fn profile(tag: &str) -> Fixture {
        let fx = Fixture::new(tag);
        for (rel, kb) in [
            ("home/AppData/Local/npm-cache/_cacache/index", 64),
            ("home/AppData/Local/CrashDumps/app.exe.123.dmp", 900),
            ("home/AppData/Local/chatty-updater/installer.exe", 700),
            ("home/AppData/Roaming/Chatty/Local State", 1),
            ("home/AppData/Roaming/Chatty/Cache/Cache_Data/f_01", 300),
            ("home/AppData/Roaming/Chatty/Local Storage/leveldb/1.log", 5),
            ("home/AppData/Roaming/Chatty/IndexedDB/data", 5),
            ("home/AppData/Local/Google/Chrome/User Data/Local State", 1),
            ("home/AppData/Local/Google/Chrome/User Data/Default/Preferences", 1),
            ("home/AppData/Local/Google/Chrome/User Data/Default/Cache/Cache_Data/f_01", 400),
            ("home/AppData/Local/Google/Chrome/User Data/Default/Login Data", 5),
            ("tmp/.0123456789abcdef-00000000.node", 600),
            ("tmp/claude/C--code-app/session-1/out.txt", 50),
            ("tmp/MSI1a2b3.LOG", 40),
        ] {
            fx.file(rel, kb * 1024);
        }
        age(&fx.root, 40);
        fx
    }

    #[test]
    fn finds_and_cleans_app_caches_but_never_app_data() {
        let fx = profile("appdata");
        let items = fx.scan();
        let app = |rel: &str| fx.path(&format!("home/AppData/{rel}"));
        assert_eq!(safety(&items, "NPM_CACHE", &app("Local/npm-cache/_cacache")), "safe");
        assert_eq!(safety(&items, "CRASH_REPORTS", &app("Local/CrashDumps/app.exe.123.dmp")), "safe");
        assert_eq!(safety(&items, "APP_UPDATER", &app("Local/chatty-updater")), "safe");
        assert_eq!(safety(&items, "WEB_APP_CACHE", &app("Roaming/Chatty/Cache")), "safe");
        assert_eq!(safety(&items, "BROWSER_CACHE", &app("Local/Google/Chrome/User Data/Default/Cache")), "safe");
        assert_eq!(safety(&items, "NATIVE_LIBS", &fx.path("tmp/.0123456789abcdef-00000000.node")), "safe");
        assert_eq!(safety(&items, "CLAUDE_TMP", &fx.path("tmp/claude/C--code-app/session-1")), "safe");
        assert_eq!(safety(&items, "INSTALLER_TEMP", &fx.path("tmp/MSI1a2b3.LOG")), "safe");
        assert!(
            items.iter().all(|it| it["category"] != "system" || it["rule"] == "CRASH_REPORTS"),
            "--home is a closed scope"
        );

        let out = fx.run(&["clean", "--yes", "--include-review"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        assert!(!app("Roaming/Chatty/Cache").exists() && !app("Local/npm-cache/_cacache").exists());
        assert!(app("Local/CrashDumps").exists(), "only what is inside goes");
        for kept in [
            "Roaming/Chatty/Local Storage/leveldb/1.log",
            "Roaming/Chatty/IndexedDB/data",
            "Local/Google/Chrome/User Data/Default/Login Data",
            "Local/Google/Chrome/User Data/Local State",
        ] {
            assert!(app(kept).exists(), "{kept} must survive");
        }
    }

    #[test]
    fn what_a_program_has_open_is_locked() {
        let fx = profile("busy");
        let app = fx.path("home/AppData/Roaming/Chatty");
        let cache = app.join("Cache");
        // A file of the cache itself, then any other file of the same app.
        for held in [cache.join("Cache_Data").join("f_01"), app.join("Local Storage").join("leveldb").join("1.log")] {
            let open = File::open(&held).unwrap();
            let items = fx.scan();
            assert_eq!(safety(&items, "WEB_APP_CACHE", &cache), "locked", "{}", held.display());
            let note = find(&items, "WEB_APP_CACHE", &cache).unwrap()["notes"][0].as_str().unwrap().to_string();
            assert!(note.contains("in use by"), "{note}");
            let idle = fx.path("home/AppData/Local/Google/Chrome/User Data/Default/Cache");
            assert_eq!(safety(&items, "BROWSER_CACHE", &idle), "safe");
            drop(open);
        }
        let open = File::open(app.join("Local Storage").join("leveldb").join("1.log")).unwrap();
        fx.run(&["clean", "--yes"]);
        assert!(cache.exists());
        drop(open);
        fx.run(&["clean", "--yes"]);
        assert!(!cache.exists());
    }

    #[test]
    fn an_installed_program_keeps_its_node_modules() {
        let fx = Fixture::new("program");
        fx.file("home/apps/editor/unins000.exe", 100);
        fx.file("home/apps/editor/resources/app/package.json", 20);
        fx.file("home/apps/editor/resources/app/node_modules/x/index.js", 9000);
        fx.file("home/code/site/package.json", 20);
        fx.file("home/code/site/node_modules/x/index.js", 9000);
        age(&fx.root, 40);
        let items = fx.scan();
        assert!(find(&items, "NODE_MODULES", &fx.path("home/code/site/node_modules")).is_some());
        assert!(!items.iter().any(|it| it["paths"][0].as_str().unwrap().contains("editor")), "{items:#?}");
    }

    #[test]
    fn projects_in_a_synced_folder_need_review() {
        let fx = Fixture::new("cloud");
        fx.file("home/OneDrive - Work/site/package.json", 20);
        fx.file("home/OneDrive - Work/site/node_modules/x/index.js", 9000);
        age(&fx.root, 40);
        let modules = fx.path("home/OneDrive - Work/site/node_modules");
        assert_eq!(safety(&fx.scan(), "NODE_MODULES", &modules), "review");
        // Also when the search starts inside the synced folder.
        let site = fx.path("home/OneDrive - Work/site");
        let out = fx.run(&["--projects", site.to_str().unwrap(), "scan", "--json"]);
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(safety(doc["items"].as_array().unwrap(), "NODE_MODULES", &modules), "review");
    }
}
