# Security and code review

- [rustyclean 0.1.0](#rustyclean-010) (Linux), 2026-12-17
- [Windows version, 0.2.0](#windows-version-020), 2026-12-21

# rustyclean 0.1.0

| | |
|---|---|
| Date | 2026-12-17 |
| Scope | Every source file in `src/` (≈4,600 lines), the build manifest, tests and repository contents, before the first public release |
| Method | Line-by-line manual review of every module; threat modelling of the deletion path; `cargo clippy --all-targets` (default and `pedantic`); a secrets and personal-data sweep of all tracked files; new unit and end-to-end tests for each fix; rendering the UI to check layout |
| Result | 12 issues found and fixed, each with a test where it can be tested; the secrets sweep found nothing. Accepted residual risks are listed at the end. No `unsafe` code remains (`#![forbid(unsafe_code)]`). |

## Threat model

rustyclean deletes files. The assets are **everything it must not delete**: your source code, documents,
credentials, other users' data and the system. The relevant adversaries and failure modes are:

1. **Another local user** who can create files in shared temp directories (`/tmp`, `/var/tmp`) and pick
   their names, and who can modify any directory they own or that is world-writable.
2. **A bug in a detection rule or in the planner** that marks the wrong path as disposable.
3. **The person running it**: a mistyped option, running it as root, or cleaning while a tool is still
   using its files.

The design answers these in layers: rules only match known patterns; the planner downgrades anything in
use, foreign, recent or unusual; a guard re-validates every path before removal; and the removal itself
must not be steerable by the filesystem changing underneath it.

## Findings

Severity: **High**: can delete data outside the selection; **Medium**: can delete or expose data under
plausible conditions; **Low**: narrow conditions or hardening; **Info**: no direct impact.

| ID | Severity | Finding | Status |
|---|---|---|---|
| RC-01 | High | Recursive deletion followed paths, so a symlink swapped in mid-delete was followed | Fixed |
| RC-02 | High | `--tmp` accepted `/`, system directories and `$HOME` | Fixed |
| RC-03 | Medium | Running as root made other users' files SAFE | Fixed |
| RC-04 | Medium | Running as root could execute a user-owned `conda` binary | Fixed |
| RC-05 | Medium | Terminal escape injection through file names in headless output | Fixed |
| RC-06 | Low | PID-reuse race when killing a timed-out `docker` CLI | Fixed |
| RC-07 | Low | Deletion history was world-readable | Fixed |
| RC-08 | Low | The guard protected credential directories but not their contents | Fixed |
| RC-09 | Low | Header status overwrote the subtitle while scanning | Fixed |
| RC-10 | Low | Dialogs clipped their last line when text wrapped | Fixed |
| RC-11 | Info | Test fixtures looked like the author's private temp files | Fixed |
| RC-12 | Info | Code structure, lint and formatting debt | Fixed |
| RC-13 | Info | Secrets and personal-data sweep | Clean |

### RC-01 · High · Deletion followed paths, not directory handles

**Where:** `clean.rs` `remove_tree` (now `src/clean/remove.rs`).

**What:** the tree was removed with `read_dir(path)` / `remove_file(path)` / `remove_dir(path)`, resolving
each path again at every step. Between listing a directory and descending into a subdirectory, anything
able to write to that directory could replace the subdirectory with a symlink; `read_dir` would follow
it and deletion would continue in the link target. This is the race behind CVE-2022-21658 in
`std::fs::remove_dir_all`.

**Impact:** deletion of files outside the selected item with the privileges of the user running
rustyclean. It requires write access inside a tree being deleted, e.g. a world-writable directory you own in
`/tmp`; run as root, the target could be anywhere on the system.

**Fix:** deletion now works entirely on open directory handles via `rustix` (no `unsafe`):

- the parent is opened and its real path (`/proc/self/fd/N`) is compared with what the guard validated;
- every directory is opened with `openat(O_DIRECTORY | O_NOFOLLOW)`, and every entry is removed with
  `unlinkat` relative to that handle;
- an entry that turned into a symlink or file after listing is unlinked, never followed;
- mount points are detected with `fstat` on the handle and never crossed;
- read-only directories (the Go module cache) are fixed with `fchmod` on the handle; owned but unreadable
  directories are opened `O_PATH`, fixed through `/proc/self/fd`, and reopened as the same inode;
- parallelism is limited to the top 4 levels and `RLIMIT_NOFILE` is raised (to at most 65,536), so deep
  trees cannot exhaust file descriptors.

**Tests:** `clean::remove::tests::*` (symlinks to files and directories, `0o555` and `0o000` directories,
trees deeper than the parallel cutoff, a non-canonical parent);
`tests/cli.rs::clean_never_follows_a_symlink_out_of_the_tree`. Performance after the change: 74k files +
18k directories in 0.56 s, 6× faster than `rm -rf` (see the README).

### RC-02 · High · `--tmp` accepted system directories and `$HOME`

**Where:** `src/config.rs`.

**What:** every entry *directly inside* a temp root is a deletion candidate, and an unrecognised entry
untouched for 10 days is SAFE. `--tmp ~` therefore offered `~/Documents`, `~/Pictures`, … as stale
"Temp item"s that <kbd>a</kbd> or `clean --yes` would select. `--tmp /var` (as root) did the same for
`/var/lib`. The guard's "at least 3 path components" rule did not prevent this.

**Fix:** `check_tmp_root` refuses `/`, the top-level system directories (`/home`, `/var`, `/opt`, `/root`,
`/srv`, `/run`, `/mnt`, `/media`), anything inside `/usr`, `/etc`, `/boot`, `/bin`, `/sbin`, `/lib*`,
`/proc`, `/sys`, `/dev`, `/snap`, and `$HOME` or any of its parents. `--home /` is refused as well. Paths
are canonicalised first, so symlinked spellings are caught too.

**Tests:** `config::tests::refuses_temp_roots_that_are_not_disposable`,
`tests/cli.rs::refuses_roots_that_would_expose_the_system_or_home`.

### RC-03 · Medium · Root saw other users' files as SAFE

**Where:** `src/planner.rs` `adjust`.

**What:** items owned by another user are LOCKED, but the check was skipped for uid 0. Under
`sudo rustyclean clean --yes`, other users' stale `/tmp` entries were SAFE and removed.

**Fix:** as root, foreign-owned items are capped at REVIEW with the note *"owned by alice, not root: check
before deleting someone else's files"*. Root can still clean them deliberately, but never by default.

**Test:** `planner::tests::root_never_gets_other_users_files_as_safe`.

### RC-04 · Medium · Root could execute a user-owned `conda`

**Where:** `src/scan.rs` (caches phase).

**What:** the conda package cache is cleaned with `<home>/<conda-base>/bin/conda clean --all --yes`. With
`--home /home/alice` (or `sudo -E`), root would execute a binary Alice can rewrite.

**Fix:** the conda command is used only when the binary is owned by the user running rustyclean.
Otherwise the item falls back to direct deletion and is downgraded to REVIEW with an explanation.

**Test:** `tests/cli.rs::conda_cache_is_cleaned_with_conda_only_when_we_own_it` covers the owned case.
The foreign-owned case needs `chown`, so it is not covered by an automated test.

### RC-05 · Medium · Terminal escape injection (CWE-150)

**Where:** `src/report.rs` (`scan`, `clean`).

**What:** any local user can create `/tmp/$'\e]52;c;…\a'`. The headless report printed item names,
locations, notes and errors verbatim, so such a name could set your clipboard, retitle the terminal or
redraw the screen, depending on the emulator.

**Fix:** `fmtx::printable` renders control characters as visible escapes (`\u{1b}`) in all
human-readable output. The TUI was not affected (ratatui drops control characters) and JSON output was not
affected (serde escapes them).

**Tests:** `fmtx::tests::printable_escapes_control_characters`,
`tests/cli.rs::terminal_escapes_in_file_names_are_neutralised`.

### RC-06 · Low · PID reuse when killing a timed-out `docker`

**Where:** `src/docker.rs` `run_capture`.

**What:** a helper thread owned and reaped the child, and on timeout the main thread called
`unsafe { libc::kill(pid) }`. If the child exited and was reaped between the timeout and the `kill`, the
pid could already belong to an unrelated process.

**Fix:** the `Child` stays on the calling thread and is polled with `try_wait`; on timeout it is killed
with `Child::kill` *before* being reaped, so the pid is still ours. A helper thread only drains stdout.
The `unsafe` block and the direct `libc` dependency are gone.

### RC-07 · Low · World-readable deletion history

**Where:** history log (now `src/clean/history.rs`).

**What:** `~/.local/state/rustyclean/history.jsonl` lists every removed path, which reveals project names
and layout. It was created with the default umask (typically `0644`) in a `0755` directory.

**Fix:** the log is created `0600`, directories created for it are `0700`, and an existing log is tightened
to `0600` when opened.

**Tests:** `clean::history::tests::log_is_private`; the end-to-end clean test checks the mode.

### RC-08 · Low · Credential stores were protected only at the top

**Where:** the deletion guard (now `src/clean/guard.rs`).

**What:** the guard refused `~/.ssh` itself but not paths inside it. No rule targets those paths, but the
guard exists precisely for the case where a rule is wrong.

**Fix:** anything inside `~/.ssh`, `~/.gnupg`, `~/.password-store`, `~/.pki`, `~/.aws`, `~/.azure`,
`~/.kube`, `~/.docker`, `~/.config/gcloud` or `~/.local/share/keyrings` is refused; `~/.config` and
`~/.local/state` joined the directories that may never be deleted as a whole.

**Tests:** `clean::guard::tests::guard_rejects_dangerous_paths`,
`clean::tests::guard_failures_are_reported_not_deleted`.

### RC-09 · Low · Header overlap

**Where:** `src/ui/draw.rs` `draw_header`.

**What:** the right-aligned scan status only checked that it fit the terminal width, not the space next
to the subtitle, so at common widths it was drawn over it ("disk cleane⠋ scanning"). Found by rendering
the UI for the README.

**Fix:** the status is laid out first and the subtitle is truncated to the room left, or hidden.

### RC-10 · Low · Dialogs clipped wrapped text

**Where:** `src/ui/draw.rs` (cleanup plan, result, help).

**What:** dialog height counted logical lines; when a line wrapped (e.g. the list of tool commands), the
last line, *"symlinks are never followed"*, fell outside the dialog.

**Fix:** `dialog_height` sizes dialogs from word-wrapped rows.

**Test:** `ui::draw::tests::wraps_like_a_paragraph`.

### RC-11 · Info · Fixture names

Unit-test fixtures used temp names that looked like the author's own projects. They were replaced with
neutral names (`acme-test-fixtures-5dnYoK`, `fw-dump-reverse.ukDLn3`, …). The README screenshots are
rendered from synthetic data (`src/ui/snapshot.rs`) under a made-up home, `/home/dev`, and a test checks
that no other home path appears in them.

### RC-12 · Info · Structure and code quality

- `clean.rs` (538 lines, four concerns) became `clean/{mod,guard,remove,history}.rs`; `rules.rs`
  (954 lines) became `rules/{catalog,tmp,home,project}.rs` with re-exports, so call sites did not change.
- The catalog is one `catalog!` macro that also generates `ALL_RULES`, so a new rule can no longer be
  missing from `rustyclean rules`.
- The cleaner thread's 8-argument entry point takes a `Run` value; `/etc/passwd` is read once per run
  instead of once per foreign item; dead code in `report.rs` and a side-effecting `map` in the UI removed.
- `cargo clippy --all-targets -- -D warnings` is clean (13 warnings before); `rustfmt.toml` matches the
  code's existing 120-column style and the whole tree is formatted.
- `#![forbid(unsafe_code)]`: both `unsafe` blocks were replaced (`rustix::process::geteuid`,
  `Child::kill`); `libc` is no longer a direct dependency. `rustix` was already in the dependency tree
  through crossterm, so no new crate was added.
- Tests grew from 26 to 47, including 7 end-to-end tests that run the binary against a synthetic home and
  never touch the machine they run on.
- Added: crate metadata and MSRV (`rust-version = "1.88"`), CI (fmt, clippy, tests, MSRV build), licence
  files, `SECURITY.md`, `CONTRIBUTING.md`.

### RC-13 · Info · Secrets and personal data

All tracked files were searched for API keys, tokens, private keys, passwords, cloud credentials, email
addresses, IP addresses, URLs and user-specific paths. **Nothing was found.** Test paths use placeholders
(`/home/u`, `/home/dev`).

What the program itself touches:

- **Network:** none. rustyclean opens no sockets. The only programs it runs are the local `docker` CLI
  and, when cleaning the conda cache, a `conda` binary you own.
- **Reads:** file *metadata* (never file contents) under the scan roots; `/proc/<pid>/{comm,cwd,exe,fd,maps}`
  of processes you may inspect; `/etc/passwd` to name file owners.
- **Writes:** only the history log, and only when cleaning for real.
- **Output:** `scan` and `scan --json` print absolute paths from your machine. Review them before pasting
  them into an issue.

## Residual risks (accepted)

| Risk | Why it is accepted / mitigation |
|---|---|
| A process that opens a file *after* the pre-delete in-use snapshot is not detected | The window is milliseconds. On Unix an open file's data survives until it is closed. |
| Other users' processes cannot be inspected by a normal user | Their files are LOCKED anyway (RC-03 for root). |
| "Recently used" depends on access times | Absent on `noatime` mounts; modification-time checks still apply. Documented in the README. |
| `docker … prune` and `conda clean` have no timeout | Runs one at a time in the background. <kbd>Ctrl</kbd>+<kbd>C</kbd> quits and ends them with the process. |
| `docker` is resolved through `PATH` | Standard behaviour; under `sudo`, `secure_path` applies. |
| Deletion is permanent | By design; dry-run, the plan dialog, CAUTION double-confirmation and the history log are the mitigations. |

## Before publishing

- Git records the configured author email in every commit. If you prefer not to publish your address, set
  `git config user.email` to your GitHub `…@users.noreply.github.com` address before the first commit.
- Enable **private vulnerability reporting** in the repository settings (Security → Advisories) so the
  process in `SECURITY.md` works.

# Windows version, 0.2.0

| | |
|---|---|
| Date | 2026-12-21 |
| Scope | Everything that changed since 0.1.0: the platform layer in `src/os`, the Windows rules and scanner, the guard, the disk picker, the CI and release workflows |
| Method | Line-by-line review; RC-14, 15, 18 and 19 proved with a failing test or a probe on Windows 11 before they were fixed, the others found by reading; all tests on Linux and on Windows 11; `clippy -D warnings` for both, with `undocumented_unsafe_blocks` for Windows; a real cleanup of a throw-away folder through the UI; the locked dependencies compared with the RustSec advisory database (208 crates, none affected) |
| Result | 9 issues found and fixed before the first Windows release. Residual risks are listed below. |

## What is new in the threat model

- **Downloads is where a Windows program is run from**, and web pages can put files there. Whatever is next to
  `rustyclean.exe` is not to be trusted.
- **Administrator rights.** Restarted with *Run as admin*, the program must not run code from, or decide what to protect
  by, anything a normal program of the same user can change.
- **A whole disk is searched**, so Windows, installed programs and other people's profiles are within reach.

## Findings

| ID | Severity | Finding | Status |
|---|---|---|---|
| RC-14 | High | A `docker.exe` next to `rustyclean.exe` was run | Fixed |
| RC-15 | Medium | As administrator, projects of other users could be SAFE | Fixed |
| RC-16 | Medium | As administrator, PowerShell could load a module from the user's Documents | Fixed |
| RC-17 | Medium | Protected system folders came from environment variables | Fixed |
| RC-18 | Low | With `--home`, the guard did not know the system folders, and the UI still offered disks | Fixed |
| RC-19 | Low | `--projects` inside a synced folder lost the "deletes it from the cloud too" warning | Fixed |
| RC-20 | Low | Default temp folders were checked before links in them were resolved | Fixed |
| RC-21 | Low | *Run as admin* dropped a dry-run that was switched on in the UI | Fixed |
| RC-22 | Info | The Windows jobs in CI and in the release would have failed | Fixed |

- **RC-14.** `docker` was started by name. Windows then looks in the folder of the running program first. A probe
  with another program under that name confirmed it. `docker.exe` is now looked up in Program Files and then in `PATH`,
  and started by its full path. In addition, `SetDefaultDllDirectories` limits libraries that are loaded later to `System32`. The
  same probe with 26 library names showed that none is loaded from the program's own folder.
- **RC-15.** On Linux, ownership keeps other users' files at REVIEW. The Windows version has no such check, so a git
  repository in `C:\Users\someone` counted as the user's own. The walk now enters only the user's own profile, and the
  guard refuses the others unless `--projects` points there.
- **RC-16.** `Delete-DeliveryOptimizationCache` and `Clear-RecycleBin` are found through `PSModulePath`, which starts with a
  folder the user can write to. The command now sets it to the modules that came with Windows.
- **RC-17.** A user can override `SystemRoot` or `ProgramFiles` for their own programs. The folders now come from
  `GetSystemWindowsDirectoryW` and `SHGetKnownFolderPath`, and are protected by name on every disk as well.
- **RC-18.** `--home X --projects C:\` would have passed `C:\Windows\System32\x` through the guard. The scanner never
  offers it, but the guard is there for the case that the scanner is wrong. It now always knows this machine's folders.
- **RC-22.** GitHub's Windows runners are elevated, where `conda` is not run on purpose, and a test expected it to be. Git
  there checks files out with CRLF, which the release's version check does not match; `.gitattributes` now
  keeps LF everywhere.

## `unsafe`

There is none outside `src/os/windows`; the compiler refuses it. Inside, each block is one system call or reads a
buffer such a call just filled, and has a comment that says why it is sound. No function that is exported from there is
`unsafe`. `query` accepts only types that are tied to the right information class, so it cannot be misused either.

## Residual risks (accepted)

| Risk | Why it is accepted / mitigation |
|---|---|
| *Run as admin* is tested only up to Windows' own question | It cannot be answered by an automated test. What is different as administrator is covered by unit tests. |
| Open files of programs that run as administrator are invisible to a normal user | Windows itself usually refuses to delete a file that is open. |
| If the list of open files is incomplete (Windows denies it, or it takes over 4 seconds), an app's other caches may not be LOCKED | Files that are open stay, and what is deleted is a cache. |
| On a shared data disk (not in `C:\Users`), projects of other users look like your own | Only if Windows lets you delete them, and only in a git repository or code folder. Everything else there is REVIEW. |
| As administrator, a junction planted by another program of the same user could redirect the history log | It can only create or extend a file called `history.jsonl`. |
| The `.exe` is not code-signed | Releases have SHA-256 sums, and are built by a public workflow from the tagged source. |
