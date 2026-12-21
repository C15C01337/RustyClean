# Contributing to rustyclean

Thanks for helping. Bug reports, new detection rules and fixes are all welcome. Security problems go
through [`SECURITY.md`](SECURITY.md), not public issues.

## Development setup

You need Linux or Windows, and Rust 1.88 or newer (`rustup` installs it; the repository pins nothing else).

```sh
git clone https://github.com/C15C01337/RustyClean.git
cd RustyClean
cargo build
cargo test
```

Run it against a throwaway home instead of your own while you work:

```sh
cargo run -- --home /tmp/fakehome --tmp /tmp/faketmp --no-docker --dry-run
```

`--dry-run` makes every cleanup a simulation, in the UI and headless.

### Working on the Windows version from Linux

With mingw-w64 and `rustup target add x86_64-pc-windows-gnu`, everything compiles and lints on Linux:

```sh
cargo clippy --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo build --release --target x86_64-pc-windows-gnu
```

Under WSL, `cargo test --target x86_64-pc-windows-gnu --bin rustyclean` runs the unit tests on the real Windows. The
end-to-end tests need the path of the program as Windows sees it:

```sh
export RUSTYCLEAN_BIN=$(wslpath -w target/x86_64-pc-windows-gnu/debug/rustyclean.exe) WSLENV=RUSTYCLEAN_BIN
cargo test --target x86_64-pc-windows-gnu --test cli
```

## Before you open a pull request

CI runs exactly these, on Linux and Windows; run them locally first:

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Also check:

- [ ] New behaviour has a test. Anything that changes what gets deleted, or how, needs one.
- [ ] Tests never touch the real machine: build fixtures under `std::env::temp_dir()`, and end-to-end tests
      pass `--home`, `--tmp` and `--no-docker` (the `Fixture` helper in `tests/cli.rs` does this).
- [ ] No `unsafe` outside `src/os/windows` (the compiler refuses it), and a `SAFETY` comment on every block there.
      On Linux, `rustix` is already a dependency.
- [ ] System calls and `cfg(windows)` / `cfg(unix)` stay in `src/os` where possible, with both versions of a function.
- [ ] Nothing from your own machine (paths, user names, project names) is in code, fixtures, screenshots or
      the pull request text.
- [ ] If the UI changed, the screenshots are regenerated (below).
- [ ] `CHANGELOG.md` has a line under *Unreleased*.

## Code layout

```
src/
  main.rs          entry point and module map
  config.rs        command line, validated scan roots, chosen disks
  windirs.rs       special folders of Windows
  os/              everything that needs the operating system, behind one interface
    linux/           /proc, race-free deletion with rustix
    windows/         handles, directory listing, deletion, open files, disks, elevation
  model.rs         Rule, Candidate, Item, Safety, Action
  rules/           what is recognised
    catalog.rs       every rule: label, safety, why, how it comes back
    tmp.rs           classifying entries of temp directories
    home.rs          fixed locations under $HOME and ~/.cache
    project.rs       project markers and their build / dependency folders
    windows.rs       places in AppData and Windows, app caches, what a disk walk skips
  scan/            the scan phases and measuring
    windows.rs       app data and Windows' own leftovers
  inuse.rs         paths held by running processes
  planner.rs       safety downgrades, grouping, priority score
  clean/           executing a plan
    guard.rs         last-line path validation
    history.rs       the private history log
  docker.rs        docker CLI integration
  report.rs        headless scan / clean / rules
  fmtx.rs          formatting helpers
  ui/              terminal UI (app state, drawing, theme, screenshot renderer)
tests/cli.rs       end-to-end tests of the binary
```

[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) explains how the pieces fit together.

## Adding a detection rule

1. **Describe it** in `src/rules/catalog.rs`, in the section of its category:

   ```rust
   BAZEL_OUT: BuildArtifacts, Review, "Bazel output",
       "The bazel-out tree of a Bazel workspace: build outputs and the action cache.",
       "Rebuilt by the next `bazel build` (slowly for large workspaces).";
   ```

   The macro creates `rules::BAZEL_OUT` and adds it to `ALL_RULES`, so `rustyclean rules` lists it.
   Write *why* for someone deciding whether to delete it, and *how it comes back* in concrete terms
   ("re-downloaded by the next `npm install`").

