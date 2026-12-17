//! The scanner: four concurrent phases on a work-stealing pool, streaming items
//! to the UI as soon as each one is measured.
//!
//! * temp    – classify every entry of /tmp and /var/tmp
//! * caches  – known cache / agent locations in $HOME
//! * projects– walk project trees for node_modules, venvs, build output (pruned)
//! * docker  – reclaimable space reported by the docker daemon

use crate::config::ScanConfig;
use crate::fmtx::{self, DAY, HOUR};
use crate::inuse::InUse;
use crate::model::{Action, Candidate, Item, Measure, Safety};
use crate::planner::{self, Ctx};
use crate::rules::{self, Signature, TmpClass, mk};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const PHASES: [&str; 4] = ["temp", "caches", "projects", "docker"];
pub const PHASE_PENDING: u8 = 0;
pub const PHASE_RUNNING: u8 = 1;
pub const PHASE_DONE: u8 = 2;
pub const PHASE_SKIPPED: u8 = 3;

/// Generic temp entries smaller than this are folded into one "small leftovers" item.
const SMALL: u64 = 1024 * 1024;
/// Unrecognised temp entries this big are never auto-selected.
const LARGE_UNKNOWN: u64 = 256 * 1024 * 1024;
const MAX_DEPTH: u16 = 48;

pub enum ScanEvent {
    Item(Box<Item>),
    Done { secs: f64 },
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub phase: [AtomicU8; 4],
}

impl Progress {
    pub fn phase(&self, i: usize) -> u8 {
        self.phase[i].load(Relaxed)
    }
}

pub struct ScanHandle {
    pub rx: Receiver<ScanEvent>,
    pub progress: Arc<Progress>,
    pub started: Instant,
}

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

fn next_id() -> usize {
    NEXT_ID.fetch_add(1, Relaxed)
}

pub fn start(cfg: Arc<ScanConfig>) -> ScanHandle {
    let (tx, rx) = mpsc::channel();
    let progress = Arc::new(Progress::default());
    let prog = progress.clone();
    std::thread::Builder::new()
        .name("rc-scanner".into())
        .spawn(move || run(&cfg, tx, &prog))
        .expect("failed to spawn scanner thread");
    ScanHandle { rx, progress, started: Instant::now() }
}

/// Scan to completion on the calling thread (CLI mode).
pub fn run_blocking(cfg: Arc<ScanConfig>) -> (Vec<Item>, f64, u64) {
    let h = start(cfg);
    let mut items = Vec::new();
    let mut secs = 0.0;
    for ev in h.rx.iter() {
        match ev {
            ScanEvent::Item(i) => items.push(*i),
            ScanEvent::Done { secs: s } => {
                secs = s;
                break;
            }
        }
    }
    (items, secs, h.progress.files.load(Relaxed))
}

struct Shared<'a> {
    cfg: &'a ScanConfig,
    ctx: Ctx<'a>,
    tx: &'a Sender<ScanEvent>,
    prog: &'a Progress,
}

/// Candidates merge into one item when rule, group key and safety all match.
type GroupKey = (&'static str, String, Safety);

#[derive(Default)]
struct Groups(Mutex<HashMap<GroupKey, Vec<Candidate>>>);

impl Groups {
    fn add(&self, c: Candidate) {
        let key = (c.rule.id, c.group.clone().unwrap_or_default(), c.safety);
        self.0.lock().unwrap().entry(key).or_default().push(c);
    }

    fn flush(self, sh: &Shared) {
        for (_, cands) in self.0.into_inner().unwrap() {
            sh.send(planner::build(next_id(), cands, &sh.ctx));
        }
    }
}

impl Shared<'_> {
    fn send(&self, item: Item) {
        let _ = self.tx.send(ScanEvent::Item(Box::new(item)));
    }

    /// Finalize a measured candidate: individual items go out now, grouped ones wait.
    fn submit(&self, mut c: Candidate, groups: &Groups) {
        if c.m.bytes == 0 && c.m.files == 0 && c.m.errors == 0 {
            return;
        }
        planner::adjust(&mut c, &self.ctx);
        if c.group.is_some() {
            groups.add(c);
        } else {
            self.send(planner::build(next_id(), vec![c], &self.ctx));
        }
    }
}

