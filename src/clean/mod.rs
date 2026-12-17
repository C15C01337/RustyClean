//! Executes a cleanup plan: guarded, parallel, race-free deletion plus tool
//! commands (docker / conda), with a fresh in-use check right before each
//! delete and an append-only history log.
//!
//! * [`guard`]   refuses anything outside the scanned roots or too important
//! * [`remove`]  deletes through directory handles, never following symlinks
//! * [`history`] writes the private `history.jsonl` log

mod guard;
mod history;
mod remove;

pub use guard::Guard;
pub use history::history_path;
pub use remove::remove_path;

use crate::config::ScanConfig;
use crate::inuse::InUse;
use crate::model::{Action, Item};
use crate::scan;
use rayon::prelude::*;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

// ── jobs & events ──────────────────────────────────────────────────────────

/// One selected item, as the cleaner sees it.
#[derive(Clone, Debug)]
pub struct Job {
    pub id: usize,
    pub name: String,
    pub rule_id: &'static str,
    pub paths: Vec<(PathBuf, u64)>,
    pub action: Action,
    pub bytes: u64,
    pub files: u64,
}

impl Job {
    pub fn from_item(it: &Item) -> Job {
        Job {
            id: it.id,
            name: it.name.clone(),
            rule_id: it.rule.id,
            paths: it.entries.iter().map(|e| (e.path.clone(), e.bytes)).collect(),
            action: it.action.clone(),
            bytes: it.bytes,
            files: it.files,
        }
    }
}

#[derive(Clone, Debug)]
pub struct JobResult {
    pub id: usize,
    pub name: String,
    pub freed: u64,
    /// Every path removed / the command succeeded.
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub freed: u64,
    pub ok: usize,
    pub failed: usize,
    pub secs: f64,
    pub dry_run: bool,
    pub failures: Vec<(String, String)>,
    pub log_path: Option<PathBuf>,
}

pub enum CleanEvent {
    Job(JobResult),
    Finished(Summary),
}

#[derive(Default)]
pub struct CleanProgress {
    pub files_removed: AtomicU64,
    pub bytes_done: AtomicU64,
    pub jobs_done: AtomicUsize,
    pub total_jobs: usize,
    pub total_bytes: u64,
    pub total_files: u64,
    pub current: Mutex<String>,
}

pub struct CleanHandle {
    pub rx: Receiver<CleanEvent>,
    pub progress: Arc<CleanProgress>,
    pub started: Instant,
}

/// Everything the cleaner thread needs, moved in as one value.
struct Run {
    jobs: Vec<Job>,
    guard: Guard,
    roots: Vec<PathBuf>,
    dry_run: bool,
    threads: usize,
    log_path: PathBuf,
}

pub fn start(jobs: Vec<Job>, cfg: &ScanConfig, dry_run: bool) -> CleanHandle {
    let (tx, rx) = mpsc::channel();
    let progress = Arc::new(CleanProgress {
        total_jobs: jobs.len(),
        total_bytes: jobs.iter().map(|j| j.bytes).sum(),
        total_files: jobs.iter().filter(|j| j.action == Action::Delete).map(|j| j.files).sum(),
        ..Default::default()
    });
    let prog = progress.clone();
    let run = Run {
        jobs,
        guard: Guard::new(cfg),
        roots: cfg.roots(),
        dry_run,
        threads: cfg.threads,
        log_path: history_path(&cfg.home),
    };
    std::thread::Builder::new()
        .name("rc-cleaner".into())
        .spawn(move || execute(run, &prog, &tx))
        .expect("failed to spawn cleaner thread");
    CleanHandle { rx, progress, started: Instant::now() }
}

/// Run to completion on the calling thread (CLI mode).
pub fn run_blocking(jobs: Vec<Job>, cfg: &ScanConfig, dry_run: bool) -> (Vec<JobResult>, Summary) {
    let h = start(jobs, cfg, dry_run);
    let mut results = Vec::new();
    for ev in h.rx.iter() {
        match ev {
            CleanEvent::Job(r) => results.push(r),
            CleanEvent::Finished(s) => return (results, s),
        }
    }
    (results, Summary::default())
}

/// Deletion holds one directory handle per level of each tree in flight; make
/// sure a deep tree on a many-core machine does not run out of descriptors.
fn raise_fd_limit() {
    use rustix::process::{Resource, getrlimit, setrlimit};
    const WANT: u64 = 65_536;
    let mut lim = getrlimit(Resource::Nofile);
    if let (Some(cur), Some(max)) = (lim.current, lim.maximum) {
        let target = max.min(WANT);
        if cur < target {
            lim.current = Some(target);
            let _ = setrlimit(Resource::Nofile, lim);
        }
    }
}