2. **Match it** in the right file:
   - a fixed place under `$HOME`: add `t("relative/path", &RULE, "label")` to `HOME_TARGETS` in
     `home.rs`, or an entry to `CACHE_CHILDREN` for a folder in `~/.cache`;
   - a folder inside projects: add it to `project_child` in `project.rs`, gated on the marker file that
     proves what the project is (`target/` is Cargo output only next to a `Cargo.toml`); new markers go in
     `mk` and `marker_of`;
   - an entry of `/tmp` or `%TEMP%`: extend `classify_tmp` in `tmp.rs`;
   - a fixed place in the Windows profile: add `w(Local, "relative/path", &RULE, "label")` to `WINDOWS_TARGETS` in
     `windows.rs`. Put the evidence that it is safe (a vendor's page, best of all) in
     [`docs/WINDOWS.md`](docs/WINDOWS.md).

3. **Test it** next to the matcher: a positive case and the near-miss that must *not* match.

### Choosing a safety level

- **SAFE**: only if it is regenerated automatically and holds nothing the user made. When in doubt, pick
  REVIEW: a rule that is too cautious costs a click; one that is too eager costs someone's work.
- **REVIEW**: probably disposable, but it could hold something wanted, or it is slow to get back.
- **CAUTION**: history, models, volumes: expensive or impossible to get back.
- **LOCKED**: never deleted. Use it for things that look disposable but must not be touched.

The planner already downgrades items that are in use, foreign-owned or recently modified or read. Use
`Candidate::recent` and `Candidate::used_within` to set the windows that make sense for your rule.

## Screenshots and charts

The README screenshots are rendered from synthetic data in `src/ui/snapshot.rs`, never from a real
machine:

```sh
cargo test -- --ignored --exact ui::snapshot::render_readme_screenshots
```

The `windows*.svg` ones have to be rendered on Windows, with
`ui::snapshot::windows::render_windows_screenshots`. Under WSL, tell the test where to write, as Windows sees it:

```sh
export RUSTYCLEAN_SCREENSHOTS=$(wslpath -w docs/screenshots) WSLENV=RUSTYCLEAN_SCREENSHOTS
cargo test --target x86_64-pc-windows-gnu --bin rustyclean -- --ignored render_windows_screenshots
```

The charts are generated by a stdlib-only script whose numbers are inline; update them after running the
benchmarks or changing the catalog:

```sh
python3 -I scripts/charts.py
```

## Benchmarks

```sh
cargo build --release
python3 -I scripts/bench/scan.py target/release/rustyclean          # read-only; prints aggregates only
python3 -I scripts/bench/clean.py target/release/rustyclean /scratch  # works only in /scratch/rustyclean-bench
```

Report the machine, kernel and filesystem with any numbers.

## Releasing (maintainers)

1. Set `version` in `Cargo.toml`, run `cargo build` so `Cargo.lock` follows, and rename *Unreleased* in
   `CHANGELOG.md` to `## [x.y.z] - YYYY-MM-DD`.
2. Commit, push, and wait for CI to pass on `main`.
3. Tag and push the tag:

   ```sh
   git tag -a vX.Y.Z -m "rustyclean X.Y.Z"
   git push origin vX.Y.Z
   ```

The *Release* workflow tests and builds static Linux binaries for x86_64 and aarch64 and a self-contained Windows
`.exe` for x86_64, then publishes the GitHub
release with the CHANGELOG section as its notes. It refuses a tag that does not match `Cargo.toml`. A tag
with a hyphen (`v0.2.0-rc.1`) is published as a pre-release.

## Licence

By contributing, you agree that your contribution is dual-licensed under MIT and Apache-2.0, like the
rest of the project, with no additional terms or conditions.
