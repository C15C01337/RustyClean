//! What only a Windows scan looks at: `AppData`, Windows' own leftovers and the
//! Recycle Bin. *Which* places are in `rules/windows.rs`; this applies them.

use super::{Groups, Shared, measured, real_dir};
use crate::config::ScanConfig;
use crate::fmtx::DAY;
use crate::model::{Action, Candidate, Measure, Safety};
use crate::os;
use crate::rules::{self, Base, Place, WinTarget};
use crate::windirs::{SystemDirs, WinDirs, env_dir};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Does `name` match `pattern`, which may contain one `*`? Returns what the
/// `*` stood for.
fn matches(pattern: &str, name: &str) -> Option<String> {
    let (p, n) = (pattern.to_lowercase(), name.to_lowercase());
    let Some((head, tail)) = p.split_once('*') else { return (p == n).then(String::new) };
    let fits = n.len() >= head.len() + tail.len() && n.starts_with(head) && n.ends_with(tail);
    // Labels show the whole name when the pattern is more than a bare `*`.
    fits.then(|| name.to_string())
}

/// Every existing path for `rel` under `base`, with what its `*` matched.
fn expand(base: &Path, rel: &str) -> Vec<(PathBuf, String)> {
    let parts: Vec<&str> = rel.split('/').collect();
    let Some(star) = parts.iter().position(|p| p.contains('*')) else {
        let p = rules::under(base, rel);
        return if p.symlink_metadata().is_ok() { vec![(p, String::new())] } else { Vec::new() };
    };
    let dir = parts[..star].iter().fold(base.to_path_buf(), |p, c| p.join(c));
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let hit = matches(parts[star], &e.file_name().to_string_lossy())?;
            let p = parts[star + 1..].iter().fold(e.path(), |p, c| p.join(c));
            p.symlink_metadata().is_ok().then_some((p, hit))
        })
        .collect()
}

fn base_dir(cfg: &ScanConfig, base: Base) -> &Path {
    match base {
        Base::Local => &cfg.win.local,
        Base::LocalLow => &cfg.win.local_low,
        Base::Roaming => &cfg.win.roaming,
        Base::Home => &cfg.home,
    }
}

/// One candidate per child of `dir`, as one group.
fn children(dir: &Path, prefix: &str, make: impl Fn(PathBuf) -> Candidate) -> Vec<Candidate> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
        .map(|e| make(e.path()).grouped(dir.to_string_lossy()))
        .collect()
}

// ── AppData ────────────────────────────────────────────────────────────────

/// Caches of programs, for the "caches" phase.
pub fn scan_app_data(sh: &Shared, cands: &mut Vec<Candidate>) {
    let targets = rules::WINDOWS_TARGETS.par_iter().flat_map_iter(|t| target(sh.cfg, t));
    let found = Mutex::new(Vec::new());
    let (known, apps) = rayon::join(
        || targets.collect::<Vec<_>>(),
        || {
            [&sh.cfg.win.local, &sh.cfg.win.roaming].par_iter().for_each(|dir| find_chromium(dir, 0, &found));
            let found = std::mem::take(&mut *found.lock().unwrap());
            found.par_iter().flat_map_iter(|data| chromium(data)).collect::<Vec<_>>()
        },
    );
    cands.extend(known);
    cands.extend(env_caches(sh.cfg));
    cands.extend(apps);
}

/// What there is on this machine of one known location.
fn target(cfg: &ScanConfig, t: &WinTarget) -> Vec<Candidate> {
    let mut v = Vec::new();
    for (path, hit) in expand(base_dir(cfg, t.base), t.rel).into_iter().filter(|(p, _)| real_dir(p)) {
        let label = t.label.replace("{}", &hit);
        let make = |p: PathBuf| Candidate::new(t.rule, label.clone(), p).recent(t.recent, t.hint);
        if !t.contents {
            v.push(make(path));
        } else if t.rule.id == rules::STORE_APP_TEMP.id {
            // Dozens of apps with a few files each: one item for all of them.
            v.extend(children(&path, "", make).into_iter().map(|c| c.grouped("store-apps")));
        } else {
            v.extend(children(&path, "", make));
        }
    }
    v
}

