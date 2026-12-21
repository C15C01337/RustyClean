<h1 align="center">rustyclean</h1>

<p align="center">
  <b>A fast, safety-first disk cleaner for developers, on Linux and Windows.</b><br>
  Finds what AI coding agents, package managers, build tools, browsers, apps and Docker leave behind,<br>
  explains every item, ranks it by how much you get back and how safe it is to remove,<br>
  and cleans it from a mouse-driven terminal UI.
</p>

<p align="center">
  <a href="https://github.com/C15C01337/RustyClean/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/C15C01337/RustyClean/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue">
  <img alt="Rust 1.88+" src="https://img.shields.io/badge/rust-1.88%2B-orange">
  <img alt="Platforms: Linux and Windows" src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows-lightgrey">
</p>

<p align="center">
  <img src="docs/screenshots/main.svg" alt="rustyclean main view: summary cards, category sidebar with size bars, the ranked item list with safety badges, and a details panel explaining the selected item" width="100%">
  <br><sub>The real UI, rendered from demo data (see <a href="#screenshots">Screenshots</a>).</sub>
</p>

<p align="center">
  <a href="https://github.com/C15C01337/RustyClean/releases/latest/download/rustyclean-x86_64-pc-windows-msvc.exe"><b>⬇ Download for Windows</b> (one .exe, nothing to install)</a>
  &nbsp;·&nbsp; <a href="#on-linux"><b>Install on Linux</b></a>
  &nbsp;·&nbsp; <a href="docs/WINDOWS.md">What is safe to delete on Windows?</a>
</p>

---

