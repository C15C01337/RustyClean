# Architecture

This document is for people changing rustyclean. It explains how a scan becomes a list of explained
items and how a selection becomes deleted files, and where each piece lives. The user-facing overview is in
the [README](../README.md#how-it-works).

## Overview

```mermaid
flowchart LR
    CLI["config<br/>validated roots"] --> SCAN
    subgraph SCAN["scan (rayon pool)"]
        T[temp]
        H[caches]
        P[projects]
        D[docker]
        W["windows<br/>(on Windows)"]
    end
    R["rules<br/>catalog + matchers"] -.-> SCAN
    U["inuse<br/>open files snapshot"] -.-> PL
    SCAN -->|Candidate| PL["planner<br/>adjust · group · score"]
    PL -->|Item, streamed| UI["ui / report"]
    UI -->|Job| CL["clean<br/>guard · remove · commands"]
    CL -->|CleanEvent| UI
    CL --> LOG[(history.jsonl)]
```

The binary is one crate for Linux and Windows. Everything that depends on the system is behind one interface in
[`src/os`](#platform-layer-os), the only place with `unsafe` code (on Windows; there is none on Linux). The scanner and the cleaner each run on a background
thread with their own rayon pool. Each talks to the front end (the TUI or the headless report) through an
`mpsc` channel plus a shared struct of atomic progress counters. Neither front end blocks on the other
threads: the TUI polls the channel between frames.

## Data model (`model.rs`)

| Type | What it is |
|---|---|
| `Rule` | A static description of one kind of disposable data: id, label, `Category`, default `Safety`, *why* it can go and *how it comes back*. All of them live in `rules/catalog.rs`. |
| `Candidate` | One path the scanner found: its rule, `Measure`, owner, current safety, notes, `scope` (the folder it is used together with), `Action`, recency windows and an optional group key. |
| `Measure` | Allocated bytes (`st_blocks × 512` or `AllocationSize`, hard links shared out), file count, newest mtime, newest file atime, unreadable-entry count. |
| `Item` | What the UI shows: one or more candidates merged, with entries sorted largest first, a safety level, notes and a priority score. |
| `Action` | `Delete`, or `Command { program, args }` for tools that must clean themselves (`docker … prune`, `conda clean`). |
| `Safety` | `Safe < Review < Caution < Protected`. Ordered, so `Candidate::downgrade` can only move towards *more* careful. |

## Configuration (`config.rs`)

`Cli` (clap) becomes a `ScanConfig`. All roots are canonicalised and validated here, before anything
runs:

- `--home /` is refused;
- `--tmp` refuses `/`, top-level system directories, anything inside `/usr`, `/etc`, `/proc`, … and
  `$HOME` or its parents, because every entry directly inside a temp root is a candidate;
- `threads` defaults to 2 × cores, clamped to 2..=128;
- `uid` is the effective uid (`rustix::process::geteuid`); unused on Windows.

On Windows, `--disk` picks the disks and `on_disks()` narrows an existing configuration to some of them, which is
what the disk picker does. `windirs.rs` finds the special folders (`AppData`, `ProgramData`, …) and which system
trees are protected. With `--home` the scan is a closed scope: it never looks at the real profile or system.

## Platform layer (`os/`)

`os/linux` and `os/windows` offer the same functions, and `os/mod.rs` picks one at compile time. The rest of the
code has no system calls, and compares paths only through `os::fold` / `os::key` (which ignore case on Windows).

| Function | Linux | Windows |
|---|---|---|
| `measure` | `read_dir` + `lstat` | `GetFileInformationByHandleEx(FileFullDirectoryInfo)`: 64 KB of entries per call with size and times included, so files are not opened one by one |
| `remove_path` | `openat` / `unlinkat`, `O_NOFOLLOW` | `NtCreateFile` relative to the parent's handle, reparse points opened as themselves, POSIX delete with a classic fallback |
| `open_paths` | `/proc/<pid>/{cwd,exe,fd,maps}` | The system handle table, module snapshots and each process's working directory. Name lookups run on helper threads with a watchdog, because one query on a busy pipe can hang. |
| `delete_blocker` | nothing (ownership decides) | Opens the item for deletion and closes it again: tells in advance what Windows would refuse |
| `disks` | none | Fixed and removable disks with label, file system and free space |
| `restart_elevated` | none | `ShellExecuteW` with `runas` |

## Rules (`rules/`)

`catalog.rs` holds only data: a single `catalog!` macro invocation defines every `pub static Rule` and
builds `ALL_RULES` in the same order, so nothing can be listed in one place and missing from the other.

The matchers are pure functions over names, so they are cheap to unit-test:

| File | Matches |
|---|---|
| `tmp.rs` | `classify_tmp` sorts a temp entry into a known tool (`TmpClass::Match`), the system's own files (`Protected`), the Claude Code temp root, or `Generic`. `signature` recognises browser profiles, venvs, scratch projects and git checkouts from a directory's first 512 names. `temp_stem` recovers the `mkdtemp` prefix, so three or more siblings with the same stem become one "generated by a tool" group. |
| `home.rs` | `HOME_TARGETS` (fixed paths relative to `$HOME`), `CACHE_CHILDREN` (folders in `~/.cache`), conda bases and editor-server builds, plus the top-level home folders the project walk skips. |
| `project.rs` | `marker_of` turns file names into bit flags (`mk::CARGO_TOML`, …). `project_child` decides whether a subfolder is disposable *given its parent's markers*, so `target/` counts as Cargo output only next to a `Cargo.toml`. `content_rule` recognises a directory by what it contains (a venv by `pyvenv.cfg`). |

## Scanning (`scan/`)

`scan::start` spawns a thread that builds a rayon pool, takes one `InUse` snapshot, and runs four phases
inside a `rayon::scope`:

| Phase | What it does |
|---|---|
| temp | Lists each temp root once, counts `mkdtemp` stems, then classifies entries in parallel. Small unrecognised entries fold into one "small leftovers" item; large unrecognised ones are REVIEW. |
| caches | Checks `HOME_TARGETS`, every child of `~/.cache`, conda bases (cleaned with `conda clean` only when the binary is owned by the user) and editor-server builds other than the newest. |
| projects | A parallel directory walk from the project roots (default `$HOME`). At the top of home it skips dot-directories and a few large tool folders (`snap`, conda installs, Android). It never descends into a match, stops at depth 48 and never enters a conda installation (the caches phase owns those). |
| windows | Windows only (`scan/windows.rs`): leftovers of Windows itself, driver installers, `found.NNN`, the Recycle Bin of each disk, and advice for virtual disks and `hiberfil.sys`. |
| docker | Asks the `docker` CLI (`docker system df`, 8-second timeout) for reclaimable images, build cache, containers and volumes. Skipped with `--no-docker` or when the daemon is unavailable. |

On Windows, *caches* also expands `WINDOWS_TARGETS` and looks through `AppData` for the `Local State` file that every
Chromium-based program has. The caches next to it are offered; everything else there is the user's data.
*projects* walks every chosen disk. It skips Windows, programs and games (`drive_skip`), never enters a folder that
looks like an installed program, and marks finds outside the profile, code folders and git repositories as REVIEW.

Listing open files takes a moment on Windows, so the in-use snapshot has its own thread. Items measured before it
is ready are parked, and none is shown before it was checked.

`measure` sums a tree in parallel, stays on one filesystem (`st_dev`) and counts unreadable entries
instead of failing.

Every measured candidate goes through `Shared::submit`, which drops empty ones, calls `planner::adjust`,
and then sends a stand-alone item to the channel immediately or parks a grouped one under
`(rule, group key, safety)`. Groups are flushed when their phase finishes. This is why results appear while
the scan is still running.

## Planning (`planner.rs`)

`adjust` applies the downgrades, in this order:

1. owned by another user: LOCKED for a normal user; REVIEW at most for root;
2. held by a running process (cwd, exe, open fd or mapping, from the `InUse` snapshot): LOCKED. With a `scope`, anything held in
   that folder counts, so all caches of a running app are LOCKED together;
3. modified within the candidate's `recent_secs`: SAFE becomes REVIEW;
4. read within its `use_secs` (file atimes): SAFE becomes REVIEW.

Each downgrade adds a note, and the UI shows those notes as the explanation.

`build` merges candidates into an `Item`: entries sorted by size, location set to the common parent, and
`score = bytes × safety weight × staleness`. The weights are 1.0 / 0.45 / 0.12 / 0 for SAFE / REVIEW /
CAUTION / LOCKED, and staleness grows linearly from 1× to 4× over 180 days untouched. The default sort is
by score: big, safe and old first.

## In-use detection (`inuse.rs`)

`InUse::snapshot(roots)` asks `os::open_paths` what every process it may inspect holds. It keeps only paths under the scan roots, as a sorted vector. `holder(path)` reports a process
using that path or anything below it. The snapshot is taken once per scan and again right before cleaning.

## Cleaning (`clean/`)

```mermaid
flowchart TD
    J[Jobs from selected items] --> P{Action}
    P -->|Command| C["run one at a time<br/>(docker, conda)"]
    P -->|Delete| D[par_iter over jobs and paths]
    D --> G{"Guard::check"}
    G -->|refused| F[reported as failed]
    G -->|ok| I{"in use now?"}
    I -->|yes| F
    I -->|no| RM["remove_path<br/>(directory handles)"]
    C & RM --> L["history.jsonl (0600)"]
    C & RM --> E[CleanEvent → UI]
```

`clean::start` turns the selection into `Job`s and runs `execute` on a background thread. That function:

1. raises the soft `RLIMIT_NOFILE` (to the hard limit, at most 65,536);
2. takes a fresh `InUse` snapshot;
3. runs tool commands sequentially (each talks to one daemon) while deletions run in parallel;
4. logs every result to the history file (not in dry-run) and streams it to the UI.

**Guard** (`guard.rs`): a last check, independent of the rules, applied to every path just before removal.
It refuses a path that:

- is not absolute or contains `.` / `..`;
- has fewer than three components;
- is outside the scan roots;
- has a symlinked parent;
- is `/`, `$HOME` or one of its parents, `~/.cache`, a scan root, or a protected directory (`~/.config`, `~/.cargo`, …);
- is inside a credential store (`~/.ssh`, `~/.gnupg`, `~/.aws`, …);
- on Windows: is inside a system tree (`C:\Windows`, `C:\Program Files`, `C:\ProgramData`, …) other than the places in
  `rules::system_places`, in another user's profile, or a data folder such as `Local Storage` under `AppData`.

**Remover** (`os/linux/remove.rs`): race-free deletion built on `rustix`. `os/windows/remove.rs` follows the same steps with
Windows handles.

- `remove_path` opens the parent and confirms through `/proc/self/fd/N` that it is still the canonical
  path the guard checked.
- `remove_dir_at` opens each directory with `O_DIRECTORY | O_NOFOLLOW` relative to its parent's handle,
  records `st_dev` so it never crosses into another filesystem, lists it, and `unlinkat`s each entry.
- An entry that changed type after listing is unlinked, never followed.
- Read-only directories are made writable with `fchmod`. Unreadable ones the user owns are opened
  `O_PATH`, `chmod`-ed through `/proc/self/fd`, and reopened.
- On Windows, a file that is still open is skipped and reported, and the rest is removed.
- The top `PAR_DEPTH` (4) levels are deleted in parallel and deeper levels sequentially, so open
  handles stay bounded.

**History** (`history.rs`): JSON lines at `$XDG_STATE_HOME/rustyclean/history.jsonl` (default
`~/.local/state/…`). The directory is created `0700` and the file `0600`. On Windows it is in
`%LOCALAPPDATA%\RustyClean`, which only the user, administrators and the system can read.

## Front ends

**Headless** (`report.rs`): `scan` uses `scan::run_blocking` and prints a table or JSON. `clean`
re-scans, selects SAFE items (plus REVIEW with `--include-review`) and runs `clean::run_blocking`. All
text output passes through `fmtx::printable`, so file names cannot carry terminal escape sequences.

**TUI** (`ui/`):

| File | Role |
|---|---|
| `mod.rs` | Terminal setup and teardown (including after a panic). The event loop redraws on input or background progress, every 50 ms while busy and every 250 ms when idle, and drains queued mouse motion before redrawing. |
| `app.rs` | All state: items, selection, filters, sort, mode (`Normal`, `Disks`, `Plan`, `Cleaning`, `Result`, `Help`), plus key and mouse handling. `poll_bg` drains the scan and clean channels. |
| `draw.rs` | Pure rendering. Every clickable thing registers `(Rect, Hit)` in `app.hits` as it is drawn, and mouse events are resolved against the hits of the last frame, topmost first. When a dialog is open only its own hits count (`modal_hits_from`). |
| `theme.rs` | Colours per safety level and category. Colour is never the only signal: every chip also has a text label. |
| `snapshot.rs` | Test-only: a synthetic dataset, and a renderer that turns a `TestBackend` buffer into the SVG screenshots used in the README. |

Dialogs are sized with `dialog_height`, which counts word-wrapped rows, so no line is cut off at any
terminal width.

## Testing

| Kind | Where | Notes |
|---|---|---|
| Unit | `#[cfg(test)] mod tests` in each module | Matchers, planner rules, guard, remover (symlinks, `0o000` dirs, deep trees), history permissions, formatting, layout helpers |
| UI | `ui::snapshot` | Renders every screen from synthetic data. The test checks that no path outside the fake home `/home/dev` appears. |
| End-to-end | `tests/cli.rs` | Runs the built binary against a fixture home and temp dir (`--home`, `--tmp`, `--no-docker`, XDG variables cleared), including symlink escapes, root validation and escape injection |

The Windows tests also cover junctions swapped in as parents or targets, files that are open, and hard links.

No test touches the real home, `/tmp` itself, or Docker.

## Design decisions

- **Explain everything.** Every item carries its rule's *why* and *regen* text plus the notes from each
  downgrade. A user should never need to know the rules to trust a selection.
- **Downgrade, never upgrade.** Signals can only make an item more careful. The default for anything
  unrecognised is REVIEW or stale-only.
- **Stream results.** Items are sent as soon as they are measured, so the largest wins are usually on
  screen before the walk finishes.
- **Two independent safety layers.** Rules decide what is offered; the guard decides what may be removed.
  A wrong rule should still be stopped by the guard.
- **`unsafe` stays in one place.** Linux needs none: `rustix` was already a dependency through crossterm. Windows has no
  safe wrapper for these calls, so `os/windows` uses `windows-sys` (also in the tree already) and is the only module
  where `unsafe` compiles. Every block says why it is sound.
