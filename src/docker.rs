//! Docker space via the docker CLI. Docker data is never deleted directly:
//! cleanup always goes through `docker ... prune` so the daemon stays consistent.

use crate::model::{Action, Candidate, Measure};
use crate::rules;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Run a command, returning stdout if it succeeds within `timeout`.
///
/// The `Child` stays on this thread and is only reaped here, so when the
/// deadline passes its pid still belongs to us and `kill` cannot hit an
/// unrelated process that reused the pid.
pub fn run_capture(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Drain stdout on a helper thread so a chatty child cannot block on a full pipe.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = String::new();
        let ok = stdout.read_to_string(&mut out).is_ok();
        let _ = tx.send(ok.then_some(out));
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let grace = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(500));
    let out = rx.recv_timeout(grace).ok().flatten()?;
    status.success().then_some(out)
}

/// Parse docker's decimal sizes: "12.12GB (100%)", "733MB", "0B", "1.5kB".
pub fn parse_size(s: &str) -> u64 {
    let s = s.split_whitespace().next().unwrap_or("");
    let idx = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (num, unit) = s.split_at(idx);
    let n: f64 = num.parse().unwrap_or(0.0);
    let mult = match unit.to_ascii_uppercase().as_str() {
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => 1.0,
    };
    (n * mult) as u64
}

pub fn candidates() -> Vec<Candidate> {
    let Some(docker) = crate::os::docker_program() else { return Vec::new() };
    let Some(out) = run_capture(&docker, &["system", "df", "--format", "{{json .}}"], Duration::from_secs(8)) else {
        return Vec::new();
    };
    let mut v = Vec::new();
    for line in out.lines() {
        let Ok(j) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let kind = j["Type"].as_str().unwrap_or("");
        let reclaim = parse_size(j["Reclaimable"].as_str().unwrap_or("0B"));
        let total: u64 = j["TotalCount"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
        let active: u64 = j["Active"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
        if reclaim == 0 {
            continue;
        }
        let (rule, args, what): (_, &[&str], _) = match kind {
            "Build Cache" => (&rules::DOCKER_BUILD, &["builder", "prune", "-af"], "cache records"),
            "Images" => (&rules::DOCKER_IMAGES, &["image", "prune", "-af"], "images"),
            "Containers" => (&rules::DOCKER_CONTAINERS, &["container", "prune", "-f"], "containers"),
            "Local Volumes" => (&rules::DOCKER_VOLUMES, &["volume", "prune", "-af"], "volumes"),
            _ => continue,
        };
        let mut c = Candidate::new(rule, rule.label, format!("docker://{}", kind.to_lowercase().replace(' ', "-")));
        c.m = Measure { bytes: reclaim, files: total.saturating_sub(active), ..Default::default() };
        c.action = Action::Command { program: docker.clone(), args: args.iter().map(|s| s.to_string()).collect() };
        c.display = Some(format!("docker · {total} {what}, {active} in use"));
        if cfg!(windows) {
            c.notes
                .push("frees space inside Docker's virtual disk; compact that disk to give it back to Windows".into());
        }
        v.push(c);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docker_sizes() {
        assert_eq!(parse_size("12.12GB (100%)"), 12_120_000_000);
        assert_eq!(parse_size("733MB"), 733_000_000);
        assert_eq!(parse_size("1.5kB"), 1500);
        assert_eq!(parse_size("0B"), 0);
        assert_eq!(parse_size(""), 0);
    }
}