/// Caches that an environment variable moved somewhere else.
fn env_caches(cfg: &ScanConfig) -> Vec<Candidate> {
    if cfg.win.system.is_none() {
        return Vec::new(); // --home: a scope of its own
    }
    let usual: HashSet<PathBuf> = usual_places(cfg);
    rules::ENV_TARGETS
        .iter()
        .filter_map(|(var, rel, rule, label)| {
            let p = rules::under(&env_dir(var)?, rel);
            (real_dir(&p) && !usual.contains(&os::key(&p)))
                .then(|| Candidate::new(rule, format!("{label} (%{var}%)"), p))
        })
        .collect()
}

/// Everything the home and AppData tables already cover.
fn usual_places(cfg: &ScanConfig) -> HashSet<PathBuf> {
    let home = rules::HOME_TARGETS.iter().map(|t| rules::under(&cfg.home, t.rel));
    let data = rules::WINDOWS_TARGETS.iter().map(|t| rules::under(base_dir(cfg, t.base), t.rel));
    home.chain(data).map(|p| os::key(&p)).collect()
}

/// Collect the data folders of Chromium-based programs: those with a
/// `Local State` file.
fn find_chromium(dir: &Path, depth: u32, found: &Mutex<Vec<PathBuf>>) {
    /// Deep enough for `Packages\<app>\LocalCache\Roaming\<app>`.
    const DEPTH: u32 = 6;
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut next = Vec::new();
    for ent in rd.flatten() {
        let name = ent.file_name();
        if os::enterable(&ent) {
            if depth < DEPTH && !rules::app_data_skip(&name.to_string_lossy()) {
                next.push(ent.path());
            }
        } else if name.eq_ignore_ascii_case("Local State") {
            found.lock().unwrap().push(dir.to_path_buf());
            return;
        }
    }
    next.par_iter().for_each(|d| find_chromium(d, depth + 1, found));
}

/// `…\Discord` → Discord, `…\MSTeams\EBWebView` → MSTeams.
fn app_name(data_dir: &Path) -> String {
    /// Folder names that say nothing about the program.
    const GENERIC: &[&str] = &[
        "appdata",
        "browsercache",
        "cefcache",
        "cef",
        "data",
        "ebwebview",
        "htmlcache",
        "local",
        "localcache",
        "locallow",
        "localstate",
        "roaming",
        "udf",
        "user data",
        "webcache",
        "webview",
        "webview2",
    ];
    let says_nothing = |n: &str| GENERIC.contains(&n.to_lowercase().as_str()) || n.bytes().all(|b| b.is_ascii_digit());
    let name = data_dir.ancestors().map(rules::file_name).find(|n| !says_nothing(n)).unwrap_or_default();
    // WebView2 names its folder after the program: `app.exe.WebView2`.
    let name = name.strip_suffix(".WebView2").map_or(name.as_str(), |n| n.trim_end_matches(".exe"));
    package_name(name).to_string()
}

/// `5319275A.WhatsAppDesktop_cv1g1gvanyjgm` → WhatsAppDesktop: a Store package
/// without its publisher. Any other name stays as it is.
fn package_name(name: &str) -> &str {
    let Some((app, _)) = name.split_once('_').filter(|(_, id)| id.len() == 13) else { return name };
    match app.split_once('.') {
        Some((publisher, app)) if publisher == "Microsoft" || publisher.bytes().any(|b| b.is_ascii_digit()) => app,
        _ => app,
    }
}