fn run(cfg: &ScanConfig, tx: Sender<ScanEvent>, prog: &Progress) {
    let t0 = Instant::now();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(cfg.threads)
        .thread_name(|i| format!("rc-scan-{i}"))
        .build()
        .expect("failed to build scan pool");
    pool.install(|| {
        let inuse = InUse::snapshot(&cfg.roots());
        let sh =
            Shared { cfg, ctx: Ctx { now: fmtx::now(), uid: cfg.uid, inuse: &inuse, home: &cfg.home }, tx: &tx, prog };
        let phase = |i: usize, f: fn(&Shared)| {
            prog.phase[i].store(PHASE_RUNNING, Relaxed);
            f(&sh);
            prog.phase[i].store(PHASE_DONE, Relaxed);
        };
        rayon::scope(|s| {
            s.spawn(|_| phase(0, scan_tmp));
            s.spawn(|_| phase(1, scan_home));
            if cfg.project_roots.is_empty() {
                prog.phase[2].store(PHASE_SKIPPED, Relaxed);
            } else {
                s.spawn(|_| phase(2, scan_projects));
            }
            if cfg.docker {
                s.spawn(|_| phase(3, scan_docker));
            } else {
                prog.phase[3].store(PHASE_SKIPPED, Relaxed);
            }
        });
    });
    let _ = tx.send(ScanEvent::Done { secs: t0.elapsed().as_secs_f64() });
}

// ── measuring ──────────────────────────────────────────────────────────────

/// Disk usage of a path (never follows symlinks), parallel over subdirectories.
pub fn measure(path: &Path, prog: Option<&Progress>) -> Measure {
    let md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => return Measure { errors: 1, ..Default::default() },
    };
    let mut m = Measure::default();
    m.add_meta(&md);
    if md.is_dir() {
        m = m.merge(measure_dir(path, md.dev(), prog));
    } else if let Some(p) = prog {
        p.files.fetch_add(1, Relaxed);
        p.bytes.fetch_add(m.bytes, Relaxed);
    }
    m
}

fn measure_dir(dir: &Path, dev: u64, prog: Option<&Progress>) -> Measure {
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return Measure { errors: 1, ..Default::default() },
    };
    let mut m = Measure::default();
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for ent in rd {
        let Ok(ent) = ent else {
            m.errors += 1;
            continue;
        };
        match ent.metadata() {
            Ok(md) => {
                m.add_meta(&md);
                // Stay on one filesystem: a mount inside a cache is not ours to count.
                if md.is_dir() && md.dev() == dev {
                    subdirs.push(ent.path());
                }
            }
            Err(_) => m.errors += 1,
        }
    }
    if let Some(p) = prog {
        p.files.fetch_add(m.files, Relaxed);
        p.bytes.fetch_add(m.bytes, Relaxed);
    }
    if !subdirs.is_empty() {
        let sub = subdirs.par_iter().map(|d| measure_dir(d, dev, prog)).reduce(Measure::default, Measure::merge);
        m = m.merge(sub);
    }
    m
}

fn owner(path: &Path) -> Option<u32> {
    fs::symlink_metadata(path).ok().map(|m| m.uid())
}

fn real_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

fn measured(mut c: Candidate, prog: &Progress) -> Candidate {
    c.m = measure(&c.path, Some(prog));
    c.owner = owner(&c.path);
    if c.m.accessed > 0 {
        c.last_used = Some(c.last_used.map_or(c.m.accessed, |u| u.max(c.m.accessed)));
    }
    c
}

// ── phase: temp dirs ───────────────────────────────────────────────────────