**Contents:** [Why](#why) · [Install](#install) · [Quick start](#quick-start) · [Windows](#windows) · [What it finds](#what-it-finds) ·
[Safety model](#safety-model) · [The interface](#the-interface) · [Headless use](#headless-use) ·
[How it works](#how-it-works) · [Performance](#performance) · [Project stats](#project-stats) ·
[Limitations](#limitations) · [Contributing](#contributing) · [License](#license)

## Why

A developer machine fills up with gigabytes nobody asked for, often in places nobody looks:

- AI coding agents write session scratch space, shell snapshots, checkpoints and transcripts to `/tmp` and
  `~/.claude`, `~/.codex`, … Single-binary CLIs built with Bun unpack hidden `.so` files into `/tmp` **on
  every launch** and never remove them.
- Headless browsers (Playwright, Puppeteer, browser MCP servers) leave a fresh profile per run.
- `node_modules`, `target/`, virtual envs, `.next`, `__pycache__`, … pile up across every project you
  have ever cloned.
- Package caches (npm, npx, pip, uv, Cargo, Go, Gradle, conda, …) and Docker grow without bound.
- On Windows, every browser, Electron and WebView2 app keeps its own copy of a browser cache, and
  updaters, installers and crash reports leave the rest.

Generic disk-usage tools show *where* the space is. rustyclean also tells you **what it is, why it is safe
to remove, and how it comes back**, refuses anything a running process is using, and lets you clean it in
a few keystrokes or clicks.

## Install

### On Windows

Windows 10 or 11, x86_64. It is **one `.exe`**: no installer, no runtime, nothing else to download.

1. Download [`rustyclean-x86_64-pc-windows-msvc.exe`](https://github.com/C15C01337/RustyClean/releases/latest/download/rustyclean-x86_64-pc-windows-msvc.exe).
   The [latest release](https://github.com/C15C01337/RustyClean/releases/latest) also has a `.zip` with the documentation.
2. Double-click it, or run it in Windows Terminal.
3. Pick a disk, and look at what it found. Nothing is deleted until you select items and confirm.

The file is not code-signed, so SmartScreen may ask the first time: *More info → Run anyway*. To check the
download first, compare this with the `.sha256` file next to it in the release:

```powershell
(Get-FileHash rustyclean-x86_64-pc-windows-msvc.exe).Hash.ToLower()
```

### On Linux

**Prebuilt binary** (static, x86_64 or aarch64) from the [latest release](https://github.com/C15C01337/RustyClean/releases/latest):

```sh
target=$(uname -m)-unknown-linux-musl
base=https://github.com/C15C01337/RustyClean/releases/latest/download
curl -fsSL -O "$base/rustyclean-$target.tar.gz" -O "$base/rustyclean-$target.tar.gz.sha256"
sha256sum -c "rustyclean-$target.tar.gz.sha256"
tar -xzf "rustyclean-$target.tar.gz"
install -Dm755 "rustyclean-$target/rustyclean" ~/.local/bin/rustyclean
```

### From source

Needs Rust 1.88+, on either system:

```sh
# Latest from GitHub
cargo install --git https://github.com/C15C01337/RustyClean

# Or from a clone
git clone https://github.com/C15C01337/RustyClean && cd RustyClean
cargo install --path .

# The Windows .exe, built on Linux (needs mingw-w64)
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

Optional: the `docker` CLI (for Docker cleanup) and a terminal with mouse support and true colour.
The UI needs at least 72×18 cells and shows the summary cards from 30 rows up.

## Quick start

```sh
rustyclean                 # scan and open the TUI
rustyclean --dry-run       # same, but nothing can be deleted
rustyclean scan            # prioritised report, no TUI
rustyclean rules           # every detection rule, with explanations
```

In the TUI, press <kbd>a</kbd> to select every **SAFE** item, <kbd>⏎</kbd> to review the plan, and confirm.
Everything is also clickable.

## Windows

The Windows version has the same interface, rules engine and safety model.

<p align="center">
  <img src="docs/screenshots/windows.svg" alt="rustyclean on Windows after scanning C: and D:: free space per disk in the header, 22.8 GB safe to clean, and a ranked list with Gradle caches, Chrome cache, npm cache, shader caches and node_modules" width="100%">
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/windows-disks.svg" alt="Disk picker: C:, D: and E: with file system, a usage bar and free space, and the buttons Quit, Run as admin, All disks and Scan C:"><br><sub><b>Pick a disk.</b> The first thing you see. A nearly full disk is red.</sub></td>
    <td width="50%"><img src="docs/screenshots/windows-system.svg" alt="Windows System category: driver installers, crash dumps, update downloads, hibernation file and a WSL virtual disk marked LOCKED with an explanation"><br><sub><b>Windows System.</b> The WSL disk is LOCKED, with an explanation of how to shrink it.</sub></td>
  </tr>
</table>

What is different from Linux:

- **A disk picker.** It detects every fixed and removable disk with its free space, and asks which one to
  scan first. Click a disk, press its letter, or press <kbd>a</kbd> for all of them. <kbd>v</kbd> brings the
  picker back later. On the command line: `--disk D`, `--disk C --disk E`, or `--disk all`.
- **The whole disk, not only your profile.** Projects are found anywhere on the chosen disks, while Windows
  itself, installed programs and game libraries are skipped.
- **App caches found by content.** Any browser, Electron or WebView2 app is recognised by its files, so new
  apps work without a new rule. Only the caches are offered, never logins, history, messages or settings.
- **Windows' own leftovers**: update downloads, Delivery Optimization, crash dumps, servicing logs, driver
  installers and the Recycle Bin. What needs an administrator is LOCKED until you press <kbd>u</kbd> to restart as
  one. Everything in your own profile and projects works without.
- **The files that surprise people**: WSL and Docker virtual disks, `hiberfil.sys` and `Windows.old` are listed
  as LOCKED, with the right way to shrink each one.

Where the junk is on Windows, what is safe, and what must never be deleted by hand, with sources:
[`docs/WINDOWS.md`](docs/WINDOWS.md).

## What it finds

| Category | Examples |
|---|---|
| **AI Agents** | `/tmp/claude-<uid>` session temp; Codex / Cursor / Gemini / OpenCode / Aider / … temp files; hidden `.so`/`.node` files Bun-compiled CLIs extract to `/tmp`; `~/.claude/{debug,shell-snapshots,todos,file-history,projects}`; `~/.codex/{log,cache,sessions}`; Cursor / VS Code / Windsurf server caches and old server builds |
| **Browser Automation** | Headless Chrome/Firefox profiles (recognised by name *and* by content), Playwright artifacts, Playwright-MCP / chrome-devtools-mcp browser downloads, Playwright / Puppeteer / go-rod / Chrome-for-Testing browsers |
| **Temp Files** | Stale `/tmp` and `/var/tmp` entries, `mkdtemp()` leftovers (3+ siblings like `test-run-Ab12Cd`), scratch projects and git clones in temp, dev-tool temp (pytest, pip, go, cargo, esbuild, …) |
| **node_modules** | Every `node_modules` next to a `package.json` |
| **Virtual Envs** | Any directory with a `pyvenv.cfg`, conda envs inside projects, `.tox` / `.nox` |
| **Build Artifacts** | Cargo `target/`; `.next` / `.nuxt` / `.svelte-kit` / `.turbo` / …; `__pycache__` and tool caches (grouped per project); Gradle / Maven output; CMake trees; GN/Ninja `out/` dirs; .NET `bin` / `obj`; Unity and Unreal caches; Dart, Haskell, Elixir, Zig output |
| **Package Caches** | npm `_cacache` and `_npx` (MCP servers), pip, uv, Poetry, PDM, Yarn, pnpm, Bun, Cargo registry, Go build & module caches, Gradle / Maven, conda `pkgs` (via `conda clean`), ccache / sccache |
| **Docker** | Build cache, unused images, stopped containers, unused volumes: always through `docker … prune`, never by touching Docker's files |
| **ML Models** | Hugging Face, PyTorch hub, Whisper, Ollama, LM Studio |
| **App Caches** | Everything else in `~/.cache`, shader and font caches, browser HTTP caches, the trash. On Windows also Electron / WebView2 app caches, updater downloads, game launchers, IDE and media caches, the Recycle Bin |
| **Windows System** | Windows only: crash dumps, error reports, update downloads, Delivery Optimization, servicing logs, `found.000`, unpacked drivers; virtual disks, hibernation file and `Windows.old` as advice |

The paths above are the Linux ones; on Windows the same tools are found in `%TEMP%`, `%LOCALAPPDATA%`,
`%APPDATA%` and your profile, and Visual Studio projects add `.vs` and Visual C++ output.

Run `rustyclean rules` for the full catalog: [64 rules on Linux, 84 on Windows](#project-stats), each with *why it can go* and *how it
comes back*.

## Safety model

Every item gets one of four levels, and the reason is always shown next to it:

| Level | Meaning | Selected by <kbd>a</kbd> / `clean`? |
|---|---|---|
| **SAFE** | Regenerable; nothing of yours is lost | yes |
| **REVIEW** | Probably fine, but recently used, unusual, or not reproducible | only with `--include-review` / manually |
| **CAUTION** | History, models, volumes or slow rebuilds: costly or impossible to restore | manually, with a second confirming click |
| **LOCKED** | In use, not yours, or a system file | never: it cannot be selected |

How an item's level is decided (each rule starts at its own level; checks can only make it *stricter*):

```mermaid
flowchart TD
    A["Path matched by a rule<br/>(rule sets SAFE / REVIEW / CAUTION / LOCKED)"] --> B{"Owned by<br/>another user?"}
    B -- "yes, you are not root" --> L["🔒 LOCKED"]
    B -- "yes, you are root" --> R1["at most REVIEW<br/>(never pre-selected)"] --> C
    B -- no --> C{"Held by a running process?<br/>cwd · exe · open fd · mmap"}
    C -- yes --> L
    C -- no --> D{"Modified recently?"}
    D -- yes --> R["REVIEW"]
    D -- no --> E{"Files read recently?<br/>(newest atime)"}
    E -- yes --> R
    E -- no --> K["keeps its level"]
```

**What moves an item to a stricter level**

- **In use**: anything a running process has open, has mapped, runs from or uses as its working directory
  is LOCKED (read from `/proc/*/{fd,maps,cwd,exe}`, or from Windows' table of open handles). That protects an
  active agent session, a running dev server or an open browser. The caches of a Windows app or browser
  profile count as one: if the app has anything there open, all of them are LOCKED.
- **Not yours**: entries owned by another user are LOCKED. When you run as root they are never SAFE (at most
  REVIEW), so root cannot one-click other users' data.
- **Recently modified**: AI temp within 24 h, extracted libraries and dev-tool temp within 1 h, browser
  profiles within 6 h, project artifacts within 2 days, `mkdtemp()` leftovers within 3 days, unknown temp
  items within 10 days (the systemd-tmpfiles policy).
- **Recently used**: the newest *file access time* shows when something was last read. `node_modules` /
  `target` / build output used in the last 7 days, or venvs used in the last 30 days, become REVIEW.
- **Not reproducible**: a venv with no `requirements*.txt` / `pyproject.toml` / lock file next to it, or a
  `node_modules` with no `package.json`, is REVIEW.
- **Large and unknown**: unrecognised temp items of 256 MB or more are REVIEW.
- **Outside your own folders** (Windows): `node_modules` and builds found on a disk outside your profile, a code
  folder or a git repository, and anything in a synced folder such as OneDrive, are REVIEW at most.

**When it deletes**

- Every path is re-checked against a **fresh in-use snapshot** right before deletion.
- A **guard** refuses anything outside the scanned roots, the roots themselves, `$HOME` and its parents,
  key config dirs (`~/.config`, `~/.local`, `~/.cargo`, …), anything inside credential stores
  (`~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.kube`, …), paths with `.` or `..`, and paths with a symlinked parent.
  On Windows it also refuses `C:\Windows`, `C:\Program Files` and `C:\ProgramData` apart from a short list of
  known leftovers, other users' profiles, and your Desktop, Documents, Pictures and Downloads folders themselves.
- Deletion is **race-free**: it works on open directory handles (`openat` / `unlinkat` with `O_NOFOLLOW`),
  so a directory swapped for a symlink mid-delete is unlinked, never followed. Mount points are never
  crossed. Windows gets the same guarantee from handles opened relative to their parent (`NtCreateFile`), and
  junctions are removed as links. Read-only trees (the Go module cache) are made writable as needed.
- Docker is cleaned with its own commands (`docker … prune`), never by deleting its files. The conda
  package cache is cleaned with `conda clean`, but only with a `conda` binary you own; otherwise it is
  REVIEW and the folder is deleted directly.
- `--tmp` refuses `/`, system directories, `$HOME` and its parents: every entry directly inside a temp
  root is a candidate, so a wrong `--tmp` must not expose your files.
- Every action is logged to `~/.local/state/rustyclean/history.jsonl`, readable only by you (`0600`). On
  Windows: `%LOCALAPPDATA%\RustyClean\history.jsonl`.

The full threat model and review are in [`docs/AUDIT.md`](docs/AUDIT.md).

## The interface

### Layout

```text
┌──────────────────────────────────────────────────────────────────────────────────────┐
│ 1  HEADER    rustyclean  [DRY-RUN]  subtitle ....... scan phases / files / dirs / time │
├────────────────────┬────────────────────┬────────────────────┬───────────────────────┤
│ 2  Safe to clean   │ Needs review       │ Caution            │ Selected  (click: plan)│
│    size · count    │ size · count       │ size · count       │ size · count          │
├────────────────────┴────────────────────┴────────────────────┴───────────────────────┤
│ 3  TOOLBAR   Select safe | Select view | Clear | Sort | Filter...        | Dry-run    │
├──────────────────────┬───────────────────────────────────────────────────────────────┤
│ 4  CATEGORIES        │ 5  ITEM LIST                                                  │
│    Top picks         │  [x]  PRI    SIZE   AGE  SAFETY   NAME             LOCATION   │
│    All items         │  [x]  #####  4.7 GB  5w  SAFE     target · api     ~/code/... │
│    ---------------   │  [ ]  ###..  13.9 GB 2mo CAUTION  Hugging Face     ~/.cache/..│
│    AI Agents   4 GB  │   -   .....  860 MB  1d  LOCKED   node_modules     ~/code/... │
│    Temp Files  760MB │  (click a header to sort, wheel to scroll)          scrollbar │
│    ... size bars     │                                                               │
│    legend            │                                                               │
├──────────────────────┴───────────────────────────────────────────────────────────────┤
│ 6  DETAILS   name · category · safety -> action                                       │
│              Where / Size / Why / Comes back / Note                                   │
├──────────────────────────────────────────────────────────────────────────────────────┤
│ 7  FOOTER    Review & clean · 26.8 GB | Rescan | Help | Quit          key hints       │
└──────────────────────────────────────────────────────────────────────────────────────┘
   Dialogs on top: Cleanup plan · Cleaning progress · Result · Help · toasts (bottom right)
```

| # | Region | What it does |
|---|---|---|
| 1 | Header | Live scan progress per phase (temp, caches, projects, docker), then totals and scan time. Shows `DRY-RUN` when deletion is disabled. |
| 2 | Summary cards | Total size and count per safety level, plus the current selection; click *Selected* to review the plan. Shown from 30 rows up. |
| 3 | Toolbar | Select all SAFE in view, select everything in view, clear, cycle the sort, filter by name or path, toggle dry-run. |
| 4 | Categories | ★ *Top picks* (the 25 biggest SAFE wins), *All items*, then each category with a size bar. The wheel over it switches category. |
| 5 | Item list | Checkbox, priority (0–5 bars), size on disk, age, safety badge, name, location. Click headers to sort; LOCKED rows show ⊘ and cannot be selected. |
| 6 | Details | What the item is, where, how big and how old, **why it can go**, **how it comes back**, and any note (why it is REVIEW / LOCKED). |
| 7 | Footer | The primary action with the selected size, rescan, help, quit; freed space for the session. |

### Screenshots

These are from Linux; the Windows ones are [above](#windows). All are the real UI rendered from synthetic demo data
by `ui::snapshot` (no real paths); see
[Contributing](#contributing) to regenerate them.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/scanning.svg" alt="Scanning: results stream into the list while the project walk and Docker phases are still running"><br><sub><b>Scanning.</b> Items stream in as each one is measured; the header shows every phase.</sub></td>
    <td width="50%"><img src="docs/screenshots/ai-agents.svg" alt="AI Agents category: Claude Code transcripts marked CAUTION with an explanation in the details panel"><br><sub><b>A category.</b> AI-agent leftovers; transcripts are CAUTION because they cannot come back.</sub></td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/plan.svg" alt="Cleanup plan dialog: per-category sizes, REVIEW and CAUTION items called out, and the docker / conda commands that will run"><br><sub><b>Cleanup plan.</b> Size per category, REVIEW and CAUTION items called out by name, the tool commands that will run, and a dry-run toggle. CAUTION needs a second confirming click.</sub></td>
  </tr>
</table>

### Keyboard and mouse

| Key | Action |
|---|---|
| <kbd>↑</kbd> <kbd>↓</kbd> / <kbd>j</kbd> <kbd>k</kbd>, <kbd>PgUp</kbd> <kbd>PgDn</kbd>, <kbd>g</kbd> <kbd>G</kbd> | move |
| <kbd>←</kbd> <kbd>→</kbd> / <kbd>h</kbd> <kbd>l</kbd> / <kbd>Tab</kbd> | switch category |
| <kbd>space</kbd> | select / unselect (and move down) |
| <kbd>a</kbd> / <kbd>A</kbd> | select every SAFE item in view / everything in view |
| <kbd>c</kbd> | clear the selection |
| <kbd>s</kbd> / <kbd>o</kbd> | cycle the sort key / reverse the order |
| <kbd>/</kbd> | filter by name, path or rule (<kbd>Esc</kbd> clears) |
| <kbd>⏎</kbd> / <kbd>d</kbd> | review the plan, then clean |
| <kbd>D</kbd> | toggle dry-run |
| <kbd>r</kbd> / <kbd>F5</kbd> | rescan |
| <kbd>v</kbd> | choose another disk (Windows) |
| <kbd>u</kbd> | restart as administrator (Windows) |
| <kbd>?</kbd> / <kbd>F1</kbd> | help |
| <kbd>q</kbd> / <kbd>Ctrl</kbd>+<kbd>C</kbd> | quit |

**Mouse:** everything is clickable: toolbar buttons, the *Selected* card, categories, column headers (click
again to reverse), checkboxes and dialog buttons. Right-click or double-click a row to toggle it. The wheel
scrolls the list, or switches category over the sidebar.

## Headless use

```sh
rustyclean scan                           # prioritised report (top 40; --limit 0 for all)
rustyclean scan --json                    # machine-readable, every item
rustyclean --dry-run clean                # what `clean` would remove
rustyclean clean                          # clean every SAFE item (asks first)
rustyclean clean --yes --include-review   # also REVIEW items, no prompt
```

| Option (global) | Default | |
|---|---|---|
| `--disk DISK` (repeatable, Windows) | the UI asks; `scan` and `clean` take all | `C`, `D:`, … or `all` |
| `--home DIR` | `$HOME` / your profile | home directory to analyse |
| `--tmp DIR` (repeatable) | `/tmp`, `/var/tmp` / `%TEMP%` | temp directories; system dirs and `$HOME` are refused |
| `--projects DIR` (repeatable) | home / every chosen disk | where to look for project artifacts |
| `--no-projects` | | skip the project walk |
| `--no-docker` | | do not call the `docker` CLI |
| `--dry-run` | | never delete anything |
| `--threads N` | 2 × CPU cores | scanner threads (2–128) |

Exit codes: `0` success, `1` some cleanup failed or the prompt was declined, `2` invalid options.

<details>
<summary><b><code>scan --json</code> output format</b></summary>

```json
{
  "scan_seconds": 0.38,
  "files_measured": 410555,
  "items": [
    {
      "name": "node_modules · webapp",
      "rule": "NODE_MODULES",
      "category": "node-modules",
      "safety": "safe",
      "bytes": 1300234240,
      "files": 61233,
      "modified": 1764000000,
      "last_used": 1763900000,
      "priority": 4,
      "score": 1950351360.0,
      "action": { "type": "delete" },
      "paths": ["/home/dev/code/webapp/node_modules"],
      "notes": [],
      "why": "Installed npm/pnpm/yarn/bun dependencies of a JavaScript project.",
      "regen": "Run `npm install` (or pnpm / yarn / bun install) in the project."
    }
  ]
}
```

`safety` is one of `safe`, `review`, `caution`, `locked`. `action` is `{"type":"delete"}` or
`{"type":"command","program":"docker","args":["builder","prune","-af"]}`. Times are Unix seconds;
`modified` is `null` when unknown. Items are sorted by `score` (bytes × safety weight × staleness).
</details>

## How it works

```mermaid
flowchart LR
    CLI["config<br/>CLI + validated roots"] --> SCAN
    RULES[("rules<br/>catalog + matchers")] -.-> SCAN
    subgraph SCAN["scan · work-stealing pool"]
        direction TB
        T["temp<br/>/tmp, /var/tmp"]
        C["caches<br/>$HOME, ~/.cache"]
        P["projects<br/>pruned walk"]
        D["docker<br/>docker system df"]
    end
    INUSE["inuse<br/>open files snapshot"] --> PLAN
    SCAN -- "measured candidates" --> PLAN["planner<br/>adjust · group · score"]
    PLAN -- "item stream" --> UI["TUI / report"]
    UI -- "selected jobs" --> CLEAN
    subgraph CLEAN["clean"]
        direction TB
        G["guard"] --> RM["race-free delete<br/>openat / unlinkat"]
        G --> CMD["tool commands<br/>docker / conda"]
    end
    INUSE2["fresh snapshot"] --> CLEAN
    CLEAN --> LOG[("history.jsonl<br/>0600")]
```

1. **Scan.** Four phases run concurrently on a rayon pool. *temp* classifies every top-level entry of each
   temp root by name, type and content. *caches* checks ~50 fixed home locations and every child of
   `~/.cache`. *projects* walks your project trees, recognising projects by marker files
   (`package.json`, `Cargo.toml`, `pyproject.toml`, …) and **pruning at every match**, so it never descends
   into a `node_modules` it already found. *docker* asks the daemon what is reclaimable. On Windows a fifth
   phase covers Windows' own leftovers, and *projects* walks every chosen disk.
2. **Measure.** Disk usage is the *allocated* size (`st_blocks`; hard links are shared out), measured in
   parallel without following symlinks or crossing filesystems. Each measured item streams to the UI
   immediately.
3. **Plan.** The planner applies the [safety checks](#safety-model), merges similar paths into one row
   (e.g. 112 extracted libraries), and scores each item: `bytes × safety weight × staleness`.
4. **Clean.** Selected items become jobs. Paths go through the guard and a fresh in-use check, then are
   deleted in parallel through directory handles; Docker and conda jobs run their own cleanup commands one
   at a time.

Module-by-module detail: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

## Performance

<p align="center"><img src="docs/charts/performance.svg" alt="Performance: 0.38 s to scan 410,555 files; 0.66 s to clean 74k files and 18k dirs including the scan, 5.2 times faster than rm -rf (3.46 s); scan time by thread count falls from 1.74 s at 2 threads to 0.37 s at the default 32" width="100%"></p>

Measured on a Ryzen 7 5800H (8 cores / 16 threads), WSL2, ext4, warm page cache (version 0.1.0):

| Benchmark | Result |
|---|---|
| Scan a real developer home (410,555 files, 396 items found) | **0.38 s** with `--no-docker` (median of 5), 0.75 s including `docker system df` |
| Clean a synthetic tree: 40 items, 74,040 files + 18,030 dirs, 360 MB | **0.66 s** including the scan (0.56 s deleting) |
| `rm -rf` of the same folders | 3.46 s, so rustyclean is **5.2×** faster |
| Scan time vs `--threads` (2 / 4 / 8 / 16 / 32 / 64) | 1.74 / 1.39 / 0.93 / 0.42 / **0.37** / 0.63 s (median of 3) |
| Release binary (stripped, thin LTO) | 2.0 MB |

On Windows 11 (same machine, NTFS), a scan of a whole `C:` disk with 366,000 files takes about **2 s** once
Windows has the disk's metadata in memory, and took 16.5 s the first time. The `.exe` is 2.1 MB.

The default of 2 threads per core is the fastest setting: scanning is bound by metadata syscalls, so
oversubscription hides their latency until contention takes over at 4×. The two 32-thread figures come
from separate runs (medians of 5 and of 3).

Reproduce: `python3 -I scripts/bench/scan.py target/release/rustyclean` (read-only, prints aggregates only)
and `python3 -I scripts/bench/clean.py target/release/rustyclean <scratch-dir>`.

## Project stats

<p align="center"><img src="docs/charts/rules.svg" alt="84 detection rules, 20 of them only on Windows: 47 SAFE, 29 REVIEW, 4 CAUTION, 4 LOCKED; by category: package caches 17, build artifacts 16, app caches 12, Windows system 10, AI agents 8, temp files 8, browser automation 4, Docker 4, virtual envs 3, node_modules 1, ML models 1" width="100%"></p>

| | |
|---|---|
| Detection rules | Linux: 64 (39 SAFE · 20 REVIEW · 4 CAUTION · 1 LOCKED) in 10 categories. Windows: 84 (47 · 29 · 4 · 4) in 11 |
| Known locations | 49 home paths, 66 `~/.cache` children, 91 places in the Windows profile, 5 editor-server dirs, 32 kinds of project marker (`package.json`, `Cargo.toml`, `pyvenv.cfg`, …) |
| Code | ~7,400 lines of Rust in 36 source files (excluding comments and blank lines), ~2,000 lines of tests |
| Tests | Linux: 45 unit tests and 7 end-to-end tests that run the binary on a synthetic home. Windows: 62 and 10 |
| `unsafe` | Linux: none, `#![forbid(unsafe_code)]`. Windows: only in `src/os/windows`, which wraps the system calls |
| Dependencies | 6 direct (clap, ratatui, rayon, serde_json, unicode-width, and rustix on Linux or windows-sys on Windows) |
| CI | `cargo fmt --check`, `clippy -D warnings`, tests and an MSRV build, on Linux and Windows |

## Limitations

- **Linux and Windows only.** There is no macOS version.
- **Deletion is permanent.** There is no undo or trash; use `--dry-run` and the plan dialog. The history
  log records what was removed.
- **Other users' processes are invisible** to a normal user, so the in-use check only sees your own
  processes. Files owned by other users are LOCKED anyway. On Windows the same goes for programs running as
  administrator, unless rustyclean does too.
- **"Recently used" relies on access times.** On filesystems mounted with `noatime`, reads are not
  recorded, so that signal is missing. Modification times still apply. Windows may also have it turned off.
- **WSL and Docker virtual disks are not compacted** for you. rustyclean shows them and
  [how to do it](docs/WINDOWS.md#wsl-and-docker-virtual-disks-ext4vhdx-docker_datavhdx).
- **`docker volume prune -a`** needs Docker 23 or newer. With older versions that job fails and nothing
  else is affected.

## Contributing

Bug reports, new detection rules and fixes are welcome; see [`CONTRIBUTING.md`](CONTRIBUTING.md) for
the development setup, how to add a rule, and how to regenerate the screenshots and charts. Please report
security issues privately as described in [`SECURITY.md`](SECURITY.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your
option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.