fn execute(run: Run, prog: &CleanProgress, tx: &Sender<CleanEvent>) {
    let t0 = Instant::now();
    raise_fd_limit();
    // Re-check what is in use *now*: things may have started since the scan.
    let inuse = InUse::snapshot(&run.roots);
    let log = if run.dry_run { None } else { history::open(&run.log_path) };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(run.threads)
        .thread_name(|i| format!("rc-clean-{i}"))
        .build()
        .expect("failed to build clean pool");

    let (commands, deletes): (Vec<Job>, Vec<Job>) =
        run.jobs.into_iter().partition(|j| matches!(j.action, Action::Command { .. }));

    let results: Mutex<Vec<JobResult>> = Mutex::new(Vec::new());
    let finish = |r: JobResult, job: &Job| {
        prog.jobs_done.fetch_add(1, Relaxed);
        prog.bytes_done.fetch_add(r.freed, Relaxed);
        if let Some(log) = &log {
            history::write(log, job, &r);
        }
        let _ = tx.send(CleanEvent::Job(r.clone()));
        results.lock().unwrap().push(r);
    };

    pool.install(|| {
        rayon::join(
            || {
                // Tool commands talk to one daemon each: run them one at a time.
                for job in &commands {
                    prog.current.lock().unwrap().clone_from(&job.name);
                    finish(run_command(job, run.dry_run), job);
                }
            },
            || {
                deletes.par_iter().for_each(|job| {
                    prog.current.lock().unwrap().clone_from(&job.name);
                    finish(run_delete(job, &run.guard, &inuse, run.dry_run, prog), job);
                });
            },
        );
    });

    let results = results.into_inner().unwrap();
    let mut s = Summary {
        secs: t0.elapsed().as_secs_f64(),
        dry_run: run.dry_run,
        log_path: (!run.dry_run).then_some(run.log_path),
        ..Default::default()
    };
    for r in &results {
        s.freed += r.freed;
        if r.ok {
            s.ok += 1;
        } else {
            s.failed += 1;
            s.failures.push((r.name.clone(), r.error.clone().unwrap_or_default()));
        }
    }
    let _ = tx.send(CleanEvent::Finished(s));
}

fn run_command(job: &Job, dry_run: bool) -> JobResult {
    let Action::Command { program, args } = &job.action else { unreachable!("partitioned on Action::Command") };
    let mut r = JobResult { id: job.id, name: job.name.clone(), freed: 0, ok: false, error: None };
    if dry_run {
        r.ok = true;
        r.freed = job.bytes;
        return r;
    }
    match Command::new(program).args(args).stdin(Stdio::null()).output() {
        Ok(out) if out.status.success() => {
            r.ok = true;
            r.freed = job.bytes;
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            r.error = Some(err.lines().last().unwrap_or("command failed").trim().to_string());
        }
        Err(e) => r.error = Some(format!("could not run {program}: {e}")),
    }
    r
}

fn run_delete(job: &Job, guard: &Guard, inuse: &InUse, dry_run: bool, prog: &CleanProgress) -> JobResult {
    let errors: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let freed = AtomicU64::new(0);
    job.paths.par_iter().for_each(|(path, bytes)| {
        let fail = |e: String| errors.lock().unwrap().push(format!("{}: {e}", path.display()));
        if let Err(e) = guard.check(path) {
            return fail(e);
        }
        if let Some((pid, comm)) = inuse.holder(path) {
            return fail(format!("now in use by {comm} (pid {pid})"));
        }
        if fs::symlink_metadata(path).is_err() {
            return; // already gone
        }
        if dry_run {
            freed.fetch_add(*bytes, Relaxed);
            return;
        }
        match remove_path(path, prog) {
            Ok(()) => {
                freed.fetch_add(*bytes, Relaxed);
            }
            Err(e) => {
                // Count what did go away.
                let left = scan::measure(path, None).bytes;
                freed.fetch_add(bytes.saturating_sub(left), Relaxed);
                fail(e.to_string());
            }
        }
    });
    let errors = errors.into_inner().unwrap();
    JobResult {
        id: job.id,
        name: job.name.clone(),
        freed: freed.into_inner(),
        ok: errors.is_empty(),
        error: (!errors.is_empty()).then(|| {
            let more = if errors.len() > 1 { format!(" (+{} more)", errors.len() - 1) } else { String::new() };
            format!("{}{more}", errors[0])
        }),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;

    /// A fresh, canonical scratch directory for one test.
    pub(crate) fn sandbox(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().canonicalize().unwrap().join(format!("rc-clean-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    pub(crate) fn cfg_for(root: &Path) -> ScanConfig {
        ScanConfig {
            home: root.join("home"),
            cache_dir: root.join("home/.cache"),
            tmp_roots: vec![root.join("tmp")],
            project_roots: vec![root.join("home")],
            docker: false,
            threads: 4,
            uid: 1000,
        }
    }

    #[test]
    fn end_to_end_job_with_dry_run() {
        let root = sandbox("job");
        let target = root.join("tmp/old-build");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::write(target.join("a"), vec![0u8; 4096]).unwrap();
        let cfg = cfg_for(&root);
        let job = Job {
            id: 1,
            name: "old-build".into(),
            rule_id: "TMP_STALE",
            paths: vec![(target.clone(), 8192)],
            action: Action::Delete,
            bytes: 8192,
            files: 1,
        };
        let (_, s) = run_blocking(vec![job.clone()], &cfg, true);
        assert!(s.dry_run && s.ok == 1 && s.freed == 8192);
        assert!(target.exists(), "dry run must not delete");

        let (res, s) = run_blocking(vec![job], &cfg, false);
        assert_eq!(s.ok, 1, "{res:?}");
        assert!(!target.exists());
        assert!(s.log_path.as_deref().is_some_and(Path::exists), "history is written");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn guard_failures_are_reported_not_deleted() {
        let root = sandbox("refuse");
        fs::create_dir_all(root.join("home/.ssh/sockets")).unwrap();
        fs::create_dir_all(root.join("tmp")).unwrap();
        let cfg = cfg_for(&root);
        let job = Job {
            id: 7,
            name: "bad rule".into(),
            rule_id: "TEST",
            paths: vec![(root.join("home/.ssh/sockets"), 1)],
            action: Action::Delete,
            bytes: 1,
            files: 1,
        };
        let (_, s) = run_blocking(vec![job], &cfg, false);
        assert_eq!((s.ok, s.failed, s.freed), (0, 1, 0));
        assert!(s.failures[0].1.contains("credential store"), "{:?}", s.failures);
        assert!(root.join("home/.ssh/sockets").exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