fn scan_tmp(sh: &Shared) {
    let groups = Groups::default();
    for root in &sh.cfg.tmp_roots {
        let Ok(rd) = fs::read_dir(root) else { continue };
        let entries: Vec<_> = rd.flatten().collect();
        // mkdtemp() stems shared by 3+ siblings mark tool-generated temp dirs.
        let mut stems: HashMap<String, usize> = HashMap::new();
        for e in &entries {
            if let Some(stem) = rules::temp_stem(&e.file_name().to_string_lossy()) {
                *stems.entry(stem).or_default() += 1;
            }
        }
        entries.par_iter().for_each(|ent| {
            let name = ent.file_name().to_string_lossy().into_owned();
            let path = ent.path();
            let Ok(ft) = ent.file_type() else { return };
            match rules::classify_tmp(&name, &ft) {
                TmpClass::Protected(why) => {
                    let mut c = Candidate::new(&rules::SYSTEM_TMP, rules::SYSTEM_TMP.label, path)
                        .grouped(root.to_string_lossy());
                    c.notes.push(why.to_string());
                    let c = measured(c, sh.prog);
                    sh.submit(c, &groups);
                }
                TmpClass::ClaudeRoot => scan_claude_root(sh, &path, &groups),
                TmpClass::Match(m) => {
                    let mut c =
                        Candidate::new(m.rule, m.label, path).recent(m.recent_secs, "may belong to an active session");
                    c.group = m.group;
                    sh.submit(measured(c, sh.prog), &groups);
                }
                TmpClass::Generic => {
                    let mut c = generic_tmp(&name, &path, ft.is_dir());
                    if c.rule.id == rules::TMP_STALE.id
                        && let Some(stem) = rules::temp_stem(&name).filter(|s| stems.get(s).copied().unwrap_or(0) >= 3)
                    {
                        c = Candidate::new(&rules::TMP_GENERATED, stem.clone(), &path)
                            .grouped(stem)
                            .recent(3 * DAY, "the tool that made it may still be running");
                    }
                    let mut c = measured(c, sh.prog);
                    if c.group.is_none() && c.rule.id == rules::TMP_STALE.id {
                        if c.m.bytes < SMALL {
                            c.rule = &rules::TMP_SMALL;
                            c.name = rules::TMP_SMALL.label.into();
                            c.group = Some(root.to_string_lossy().into_owned());
                        } else if c.m.bytes >= LARGE_UNKNOWN {
                            c.downgrade(Safety::Review, "large and unrecognised: take a look before deleting");
                        }
                    }
                    sh.submit(c, &groups);
                }
            }
        });
    }
    groups.flush(sh);
}