/// The caches in one Chromium data folder.
fn chromium(data: &Path) -> Vec<Candidate> {
    let mut cands = Vec::new();
    let browser = rules::browser_name(data);
    let (rule, name) = match browser {
        Some(b) => (&rules::BROWSER_CACHE, format!("{b} cache")),
        None => (&rules::WEB_APP_CACHE, format!("{} web cache", app_name(data))),
    };
    let key = data.to_string_lossy();
    // Caches go together: a running program has only some of their files open, but
    // uses them all. A browser loads one profile at a time, an app its whole folder.
    let mut add = |rule, name: &str, profile: &Path, rel: &str| {
        let p = rules::under(profile, rel);
        if real_dir(&p) {
            let scope = if browser.is_some() { profile } else { data };
            cands.push(Candidate::new(rule, name, p).grouped(key.clone()).used_with(scope));
        }
    };
    for rel in rules::CHROMIUM_SHARED {
        add(rule, &name, data, rel);
    }

    // The data folder itself (Electron), browser profiles, Electron partitions.
    let dirs = |p: &Path| -> Vec<PathBuf> {
        fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| real_dir(p)).collect()).unwrap_or_default()
    };
    let profiles = dirs(data).into_iter().filter(|p| p.join("Preferences").is_file());
    let offline = format!("{} offline web-app files", browser.map_or_else(|| app_name(data), str::to_string));
    for p in std::iter::once(data.to_path_buf()).chain(profiles).chain(dirs(&data.join("Partitions"))) {
        for rel in rules::CHROMIUM_PROFILE {
            add(rule, &name, &p, rel);
        }
        add(&rules::WEB_OFFLINE, &offline, &p, rules::CHROMIUM_OFFLINE);
    }
    add(&rules::ML_MODELS, "Chrome on-device AI model", data, rules::CHROMIUM_MODEL);
    cands
}

/// Where the project walk must not go.
pub fn add_walk_skips(cfg: &ScanConfig, skips: &mut HashSet<PathBuf>) {
    let WinDirs { local, roaming, local_low, system } = &cfg.win;
    skips.extend([local, roaming, local_low].map(PathBuf::clone));
    skips.insert(cfg.home.join("AppData")); // also when the two above were moved elsewhere
    if let Some(sys) = system {
        skips.extend(crate::windirs::protected_trees(sys));
        skips.extend(rules::ENV_TARGETS.iter().filter_map(|(var, rel, ..)| Some(rules::under(&env_dir(var)?, rel))));
    }
}

// ── Windows itself ─────────────────────────────────────────────────────────

const NEEDS_ADMIN: &str = "needs administrator rights: run rustyclean as administrator to clean it";

/// The "windows" phase.
pub fn scan_system(sh: &Shared) {
    let Some(sys) = &sh.cfg.win.system else { return };
    let mut cands: Vec<Candidate> = Vec::new();

    for place in rules::system_places(sys) {
        let Place { rule, label, path, contents, prefix, recent, hint } = place;
        let make = |p: PathBuf| {
            let mut c = Candidate::new(rule, label, p).recent(recent, hint);
            if !sys.elevated {
                c.lock(NEEDS_ADMIN);
            }
            c
        };
        if contents {
            cands.extend(children(&path, prefix, make));
        } else if path.is_file() {
            cands.push(make(path));
        }
    }

    if sh.cfg.whole_disks {
        for (rel, label) in rules::DRIVER_SETUP_DIRS {
            let dir = rules::under(&sys.drive, rel);
            let hint = "a driver installation may be running";
            cands.extend(children(&dir, "", |p| Candidate::new(&rules::DRIVER_SETUP, *label, p).recent(DAY, hint)));
        }
        for drive in &sys.drives {
            for (dir, _) in expand(drive, "found.*") {
                cands.extend(children(&dir, "", |p| Candidate::new(&rules::CHKDSK_FILES, "chkdsk fragments", p)));
            }
        }
    }

    for (rel, rule, label, how) in rules::ADVICE {
        let p = sys.drive.join(rel);
        if p.symlink_metadata().is_ok() {
            let mut c = Candidate::new(rule, *label, p);
            c.lock(*how);
            cands.push(c);
        }
    }
    for (rel, label) in rules::VIRTUAL_DISKS {
        for (p, hit) in expand(&sh.cfg.win.local, rel) {
            let mut c = Candidate::new(&rules::VIRTUAL_DISK, label.replace("{}", package_name(&hit)), p);
            c.lock(rules::VIRTUAL_DISK_HINT);
            cands.push(c);
        }
    }

    cands.retain(|c| sh.cfg.covers(&c.path));
    let groups = Groups::default();
    cands.into_par_iter().for_each(|c| {
        let c = measured(c, sh.prog);
        // Not even its size is readable: nothing useful to show.
        if c.m.bytes > 0 {
            sh.submit(c, &groups);
        }
    });
    for c in [delivery_optimization(sh)].into_iter().flatten().chain(recycle_bins(sh)) {
        sh.submit(c, &groups);
    }
    groups.flush(sh);
}

