//! Headless commands: `rustyclean scan` and `rustyclean clean`.

use crate::clean::{self, Job};
use crate::config::ScanConfig;
use crate::fmtx;
use crate::model::{Action, Category, Item, Safety};
use crate::os;
use crate::planner;
use crate::scan;
use std::io::{self, BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::Arc;

struct Paint(bool);

impl Paint {
    fn stdout() -> Self {
        Paint(io::stdout().is_terminal() && os::ansi_colors())
    }
    fn c(&self, code: &str, s: &str) -> String {
        if self.0 { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
    }
    fn safety(&self, s: Safety) -> String {
        let code = match s {
            Safety::Safe => "1;32",
            Safety::Review => "1;33",
            Safety::Caution => "1;31",
            Safety::Protected => "2",
        };
        self.c(code, &fmtx::pad_right(s.label(), 8))
    }
}

fn sorted(mut items: Vec<Item>) -> Vec<Item> {
    items
        .sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal).then(b.bytes.cmp(&a.bytes)));
    items
}

fn print_totals(p: &Paint, items: &[Item]) {
    let sum = |s: Safety| -> (u64, usize) {
        items.iter().filter(|i| i.safety == s).fold((0, 0), |(b, n), i| (b + i.bytes, n + 1))
    };
    let parts: Vec<String> = [Safety::Safe, Safety::Review, Safety::Caution, Safety::Protected]
        .iter()
        .map(|&s| {
            let (b, n) = sum(s);
            format!("{} {} ({n})", p.safety(s).trim_end(), fmtx::bytes(b))
        })
        .collect();
    println!("  {}", parts.join("   "));
    println!();
    for c in Category::ALL {
        let (b, n) = items.iter().filter(|i| i.category() == c).fold((0, 0), |(b, n), i| (b + i.bytes, n + 1));
        if n > 0 {
            println!(
                "  {} {}{}  {}",
                c.icon(),
                fmtx::pad_right(c.label(), 20),
                fmtx::pad_left(&fmtx::bytes(b), 10),
                p.c("2", &format!("{n} items"))
            );
        }
    }
}

pub fn scan(cfg: ScanConfig, json: bool, limit: usize) -> ExitCode {
    let (items, secs, files) = scan::run_blocking(Arc::new(cfg));
    let items = sorted(items);
    let now = fmtx::now();

    if json {
        let out: Vec<_> = items
            .iter()
            .map(|it| {
                serde_json::json!({
                    "name": it.name,
                    "rule": it.rule.id,
                    "category": it.category().slug(),
                    "safety": it.safety.label().to_lowercase(),
                    "bytes": it.bytes,
                    "files": it.files,
                    "modified": (it.newest > 0).then_some(it.newest),
                    "last_used": it.last_used,
                    "priority": planner::level(it.score, it.safety),
                    "score": it.score.round(),
                    "action": match &it.action {
                        Action::Delete => serde_json::json!({"type": "delete"}),
                        Action::Command { program, args } => serde_json::json!({"type": "command", "program": program, "args": args}),
                    },
                    "paths": it.entries.iter().map(|e| e.path.to_string_lossy()).collect::<Vec<_>>(),
                    "notes": it.notes,
                    "why": it.rule.why,
                    "regen": it.rule.regen,
                })
            })
            .collect();
        let doc = serde_json::json!({ "scan_seconds": secs, "files_measured": files, "items": out });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
        return ExitCode::SUCCESS;
    }

    let p = Paint::stdout();
    println!();
    println!("  {}  measured {} files in {:.2}s", p.c("1;36", "rustyclean"), fmtx::count(files), secs);
    println!();
    print_totals(&p, &items);
    println!();
    println!(
        "  {}",
        p.c(
            "1;2",
            &format!("{:<8}  {:<5}  {:>9}  {:>5}  {:<44}  {}", "SAFETY", "PRI", "SIZE", "AGE", "ITEM", "LOCATION")
        )
    );
    let shown = if limit == 0 { items.len() } else { limit.min(items.len()) };
    for it in items.iter().take(shown) {
        let lvl = planner::level(it.score, it.safety) as usize;
        let age = if it.newest > 0 { fmtx::short_age(now - it.newest) } else { "—".into() };
        println!(
            "  {}  {}{}  {:>9}  {:>5}  {}  {}",
            p.safety(it.safety),
            p.c("36", &"▮".repeat(lvl)),
            p.c("2", &"▯".repeat(5 - lvl)),
            fmtx::bytes(it.bytes),
            age,
            fmtx::pad_right(&fmtx::printable(&it.name), 44),
            p.c("2", &fmtx::printable(&it.location))
        );
        if let Some(note) = it.notes.first() {
            println!("  {:<8}  {}", "", p.c("2;33", &format!("  ↳ {}", fmtx::printable(note))));
        }
    }
    if shown < items.len() {
        println!("  {}", p.c("2", &format!("… {} more (use --limit 0 for all, or --json)", items.len() - shown)));
    }
    println!();
    ExitCode::SUCCESS
}

