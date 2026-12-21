//! rustyclean: a fast, safety-first disk cleaner for developers, on Linux and
//! Windows.
//!
//! Finds and explains what AI coding agents, package managers, build tools,
//! browsers and Docker leave behind, ranks it by how much you get back and how
//! safe it is to remove, and deletes it from a mouse-driven terminal UI.
//!
//! Module map (see `docs/ARCHITECTURE.md` for the full picture):
//!
//! | module    | role                                                          |
//! |-----------|---------------------------------------------------------------|
//! | `config`  | command line, validated scan roots                            |
//! | `rules`   | the detection catalog and the matchers that apply it          |
//! | `scan`    | concurrent scan phases, streaming measured candidates         |
//! | `os`      | everything that differs between Linux and Windows             |
//! | `inuse`   | which paths running processes hold                            |
//! | `planner` | safety downgrades, grouping, priority score                   |
//! | `clean`   | guard, parallel deletion, tool commands, history log          |
//! | `docker`  | reclaimable Docker space via the docker CLI                   |
//! | `report`  | headless `scan` / `clean` / `rules` output                    |
//! | `ui`      | the terminal UI                                               |

// No `unsafe` at all on Linux. Windows has no safe wrapper for the calls that
// make deletion race-free, so `os::windows` (and nothing else) may use it.
#![cfg_attr(not(windows), forbid(unsafe_code))]
#![cfg_attr(windows, deny(unsafe_code))]

mod clean;
mod config;
mod docker;
mod fmtx;
mod inuse;
mod model;
mod os;
mod planner;
mod report;
mod rules;
mod scan;
mod ui;
#[cfg(windows)]
mod windirs;

use clap::Parser;
use config::{Cli, Cmd};
use std::process::ExitCode;

fn main() -> ExitCode {
    os::harden();
    let cli = Cli::parse();
    if let Some(Cmd::Rules) = cli.cmd {
        return report::rules();
    }
    let cfg = match cli.config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("rustyclean: {e}");
            os::pause_if_standalone();
            return ExitCode::from(2);
        }
    };
    match cli.cmd {
        None => match ui::run(cfg, cli.dry_run) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("rustyclean: {e}");
                os::pause_if_standalone();
                ExitCode::FAILURE
            }
        },
        Some(Cmd::Rules) => report::rules(),
        Some(Cmd::Scan { json, limit }) => report::scan(cfg, json, limit),
        Some(Cmd::Clean { yes, include_review }) => report::clean(&cfg, yes, include_review, cli.dry_run),
    }
}