/// Run one PowerShell command, from Windows' own copy of PowerShell.
fn powershell(sys: &SystemDirs, command: &str) -> Option<Action> {
    let program = rules::under(&sys.windows, "System32/WindowsPowerShell/v1.0/powershell.exe");
    // Only modules that came with Windows: by default PowerShell looks in the
    // user's Documents first, and this may be running as administrator.
    let command = format!("$env:PSModulePath = \"$PSHOME\\Modules\"; {command}");
    program.is_file().then(|| Action::Command {
        program: program.to_string_lossy().into_owned(),
        args: ["-NoProfile", "-NonInteractive", "-Command"].iter().map(|s| s.to_string()).chain([command]).collect(),
    })
}

/// A candidate cleaned by a command, sized by looking at a folder.
fn by_command(rule: &'static crate::model::Rule, name: String, dir: &Path, m: Measure, run: Action) -> Candidate {
    // Not a real path: nothing may ever delete the folder directly.
    let mut c = Candidate::new(rule, name, format!("windows://{}", rule.id.to_lowercase().replace('_', "-")));
    c.m = m;
    c.action = run;
    c.display = Some(dir.display().to_string());
    c
}

/// Readable by administrators only.
fn delivery_optimization(sh: &Shared) -> Option<Candidate> {
    let sys = sh.cfg.win.system.as_ref().filter(|s| s.elevated && sh.cfg.covers(&s.windows))?;
    let rel = "ServiceProfiles/NetworkService/AppData/Local/Microsoft/Windows/DeliveryOptimization/Cache";
    let dir = rules::under(&sys.windows, rel);
    let m = os::measure(&dir, false, Some(sh.prog));
    if m.bytes == 0 {
        return None;
    }
    let run = powershell(sys, "Delete-DeliveryOptimizationCache -Force -ErrorAction Stop")?;
    Some(by_command(&rules::WIN_DELIVERY, rules::WIN_DELIVERY.label.into(), &dir, m, run))
}