pub fn rules() -> ExitCode {
    let p = Paint::stdout();
    for c in Category::ALL {
        let rules: Vec<_> = crate::rules::ALL_RULES.iter().filter(|r| r.category == c).collect();
        if rules.is_empty() {
            continue;
        }
        println!("\n{} {}", c.icon(), p.c("1;36", c.label()));
        for r in rules {
            println!("  {}  {}", p.safety(r.safety), p.c("1", r.label));
            println!("            {}", r.why);
            println!("            {}", p.c("2", &format!("↺ {}", r.regen)));
        }
    }
    println!();
    ExitCode::SUCCESS
}

pub fn clean(cfg: &ScanConfig, yes: bool, include_review: bool, dry_run: bool) -> ExitCode {
    let p = Paint::stdout();
    eprintln!("scanning…");
    let (items, secs, files) = scan::run_blocking(Arc::new(cfg.clone()));
    let picked: Vec<Item> = sorted(items)
        .into_iter()
        .filter(|it| it.safety == Safety::Safe || (include_review && it.safety == Safety::Review))
        .collect();
    let total: u64 = picked.iter().map(|it| it.bytes).sum();
    println!("measured {} files in {:.2}s", fmtx::count(files), secs);
    if picked.is_empty() {
        println!("Nothing to clean.");
        return ExitCode::SUCCESS;
    }
    for it in &picked {
        println!(
            "  {}  {:>9}  {}  {}",
            p.safety(it.safety),
            fmtx::bytes(it.bytes),
            fmtx::pad_right(&fmtx::printable(&it.name), 44),
            p.c("2", &fmtx::printable(&it.location))
        );
    }
    let verb = if dry_run { "Would free" } else { "Will free" };
    println!("\n{verb} {} across {} items.", p.c("1", &fmtx::bytes(total)), picked.len());

    if !dry_run && !yes {
        print!("Proceed? [y/N] ");
        let _ = io::stdout().flush();
        let mut line = String::new();
        if io::stdin().lock().read_line(&mut line).is_err() || !line.trim().eq_ignore_ascii_case("y") {
            println!("Aborted.");
            return ExitCode::from(1);
        }
    }
    let jobs: Vec<Job> = picked.iter().map(Job::from_item).collect();
    let (_, s) = clean::run_blocking(jobs, cfg, dry_run);
    let head = if dry_run { "Would free" } else { "Freed" };
    println!("{head} {} in {:.2}s · {} ok · {} failed", p.c("1;32", &fmtx::bytes(s.freed)), s.secs, s.ok, s.failed);
    for (name, err) in &s.failures {
        println!("  {} {}: {}", p.c("31", "✗"), fmtx::printable(name), fmtx::printable(err));
    }
    if let Some(log) = &s.log_path {
        println!("History: {}", log.display());
    }
    if s.failed > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS }
}