fn generic_tmp(name: &str, path: &Path, is_dir: bool) -> Candidate {
    let stale = |c: Candidate| c.recent(10 * DAY, "it may still be in use or wanted");
    if !is_dir {
        return stale(Candidate::new(&rules::TMP_STALE, name, path));
    }
    let names: Vec<String> = fs::read_dir(path)
        .map(|rd| rd.flatten().take(512).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    match rules::signature(names.iter().map(String::as_str)) {
        Signature::BrowserProfile => Candidate::new(&rules::BROWSER_PROFILE, "Headless browser profiles", path)
            .grouped("Headless browser profiles")
            .recent(6 * HOUR, "the browser may still be running"),
        Signature::Venv => Candidate::new(&rules::TMP_SCRATCH, format!("Scratch venv · {name}"), path)
            .recent(DAY, "may belong to an active session"),
        Signature::ScratchProject => Candidate::new(&rules::TMP_SCRATCH, format!("Scratch project · {name}"), path)
            .recent(DAY, "may belong to an active session"),
        Signature::GitRepo => Candidate::new(&rules::TMP_GIT, format!("Git checkout · {name}"), path),
        Signature::Unknown => stale(Candidate::new(&rules::TMP_STALE, name, path)),
    }
}

/// `/tmp/claude-<uid>/<project-slug>/<session>/…`: one candidate per session, grouped
/// per project, so a single live session does not hold back all the old ones.
fn scan_claude_root(sh: &Shared, root: &Path, groups: &Groups) {
    let Ok(rd) = fs::read_dir(root) else { return };
    let children: Vec<_> = rd.flatten().collect();
    children.par_iter().for_each(|ent| {
        let slug = ent.file_name().to_string_lossy().into_owned();
        let label = match (rules::claude_slug_to_path(&slug), rules::claude_special(&slug)) {
            (Some(p), _) => fmtx::tilde(Path::new(&p), &sh.cfg.home),
            (None, Some(special)) => special.to_string(),
            (None, None) => slug.clone(),
        };
        let name = format!("Claude Code temp · {label}");
        let hint = "may belong to an active Claude Code session";
        let is_dir = ent.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let sessions: Vec<PathBuf> = if is_dir {
            fs::read_dir(ent.path()).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default()
        } else {
            Vec::new()
        };
        if sessions.is_empty() {
            let c = Candidate::new(&rules::CLAUDE_TMP, name, ent.path()).recent(DAY, hint);
            sh.submit(measured(c, sh.prog), groups);
            return;
        }
        let key = ent.path().to_string_lossy().into_owned();
        sessions.par_iter().for_each(|s| {
            let c = Candidate::new(&rules::CLAUDE_TMP, name.clone(), s).grouped(key.clone()).recent(DAY, hint);
            sh.submit(measured(c, sh.prog), groups);
        });
    });
}

// ── phase: home caches ─────────────────────────────────────────────────────

fn scan_home(sh: &Shared) {
    let home = &sh.cfg.home;
    let mut cands: Vec<Candidate> = Vec::new();

    for t in rules::HOME_TARGETS {
        let p = home.join(t.rel);
        if real_dir(&p) {
            cands.push(Candidate::new(t.rule, t.label, p));
        }
    }

    if let Ok(rd) = fs::read_dir(&sh.cfg.cache_dir) {
        for ent in rd.flatten() {
            let Ok(ft) = ent.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let name = ent.file_name().to_string_lossy().into_owned();
            let (rule, label) = match rules::cache_child(&name) {
                Some((r, l)) => (r, l.to_string()),
                None => (&rules::APP_CACHE, format!("~/.cache/{name}")),
            };
            cands.push(Candidate::new(rule, label, ent.path()));
        }
    }

    for base in rules::CONDA_BASES {
        let base = home.join(base);
        let pkgs = base.join("pkgs");
        if !real_dir(&pkgs) {
            continue;
        }
        let conda = base.join("bin/conda");
        let mut c = Candidate::new(&rules::CONDA_PKGS, format!("Conda packages · {}", rules::file_name(&base)), pkgs);
        match fs::metadata(&conda) {
            // Only run a binary we own: as root with someone else's --home, running
            // their (writable) conda would hand them root.
            Ok(md) if md.is_file() && md.uid() == sh.cfg.uid => {
                c.action = Action::Command {
                    program: conda.to_string_lossy().into_owned(),
                    args: vec!["clean".into(), "--all".into(), "--yes".into()],
                };
            }
            Ok(md) if md.is_file() => {
                c.downgrade(
                    Safety::Review,
                    "the conda binary is not yours, so it is not run: the folder would be deleted directly",
                );
            }
            _ => c.downgrade(Safety::Review, "no conda binary found: the folder would be deleted directly"),
        }
        cands.push(c);
    }

    for (rel, tool) in rules::EDITOR_BINS {
        let Ok(rd) = fs::read_dir(home.join(rel)) else { continue };
        let mut builds: Vec<(i64, PathBuf)> = rd
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .filter_map(|e| e.metadata().ok().map(|m| (m.mtime(), e.path())))
            .collect();
        builds.sort_by_key(|&(mtime, _)| Reverse(mtime));
        for (_, p) in builds.into_iter().skip(1) {
            let short: String = rules::file_name(&p).chars().take(10).collect();
            cands.push(Candidate::new(&rules::EDITOR_SERVER_OLD, format!("Old {tool} server · {short}"), p));
        }
    }

    // Caches are rewritten all the time, so recency means nothing here; open files
    // are still caught by the in-use check.
    let groups = Groups::default();
    cands.into_par_iter().for_each(|c| sh.submit(measured(c, sh.prog), &groups));
    groups.flush(sh);
}

// ── phase: project walk ────────────────────────────────────────────────────

#[derive(Clone)]
struct WalkCtx {
    depth: u16,
    project: Option<Arc<PathBuf>>,
    /// The first-level folder under the walk root: the fallback grouping for
    /// caches that are not inside a recognisable project.
    top: Option<Arc<PathBuf>>,
    parent: u32,
    home_root: bool,
}

fn walk_skips(cfg: &ScanConfig) -> HashSet<PathBuf> {
    let mut s: HashSet<PathBuf> = HashSet::new();
    s.extend(cfg.tmp_roots.iter().cloned());
    s.insert(cfg.cache_dir.clone());
    s.insert(cfg.home.join("go/pkg"));
    s.insert(cfg.home.join(".cache"));
    for t in rules::HOME_TARGETS {
        s.insert(cfg.home.join(t.rel));
    }
    for b in rules::CONDA_BASES {
        s.insert(cfg.home.join(b));
    }
    for p in rules::SYSTEM_SKIP {
        s.insert(PathBuf::from(p));
    }
    s
}

fn scan_projects(sh: &Shared) {
    let groups = Groups::default();
    let skips = walk_skips(sh.cfg);
    sh.cfg.project_roots.par_iter().for_each(|root| {
        let wc = WalkCtx { depth: 0, project: None, top: None, parent: 0, home_root: *root == sh.cfg.home };
        walk(sh, &groups, &skips, root, &wc);
    });
    groups.flush(sh);
}

fn walk(sh: &Shared, groups: &Groups, skips: &HashSet<PathBuf>, dir: &Path, wc: &WalkCtx) {
    if wc.depth > MAX_DEPTH {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    sh.prog.dirs.fetch_add(1, Relaxed);

    let mut markers = 0u32;
    let mut subdirs: Vec<(String, PathBuf)> = Vec::new();
    for ent in rd.flatten() {
        let name = ent.file_name();
        let name = name.to_string_lossy();
        markers |= rules::marker_of(&name);
        if ent.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            subdirs.push((name.into_owned(), ent.path()));
        }
    }

    if wc.depth > 0 {
        if let Some(rule) = rules::content_rule(markers) {
            let c = content_candidate(rule, dir, wc);
            sh.submit(measured(c, sh.prog), groups);
            return;
        }
        if markers & mk::CONDA_BASE != 0 {
            return; // a conda installation: its pkgs are handled by the caches phase
        }
    }

    let project = match &wc.project {
        None if markers & mk::PROJECT != 0 => Some(Arc::new(dir.to_path_buf())),
        p => p.clone(),
    };
    let parent_name = rules::file_name(dir);

    let mut next: Vec<PathBuf> = Vec::new();
    for (name, path) in subdirs {
        if wc.home_root && wc.depth == 0 && (name.starts_with('.') || rules::HOME_SKIP_TOP.contains(&name.as_str())) {
            continue;
        }
        if rules::walk_ignored(&name) || skips.contains(&path) {
            continue;
        }
        if let Some(cm) = rules::project_child(&name, markers) {
            let mut c = if cm.per_project {
                let proj = project.as_deref().or(wc.top.as_deref()).map(|p| p.as_path()).unwrap_or(dir);
                Candidate::new(cm.rule, format!("{} · {}", cm.rule.label, rules::file_name(proj)), &path)
                    .grouped(proj.to_string_lossy())
            } else {
                Candidate::new(cm.rule, format!("{name} · {parent_name}"), &path)
                    .recent(cm.recent_secs, "you are probably working on this project")
                    .used_within(7 * DAY)
            };
            if let Some(why) = cm.caveat {
                c.downgrade(Safety::Review, why);
            }
            sh.submit(measured(c, sh.prog), groups);
            continue;
        }
        next.push(path);
    }

    next.par_iter().for_each(|p| {
        let top = if wc.depth == 0 { Some(Arc::new(p.clone())) } else { wc.top.clone() };
        let child = WalkCtx { depth: wc.depth + 1, project: project.clone(), top, parent: markers, home_root: false };
        walk(sh, groups, skips, p, &child)
    });
}

fn content_candidate(rule: &'static crate::model::Rule, dir: &Path, wc: &WalkCtx) -> Candidate {
    let name = rules::file_name(dir);
    let parent = dir.parent().map(rules::file_name).unwrap_or_default();
    // A venv may be a tool's runtime (pwndbg, depot_tools…): demand a month of disuse.
    let use_window = if rule.category == crate::model::Category::VirtualEnvs { 30 * DAY } else { 7 * DAY };
    let mut c = Candidate::new(rule, format!("{name} · {parent}"), dir)
        .recent(2 * DAY, "you are probably working on this project")
        .used_within(use_window);
    if rule.id == rules::PY_VENV.id {
        // Python reads pyvenv.cfg on every interpreter start; together with the file
        // atimes inside (imports read .pyc files) this tells us when it was last used.
        c.last_used = fs::metadata(dir.join("pyvenv.cfg")).ok().map(|m| m.atime());
        if wc.parent & mk::PY_REPRO == 0 {
            c.downgrade(
                Safety::Review,
                "no requirements.txt / pyproject.toml / lock file next to it: you may not be able to recreate it",
            );
        }
    }
    if rule.id == rules::GN_BUILD.id {
        c.name = format!("{parent}/{name}");
    }
    c
}

// ── phase: docker ──────────────────────────────────────────────────────────

fn scan_docker(sh: &Shared) {
    let groups = Groups::default();
    for c in crate::docker::candidates() {
        sh.submit(c, &groups);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_counts_files_and_skips_symlinks() {
        let dir = std::env::temp_dir().join(format!("rc-measure-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("a/one"), vec![1u8; 10_000]).unwrap();
        fs::write(dir.join("a/b/two"), vec![2u8; 20_000]).unwrap();
        std::os::unix::fs::symlink("/usr", dir.join("link")).unwrap();
        let m = measure(&dir, None);
        assert_eq!(m.files, 3); // two files + the symlink itself
        assert!(m.bytes >= 30_000 && m.bytes < 1_000_000, "bytes={}", m.bytes);
        assert!(m.newest > 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