/// The user's own Recycle Bin on every chosen disk.
fn recycle_bins(sh: &Shared) -> Vec<Candidate> {
    let (Some(sys), Some(sid)) = (&sh.cfg.win.system, os::user_sid()) else { return Vec::new() };
    let one = |drive: &PathBuf| {
        let dir = drive.join("$Recycle.Bin").join(&sid);
        let m = os::measure(&dir, false, Some(sh.prog));
        if m.files <= 1 {
            return None; // only its desktop.ini
        }
        let letter = drive.to_string_lossy().chars().next().filter(char::is_ascii_alphabetic)?;
        let run = powershell(sys, &format!("Clear-RecycleBin -DriveLetter {letter} -Force -ErrorAction Stop"))?;
        let mut c = by_command(&rules::TRASH, format!("Recycle Bin {letter}:"), &dir, m, run);
        c.path = format!("windows://recycle-bin/{letter}").into();
        debug_assert_eq!(c.safety, Safety::Review);
        Some(c)
    };
    sys.drives.iter().filter(|d| sh.cfg.covers(d)).filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::tests::sandbox;

    #[test]
    fn patterns() {
        assert_eq!(matches("*-updater", "discord-updater").as_deref(), Some("discord-updater"));
        assert_eq!(matches("AndroidStudio*", "androidstudio2025.1").as_deref(), Some("androidstudio2025.1"));
        assert_eq!(matches("*", "x").as_deref(), Some("x"));
        assert!(matches("*-updater", "updater").is_none() && matches("a*a", "a").is_none());
    }

    #[test]
    fn names_apps_from_their_data_folder() {
        let name = |p: &str| app_name(Path::new(p));
        assert_eq!(name(r"C:\u\Roaming\discord"), "discord");
        assert_eq!(name(r"C:\u\Local\Packages\MSTeams_8wekyb3d8bbwe\LocalState\EBWebView"), "MSTeams");
        assert_eq!(name(r"C:\u\Local\Vendor\App\User Data"), "App");
        assert_eq!(name(r"C:\u\Local\Packages\5319275A.Chatty_cv1g1gvanyjgm\LocalCache\EBWebView"), "Chatty");
        assert_eq!(name(r"C:\u\Local\Vendor\tool.exe.WebView2\EBWebView"), "tool");
        assert_eq!(package_name("CanonicalGroupLimited.Ubuntu_79rhkp1fndgsc"), "CanonicalGroupLimited.Ubuntu");
        assert_eq!(name(r"C:\u\Local\Epic Games\EOSOverlay\BrowserCache\0"), "EOSOverlay");
    }

    #[test]
    fn finds_app_caches_but_not_app_data() {
        let root = sandbox("chromium");
        for d in
            ["Cache/x", "Code Cache/x", "Local Storage/leveldb", "Partitions/one/Cache", "Service Worker/CacheStorage"]
        {
            fs::create_dir_all(rules::under(&root, &format!("Roaming/Chatty/{d}"))).unwrap();
        }
        fs::write(rules::under(&root, "Roaming/Chatty/Local State"), "{}").unwrap();
        let found = Mutex::new(Vec::new());
        find_chromium(&root.join("Roaming"), 0, &found);
        let found = found.into_inner().unwrap();
        assert_eq!(found, vec![rules::under(&root, "Roaming/Chatty")]);

        let cands = chromium(&found[0]);
        let mut got: Vec<String> = cands
            .iter()
            .map(|c| format!("{} {}", c.rule.id, c.path.strip_prefix(&found[0]).unwrap().display()))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                r"WEB_APP_CACHE Cache",
                r"WEB_APP_CACHE Code Cache",
                r"WEB_APP_CACHE Partitions\one\Cache",
                r"WEB_OFFLINE Service Worker\CacheStorage",
            ]
        );
        assert!(cands.iter().all(|c| c.name.starts_with("Chatty")));
        fs::remove_dir_all(&root).unwrap();
    }

    /// Windows does not tell us whose files these are, so an administrator
    /// would otherwise see other people's projects next to their own.
    #[test]
    fn other_users_profiles_are_left_alone() {
        let root = sandbox("profiles");
        for user in ["me", "someone"] {
            let app = rules::under(&root, &format!("Users/{user}/code/app"));
            fs::create_dir_all(app.join(".git")).unwrap();
            fs::create_dir_all(app.join("node_modules")).unwrap();
            fs::write(app.join("package.json"), "{}").unwrap();
            fs::write(app.join("node_modules").join("x.js"), vec![b'x'; 9000]).unwrap();
        }
        let mut cfg = ScanConfig::for_test(&rules::under(&root, "Users/me"), &root.join("tmp"));
        cfg.project_roots = vec![root.clone()];
        let (items, ..) = crate::scan::run_blocking(std::sync::Arc::new(cfg.clone()));
        let found: Vec<_> = items.iter().flat_map(|i| &i.entries).map(|e| e.path.clone()).collect();
        assert_eq!(found, [rules::under(&root, "Users/me/code/app/node_modules")]);

        let guard = crate::clean::Guard::new(&cfg);
        let theirs = rules::under(&root, "Users/someone/code/app/node_modules");
        assert!(guard.check(&found[0]).is_ok());
        assert!(guard.check(&theirs).unwrap_err().contains("another user"));
        // Unless the search was pointed there.
        cfg.project_roots = vec![rules::under(&root, "Users/someone/code")];
        assert!(crate::clean::Guard::new(&cfg).check(&theirs).is_ok());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn powershell_uses_only_modules_of_windows() {
        let sys = WinDirs::of_this_machine(&os::home_dir().unwrap()).system.unwrap();
        let ask = "(Get-Command Clear-RecycleBin -ErrorAction Stop).Source + ' ' + $env:PSModulePath";
        let Some(Action::Command { program, args }) = powershell(&sys, ask) else { panic!("no PowerShell") };
        let out = std::process::Command::new(program).args(args).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).to_lowercase();
        assert!(said.starts_with("microsoft.powershell.management "), "{said}");
        assert!(
            said.trim_end().ends_with(r"\system32\windowspowershell\v1.0\modules") && !said.contains(';'),
            "{said}"
        );
        let clean =
            Action::Command { program: "powershell.exe".into(), args: vec!["-Command".into(), "a; b c".into()] };
        assert_eq!(clean.describe(), "run `b c`");
    }
}
