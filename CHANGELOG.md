# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.0] - 2026-12-21

rustyclean now runs on Windows.

### Added

- **Windows version**: one self-contained `rustyclean.exe` for Windows 10 and 11 (x86_64), with the same interface,
  safety levels and commands as on Linux.
- Disk picker on Windows: detects fixed and removable disks with their free space and asks which to scan first
  (`v` in the UI, `--disk C` / `--disk all` on the command line).
- 20 rules for Windows: caches of any browser, Electron or WebView2 app, updater downloads, installer leftovers, Store
  apps, game launchers, IDEs, crash dumps, update downloads, Delivery Optimization, servicing logs, driver installers and
  more. WSL / Docker virtual disks, `hiberfil.sys` and `Windows.old` are shown as LOCKED with advice.
- *Run as admin* button (`u`) that restarts with administrator rights to clean Windows' own leftovers.
- Rules on both systems for .NET `bin` / `obj`, the NuGet package folder, and Unity / Unreal caches.
- [`docs/WINDOWS.md`](https://github.com/C15C01337/RustyClean/blob/main/docs/WINDOWS.md): where junk collects on Windows, what is
  safe to delete and what never is, with sources.

### Changed

- Sizes in the category list no longer include LOCKED items, so they show what can really be freed.
- The details of a LOCKED item say that it will not be touched, instead of "deletes files".

### Security

Found and fixed in the review of the Windows version before its first release, so never shipped
([`docs/AUDIT.md`](https://github.com/C15C01337/RustyClean/blob/main/docs/AUDIT.md#windows-version-020)):

- A `docker.exe` in the same folder as `rustyclean.exe`, for example in Downloads, is never run.
- As administrator, the files of other users are left alone, and PowerShell loads only modules that came with Windows.
- Which folders belong to Windows is asked from Windows, not read from environment variables.
- The deletion guard protects those folders with `--home` as well.

## [0.1.0] - 2026-12-17

First public release.

### Added

- Terminal UI with mouse support: summary cards, category sidebar, sortable and filterable list, details
  pane, cleanup-plan dialog with dry-run, live progress and a result summary.
- Headless `scan` (text or `--json`), `clean` (`--yes`, `--include-review`) and `rules` commands with
  exit codes for scripting.
- 60 detection rules in 10 categories: AI coding agents, browser automation, temp files, `node_modules`,
  virtual environments, build artifacts, package caches, Docker, ML models and app caches.
- Four concurrent scan phases (temp, home caches, project trees, Docker) that stream results as they are
  measured.
- Safety levels SAFE / REVIEW / CAUTION / LOCKED, with automatic downgrades for paths in use by a running
  process, owned by another user, or recently modified or read.
- Race-free parallel deletion through directory handles; Docker and conda cleaned with their own
  commands; a private history log of everything removed.
- Static Linux binaries for x86_64 and aarch64 attached to each GitHub release.

### Security

These issues were found and fixed in the pre-release review ([`docs/AUDIT.md`](https://github.com/C15C01337/RustyClean/blob/main/docs/AUDIT.md)) and
never shipped:

- Deletion never follows a symlink swapped in during removal and never crosses a mount point.
- `--tmp` refuses `/`, system directories and `$HOME`; `--home /` is refused.
- As root, other users' files are REVIEW at most, and a `conda` binary owned by someone else is never run.
- File names are escaped in headless output, so they cannot inject terminal escape sequences.
- A timed-out `docker` command is killed without a PID-reuse race.
- The history log is readable only by you (`0600`).
- The deletion guard refuses anything inside credential stores (`~/.ssh`, `~/.gnupg`, `~/.aws`, …).
- `#![forbid(unsafe_code)]`.

[Unreleased]: https://github.com/C15C01337/RustyClean/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/C15C01337/RustyClean/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/C15C01337/RustyClean/releases/tag/v0.1.0
