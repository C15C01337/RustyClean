//! README screenshots: the real UI, rendered with synthetic demo data to SVG.
//!
//! ```text
//! cargo test -- --ignored --exact ui::snapshot::render_readme_screenshots
//! ```
//!
//! writes `docs/screenshots/*.svg`. The Windows ones are rendered on Windows, by
//! `ui::snapshot::windows::render_windows_screenshots`. Every path and name below
//! is made up, so the images never show anything from the machine that renders
//! them.

use super::app::{App, Btn, CatSel, Mode};
use super::theme;
use crate::config::ScanConfig;
use crate::fmtx::{self, DAY};
use crate::inuse::InUse;
use crate::model::{Action, Candidate, Category, Disk, Item, Measure, Rule, Safety};
use crate::planner::{self, Ctx};
use crate::rules as r;
use crate::scan::{PHASE_DONE, PHASE_RUNNING, Progress, ScanHandle};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

const HOME: &str = "/home/dev";
const MB: f64 = 1024.0 * 1024.0;

// ── demo data ──────────────────────────────────────────────────────────────

fn cfg() -> ScanConfig {
    ScanConfig { docker: true, ..ScanConfig::for_test(Path::new(HOME), Path::new("/tmp")) }
}

fn cand(rule: &'static Rule, name: &str, path: &str, mb: f64, files: u64, age_days: f64) -> Candidate {
    let path = path.replace('~', HOME);
    let mut c = Candidate::new(rule, name, path);
    c.m = Measure {
        bytes: (mb * MB) as u64,
        files,
        newest: fmtx::now() - (age_days * DAY as f64) as i64,
        ..Default::default()
    };
    c.owner = Some(1000);
    c
}

/// `n` siblings sharing one group, sizes spread around `total_mb`.
fn group(rule: &'static Rule, name: &str, dir: &str, stem: &str, n: usize, total_mb: f64, age: f64) -> Vec<Candidate> {
    (0..n)
        .map(|i| {
            let share = total_mb * 2.0 * (n - i) as f64 / (n * (n + 1)) as f64;
            let path = format!("{dir}/{stem}{:08x}", 0x9e37_79b9u32.wrapping_mul(i as u32 + 1));
            cand(rule, name, &path, share, 3 + i as u64 * 7, age + i as f64 * 0.3).grouped(dir)
        })
        .collect()
}

fn docker(rule: &'static Rule, mb: f64, total: u64, active: u64, args: &[&str], what: &str) -> Candidate {
    let mut c = cand(rule, rule.label, "docker://demo", mb, total - active, 0.0);
    c.m.newest = 0;
    c.action = Action::Command { program: "docker".into(), args: args.iter().map(|s| s.to_string()).collect() };
    c.display = Some(format!("docker · {total} {what}, {active} in use"));
    c
}

fn note(mut c: Candidate, safety: Safety, why: &str) -> Candidate {
    c.downgrade(safety, why);
    c
}

fn demo_items() -> Vec<Item> {
    let inuse = InUse::default();
    let ctx = Ctx { now: fmtx::now(), uid: 1000, inuse: &inuse, home: Path::new(HOME) };
    let mut conda = cand(&r::CONDA_PKGS, "Conda packages · miniconda3", "~/miniconda3/pkgs", 3150.0, 48_211, 33.0);
    conda.action = Action::Command {
        program: format!("{HOME}/miniconda3/bin/conda"),
        args: vec!["clean".into(), "--all".into(), "--yes".into()],
    };
    let mut locked =
        cand(&r::NODE_MODULES, "node_modules · dashboard", "~/code/dashboard/node_modules", 860.0, 41_870, 1.0);
    locked.safety = Safety::Protected;
    locked.notes.push("in use by node (pid 48213)".into());
    let mut sockets = group(&r::SYSTEM_TMP, r::SYSTEM_TMP.label, "/tmp", ".X11-unix-", 6, 0.1, 0.5);
    for c in &mut sockets {
        c.notes.push("socket or pipe of a running program".into());
    }

    // Bun-compiled CLIs unpack `.<hash>-00000000.so` files on every launch.
    let mut libs = group(&r::NATIVE_LIBS, "Extracted native libraries", "/tmp", ".", 112, 2330.0, 3.0);
    for c in &mut libs {
        c.path.as_mut_os_string().push("-00000000.so");
    }

    let groups: Vec<Vec<Candidate>> = vec![
        libs,
        group(
            &r::CLAUDE_TMP,
            "Claude Code temp · ~/code/webapp",
            "/tmp/claude-1000/-home-dev-code-webapp",
            "s-",
            23,
            312.0,
            4.0,
        ),
        group(
            &r::BROWSER_PROFILE,
            "Headless browser profiles",
            "/tmp",
            "puppeteer_dev_chrome_profile-",
            41,
            870.0,
            9.0,
        ),
        group(&r::AI_TMP, "Codex temp files", "/tmp", "codex-", 8, 46.0, 6.0),
        group(&r::TMP_GENERATED, "test-run-*", "/tmp", "test-run-", 18, 120.0, 12.0),
        group(&r::PY_CACHES, "Python caches · ml-notebooks", "~/code/ml-notebooks", "__pycache__", 37, 48.0, 20.0),
        sockets,
        vec![cand(&r::AGENT_LOGS, "Claude Code debug logs", "~/.claude/debug", 180.0, 2_140, 2.0)],
        vec![cand(&r::AGENT_HISTORY, "Claude Code transcripts & memory", "~/.claude/projects", 420.0, 1_302, 0.1)],
        vec![cand(&r::AGENT_STATE, "Claude Code file checkpoints", "~/.claude/file-history", 260.0, 9_806, 1.0)],
        vec![cand(
            &r::EDITOR_SERVER_OLD,
            "Old Cursor server · 1a2b3c4d5e",
            "~/.cursor-server/bin/1a2b3c4d5e6f",
            590.0,
            6_115,
            25.0,
        )],
        vec![cand(&r::NPX_CACHE, "npx cache (MCP servers)", "~/.npm/_npx", 1310.0, 88_402, 12.0)],
        vec![cand(&r::NODE_MODULES, "node_modules · webapp", "~/code/webapp/node_modules", 1240.0, 61_233, 23.0)],
        vec![locked],
        vec![cand(&r::RUST_TARGET, "target · api-server", "~/code/api-server/target", 4800.0, 18_744, 41.0)],
        vec![cand(&r::JS_BUILD_CACHE, ".next · webapp", "~/code/webapp/.next", 380.0, 2_910, 23.0)],
        vec![note(
            cand(&r::PY_VENV, ".venv · ml-notebooks", "~/code/ml-notebooks/.venv", 2700.0, 39_120, 45.0),
            Safety::Review,
            "files were read 3 days ago: something still uses it",
        )],
        vec![cand(&r::NPM_CACHE, "npm download cache", "~/.npm/_cacache", 2100.0, 30_518, 30.0)],
        vec![cand(&r::UV_CACHE, "uv cache", "~/.cache/uv", 1600.0, 52_007, 15.0)],
        vec![cand(&r::GO_BUILD_CACHE, "Go build cache", "~/.cache/go-build", 980.0, 12_331, 18.0)],
        vec![cand(&r::CARGO_CACHE, "Cargo extracted crate sources", "~/.cargo/registry/src", 1400.0, 71_420, 41.0)],
        vec![cand(&r::BROWSER_BINARIES, "Playwright browsers", "~/.cache/ms-playwright", 1100.0, 1_884, 70.0)],
        vec![cand(&r::ML_MODELS, "Hugging Face models & datasets", "~/.cache/huggingface", 14_200.0, 412, 60.0)],
        vec![note(
            cand(&r::TMP_STALE, "export-2026-10.tar", "/tmp/export-2026-10.tar", 640.0, 1, 48.0),
            Safety::Review,
            "large and unrecognised: take a look before deleting",
        )],
        vec![cand(&r::TRASH, "Trash", "~/.local/share/Trash", 640.0, 905, 80.0)],
        vec![cand(&r::GFX_CACHE, "Mesa shader cache", "~/.cache/mesa_shader_cache", 210.0, 3_008, 5.0)],
        vec![conda],
        vec![docker(&r::DOCKER_BUILD, 6400.0, 214, 0, &["builder", "prune", "-af"], "cache records")],
        vec![docker(&r::DOCKER_IMAGES, 3900.0, 31, 6, &["image", "prune", "-af"], "images")],
        vec![docker(&r::DOCKER_VOLUMES, 1100.0, 9, 4, &["volume", "prune", "-af"], "volumes")],
    ];
    groups.into_iter().enumerate().map(|(i, g)| planner::build(i + 1, g, &ctx)).collect()
}

fn demo_app(items: Vec<Item>) -> App {
    let mut app = App::new(cfg(), false);
    app.items = items;
    app.scan_secs = Some(0.38);
    app.scan_files = 410_555;
    app.scan_dirs = 57_902;
    app.dirty = true;
    app
}

fn select_safe(app: &mut App) {
    app.rebuild_view();
    app.press(Btn::SelectSafe);
    app.toast = None;
}

fn put_cursor_on(app: &mut App, name: &str) {
    app.rebuild_view();
    app.touched = true;
    app.cursor = app.view.iter().position(|&i| app.items[i].name.starts_with(name)).expect("demo item present");
}

// ── buffer → SVG ───────────────────────────────────────────────────────────

const CW: f32 = 9.0; // cell width (px)
const LH: f32 = 19.0; // line height (px)
const PAD: f32 = 14.0;
const BAR_H: f32 = 34.0;

fn hex(c: Color, fallback: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Reset => hex(fallback, Color::Black),
        Color::Black => "#000000".into(),
        Color::White => "#ffffff".into(),
        Color::Gray => "#a9b1d6".into(),
        Color::DarkGray => "#4a5175".into(),
        _ => hex(fallback, Color::Black),
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Glyphs drawn as vector shapes: crisp at any zoom and independent of fonts.
fn shape(sym: &str, x: f32, y: f32, fill: &str) -> Option<String> {
    let (cx, cy, r) = (x + CW / 2.0, y + LH / 2.0, 4.5_f32);
    let rect = |x: f32, y: f32, w: f32, h: f32| {
        format!(r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" fill="{fill}"/>"#)
    };
    let path = |d: String, w: f32| format!(r#"<path d="{d}" stroke="{fill}" stroke-width="{w}" fill="none"/>"#);
    Some(match sym {
        "█" => rect(x, y, CW + 0.4, LH + 0.4),
        "▄" => rect(x, y + LH / 2.0, CW + 0.4, LH / 2.0 + 0.4),
        "▀" => rect(x, y, CW + 0.4, LH / 2.0),
        "▌" => rect(x, y, CW / 2.0, LH + 0.4),
        "▏" => rect(x, y + 2.0, 1.6, LH - 4.0),
        "▮" => rect(x + 2.0, y + 4.0, CW - 4.0, LH - 8.0),
        "▯" => format!(
            r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" stroke="{fill}" stroke-width="1" fill="none"/>"#,
            x + 2.5,
            y + 4.5,
            CW - 5.0,
            LH - 9.0
        ),
        "─" => path(format!("M{x:.1} {cy:.1}H{:.1}", x + CW), 1.2),
        "│" => path(format!("M{cx:.1} {y:.1}V{:.1}", y + LH), 1.2),
        "┃" => path(format!("M{cx:.1} {y:.1}V{:.1}", y + LH), 3.0),
        "╭" => path(
            format!("M{cx:.1} {:.1}V{:.1}Q{cx:.1} {cy:.1} {:.1} {cy:.1}H{:.1}", y + LH, cy + r, cx + r, x + CW),
            1.2,
        ),
        "╮" => {
            path(format!("M{x:.1} {cy:.1}H{:.1}Q{cx:.1} {cy:.1} {cx:.1} {:.1}V{:.1}", cx - r, cy + r, y + LH), 1.2)
        }
        "╰" => {
            path(format!("M{cx:.1} {y:.1}V{:.1}Q{cx:.1} {cy:.1} {:.1} {cy:.1}H{:.1}", cy - r, cx + r, x + CW), 1.2)
        }
        "╯" => path(format!("M{x:.1} {cy:.1}H{:.1}Q{cx:.1} {cy:.1} {cx:.1} {:.1}V{y:.1}", cx - r, cy - r), 1.2),
        _ => return None,
    })
}

/// Render a terminal buffer as an SVG "window".
fn to_svg(buf: &Buffer, title: &str) -> String {
    let (cols, rows) = (buf.area.width, buf.area.height);
    let (w, h) = (f32::from(cols) * CW + 2.0 * PAD, f32::from(rows) * LH + 2.0 * PAD + BAR_H);
    let bg = hex(theme::BG, theme::BG);
    let mut s = String::new();
    let _ = write!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.0} {h:.0}" role="img" aria-label="{title}">
<style>text{{font-family:'JetBrains Mono','Cascadia Mono','DejaVu Sans Mono',Menlo,Consolas,monospace;font-size:15px}}.b{{font-weight:700}}</style>
<rect width="{w:.0}" height="{h:.0}" rx="10" fill="{bg}"/>
<rect width="{w:.0}" height="{BAR_H}" rx="10" fill="#1f2335"/><rect y="{:.0}" width="{w:.0}" height="10" fill="#1f2335"/>
<circle cx="20" cy="17" r="6" fill="#ff5f57"/><circle cx="40" cy="17" r="6" fill="#febc2e"/><circle cx="60" cy="17" r="6" fill="#28c840"/>
<text x="{:.0}" y="22" fill="#8189b3" text-anchor="middle">{}</text>
"##,
        BAR_H - 10.0,
        w / 2.0,
        esc(title)
    );
    let (ox, oy) = (PAD, PAD + BAR_H);
    for y in 0..rows {
        let top = oy + f32::from(y) * LH;
        // Background runs.
        let mut x = 0;
        while x < cols {
            let bg_c = colors(&buf[(x, y)]).1;
            let start = x;
            while x < cols && colors(&buf[(x, y)]).1 == bg_c {
                x += 1;
            }
            let fill = hex(bg_c, theme::BG);
            if fill != bg {
                let _ = writeln!(
                    s,
                    r#"<rect x="{:.1}" y="{top:.1}" width="{:.1}" height="{:.1}" fill="{fill}"/>"#,
                    ox + f32::from(start) * CW,
                    f32::from(x - start) * CW + 0.4,
                    LH + 0.4
                );
            }
        }
        // Glyphs: shapes first, then text runs of one style with per-glyph x.
        let mut run: Option<(String, bool, Vec<f32>, String)> = None;
        let flush = |s: &mut String, run: &mut Option<(String, bool, Vec<f32>, String)>| {
            if let Some((fill, bold, xs, text)) = run.take() {
                let xs: Vec<String> = xs.iter().map(|x| format!("{x:.1}")).collect();
                let class = if bold { r#" class="b""# } else { "" };
                let _ = writeln!(
                    s,
                    r#"<text x="{}" y="{:.1}" fill="{fill}"{class}>{}</text>"#,
                    xs.join(" "),
                    top + 14.0,
                    esc(&text)
                );
            }
        };
        for x in 0..cols {
            let cell = &buf[(x, y)];
            let sym = cell.symbol();
            let (fg_c, _) = colors(cell);
            let fill = hex(fg_c, theme::FG);
            let px = ox + f32::from(x) * CW;
            if sym.trim().is_empty() {
                continue;
            }
            if let Some(sh) = shape(sym, px, top, &fill) {
                s.push_str(&sh);
                s.push('\n');
                continue;
            }
            let bold = cell.modifier.contains(Modifier::BOLD);
            let simple = sym.chars().count() == 1 && sym.width() == 1 && sym.chars().all(|c| (c as u32) < 0x10000);
            let same = run.as_ref().is_some_and(|(f, b, _, _)| *f == fill && *b == bold);
            if !simple || !same {
                flush(&mut s, &mut run);
            }
            match &mut run {
                Some((_, _, xs, text)) if simple => {
                    xs.push(px);
                    text.push_str(sym);
                }
                _ => {
                    run = Some((fill, bold, vec![px], sym.to_string()));
                    if !simple {
                        flush(&mut s, &mut run);
                    }
                }
            }
        }
        flush(&mut s, &mut run);
    }
    s.push_str("</svg>\n");
    s
}

fn colors(cell: &ratatui::buffer::Cell) -> (Color, Color) {
    if cell.modifier.contains(Modifier::REVERSED) { (cell.bg, cell.fg) } else { (cell.fg, cell.bg) }
}

fn render(app: &mut App, cols: u16, rows: u16) -> Buffer {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| super::draw::draw(f, app)).unwrap();
    term.backend().buffer().clone()
}

fn save(name: &str, title: &str, buf: &Buffer) {
    // Set when the tests run on another machine than the one that built them.
    let dir = std::env::var_os("RUSTYCLEAN_SCREENSHOTS")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/screenshots"), Into::into);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{name}.svg")), to_svg(buf, title)).unwrap();
}

/// The disk picker, as Windows shows it before the first scan.
fn picker() -> App {
    let disk = |root: &str, label: &str, fs: &str, total: u64, free: u64| Disk {
        root: root.into(),
        label: label.into(),
        fs: fs.into(),
        total: total << 30,
        free: free << 30,
        removable: fs == "exFAT",
        system: root == "C:\\",
    };
    let mut app = demo_app(Vec::new());
    app.scan_secs = None;
    app.disks = vec![
        disk("C:\\", "Windows", "NTFS", 475, 21),
        disk("D:\\", "Projects", "NTFS", 931, 402),
        disk("E:\\", "Backup stick", "exFAT", 119, 87),
    ];
    app.mode = Mode::Disks;
    app
}

// ── screenshots ────────────────────────────────────────────────────────────

#[test]
fn demo_screens_render() {
    // Not ignored: keeps the demo data and the SVG writer compiling and working.
    let mut app = demo_app(demo_items());
    select_safe(&mut app);
    let svg = to_svg(&render(&mut app, 124, 38), "test");
    assert!(svg.starts_with("<svg") && svg.contains("rustyclean") && svg.trim_end().ends_with("</svg>"));
    let disks = to_svg(&render(&mut picker(), 124, 34), "test");
    // Spaces are not drawn, so they are not in the text either.
    assert!(disks.contains("Projects") && disks.contains("Chooseadisk"));
    assert_eq!(svg.matches("/home/").count(), svg.matches(HOME).count(), "only demo paths appear");
}

#[test]
#[ignore = "writes docs/screenshots; run explicitly"]
fn render_readme_screenshots() {
    const COLS: u16 = 124;
    const ROWS: u16 = 38;

    // Main view: everything SAFE selected, cursor on an AI-agent leftover.
    let mut app = demo_app(demo_items());
    select_safe(&mut app);
    put_cursor_on(&mut app, "Extracted native libraries");
    save("main", "rustyclean — all items", &render(&mut app, COLS, ROWS));

    // Category view: AI agents, cursor on an item that needs review.
    let mut app = demo_app(demo_items());
    app.cat = CatSel::Cat(Category::AiAgents);
    app.dirty = true;
    select_safe(&mut app);
    put_cursor_on(&mut app, "Claude Code transcripts");
    save("ai-agents", "rustyclean — AI Agents", &render(&mut app, COLS, ROWS));

    // Cleanup plan: SAFE picks plus one REVIEW and one CAUTION item.
    let mut app = demo_app(demo_items());
    select_safe(&mut app);
    for it in app.items.iter_mut().filter(|it| it.name.starts_with(".venv") || it.name.starts_with("Unused Docker v")) {
        it.checked = true;
    }
    app.mode = Mode::Plan { armed: false };
    save("plan", "rustyclean — cleanup plan", &render(&mut app, COLS, ROWS));

    // Mid-scan: results stream in while the project walk and docker are running.
    let mut items = demo_items();
    items.retain(|it| it.category() != Category::Docker && it.category() != Category::NodeModules);
    items.truncate(14);
    let mut app = demo_app(items);
    app.scan_secs = None;
    app.scan_files = 268_114;
    app.scan_dirs = 31_207;
    let progress = Arc::new(Progress::default());
    for (slot, state) in progress.phase.iter().zip([PHASE_DONE, PHASE_DONE, PHASE_RUNNING, PHASE_RUNNING]) {
        slot.store(state, Relaxed);
    }
    let (_tx, rx) = std::sync::mpsc::channel();
    let started = Instant::now().checked_sub(Duration::from_millis(240)).unwrap_or_else(Instant::now);
    app.scan = Some(ScanHandle { rx, progress, started });
    save("scanning", "rustyclean — scanning", &render(&mut app, COLS, ROWS));
}

/// What the same screens show on Windows.
#[cfg(windows)]
mod windows {
    use super::*;

    const HOME: &str = r"C:\Users\dev";

    fn cand(rule: &'static Rule, name: &str, path: &str, mb: f64, files: u64, age_days: f64) -> Candidate {
        super::cand(rule, name, &path.replace('~', HOME), mb, files, age_days)
    }

    /// `n` entries of one place, as one item.
    fn group(
        rule: &'static Rule,
        name: &str,
        dir: &str,
        names: &[&str],
        n: usize,
        mb: f64,
        age: f64,
    ) -> Vec<Candidate> {
        (0..n)
            .map(|i| {
                let share = mb * 2.0 * (n - i) as f64 / (n * (n + 1)) as f64;
                let part =
                    names[i % names.len()].replace("{}", &format!("{:08x}", 0x9e37_79b9u32.wrapping_mul(i as u32 + 1)));
                cand(rule, name, &format!(r"{dir}\{part}"), share, 40 + i as u64 * 9, age).grouped(dir)
            })
            .collect()
    }

    fn locked(mut c: Candidate, why: &str) -> Vec<Candidate> {
        c.lock(why);
        vec![c]
    }

    fn demo_items() -> Vec<Item> {
        const NEEDS_ADMIN: &str = "needs administrator rights: run rustyclean as administrator to clean it";
        let inuse = InUse::default();
        let ctx = Ctx { now: fmtx::now(), uid: 0, inuse: &inuse, home: Path::new(HOME) };
        let caches =
            [r"Default\Cache", r"Default\Code Cache", r"Profile 1\Cache", r"Profile 1\Code Cache", "ShaderCache"];
        let one = |rule, name, path, mb, files, age| vec![cand(rule, name, path, mb, files, age)];
        let groups: Vec<Vec<Candidate>> = vec![
            group(
                &r::BROWSER_CACHE,
                "Chrome cache",
                r"~\AppData\Local\Google\Chrome\User Data",
                &caches,
                5,
                4120.0,
                2.0,
            ),
            group(&r::BROWSER_CACHE, "Edge cache", r"~\AppData\Local\Microsoft\Edge\User Data", &caches, 5, 910.0, 9.0),
            group(
                &r::NATIVE_LIBS,
                "Extracted native libraries",
                r"~\AppData\Local\Temp",
                &[".{}-00000000.node"],
                347,
                2430.0,
                4.0,
            ),
            group(
                &r::GFX_CACHE,
                "NVIDIA DirectX shader cache",
                r"~\AppData\Local\NVIDIA\DXCache",
                &["{}.nvph"],
                120,
                2210.0,
                1.0,
            ),
            group(
                &r::CRASH_REPORTS,
                "Program crash dumps",
                r"~\AppData\Local\CrashDumps",
                &["app.exe.{}.dmp"],
                9,
                312.0,
                30.0,
            ),
            group(
                &r::PY_CACHES,
                "Python caches · ml-notebooks",
                r"D:\code\ml-notebooks",
                &[r"src\{}\__pycache__"],
                37,
                48.0,
                20.0,
            ),
            group(
                &r::INSTALLER_TEMP,
                "NSIS installer leftovers",
                r"~\AppData\Local\Temp",
                &["ns{}.tmp"],
                6,
                210.0,
                40.0,
            ),
            one(&r::NODE_MODULES, "node_modules · webapp", r"D:\code\webapp\node_modules", 1240.0, 61_233, 23.0),
            one(&r::RUST_TARGET, "target · api-server", r"D:\code\api-server\target", 4800.0, 18_744, 41.0),
            one(&r::JVM_CACHE, "Gradle caches", r"~\.gradle\caches", 3350.0, 30_852, 120.0),
            one(&r::NPM_CACHE, "npm download cache", r"~\AppData\Local\npm-cache\_cacache", 1890.0, 24_110, 12.0),
            one(&r::UV_CACHE, "uv cache", r"~\AppData\Local\uv\cache", 1130.0, 22_640, 18.0),
            one(&r::APP_UPDATER, "notes-updater", r"~\AppData\Local\notes-updater", 420.0, 6, 75.0),
            one(&r::DOTNET_OBJ, "obj · Shop.Api", r"D:\code\Shop\Shop.Api\obj", 260.0, 1_240, 33.0),
            one(&r::NUGET_PACKAGES, "NuGet packages", r"~\.nuget\packages", 2760.0, 48_300, 26.0),
            one(&r::BROWSER_BINARIES, "Playwright browsers", r"~\AppData\Local\ms-playwright", 1010.0, 1_410, 64.0),
            one(&r::AGENT_HISTORY, "Claude Code transcripts & memory", r"~\.claude\projects", 420.0, 1_302, 0.1),
            one(&r::TRASH, "Recycle Bin D:", r"D:\$Recycle.Bin", 640.0, 905, 80.0),
            one(&r::DRIVER_SETUP, "NVIDIA driver installers", r"C:\NVIDIA\DisplayDriver\560.10", 890.0, 1_015, 210.0),
            locked(
                cand(&r::WEB_APP_CACHE, "Chatty web cache", r"~\AppData\Roaming\Chatty\Cache", 730.0, 5_120, 0.0),
                "in use by Chatty.exe (pid 21480)",
            ),
            locked(
                cand(
                    &r::VIRTUAL_DISK,
                    "WSL virtual disk · Ubuntu",
                    r"~\AppData\Local\wsl\Ubuntu\ext4.vhdx",
                    87_500.0,
                    1,
                    0.0,
                ),
                r::VIRTUAL_DISK_HINT,
            ),
            locked(cand(&r::HIBERNATION, "Hibernation file", r"C:\hiberfil.sys", 6500.0, 1, 0.5), r::ADVICE[0].3),
            locked(
                cand(
                    &r::WIN_UPDATE,
                    "Windows Update downloads",
                    r"C:\Windows\SoftwareDistribution\Download",
                    1980.0,
                    310,
                    16.0,
                ),
                NEEDS_ADMIN,
            ),
            locked(cand(&r::WIN_LOGS, "Archived servicing logs", r"C:\Windows\Logs\CBS", 145.0, 7, 28.0), NEEDS_ADMIN),
        ];
        groups.into_iter().enumerate().map(|(i, g)| planner::build(i + 1, g, &ctx)).collect()
    }

    fn app() -> App {
        let disks = picker().disks;
        let mut cfg = ScanConfig::for_test(Path::new(HOME), &Path::new(HOME).join("AppData"));
        cfg.disks = disks.iter().take(2).map(|d| d.root.clone()).collect();
        let mut app = demo_app(demo_items());
        app.cfg = Arc::new(cfg);
        app.disks = disks;
        (app.scan_secs, app.scan_files, app.scan_dirs) = (Some(1.96), 366_076, 3_944);
        app
    }

    #[test]
    fn demo_screens_render_on_windows() {
        let mut app = app();
        select_safe(&mut app);
        let svg = to_svg(&render(&mut app, 124, 38), "test");
        assert!(svg.contains("Chromecache") && !svg.contains("/home/"));
        assert_eq!(svg.matches(r"C:\Users").count(), svg.matches(HOME).count(), "only demo paths appear");
    }

    #[test]
    #[ignore = "writes docs/screenshots; run explicitly"]
    fn render_windows_screenshots() {
        const COLS: u16 = 124;
        const ROWS: u16 = 38;
        save("windows-disks", "RustyClean — choose a disk", &render(&mut picker(), COLS, 34));

        let mut main = app();
        select_safe(&mut main);
        put_cursor_on(&mut main, "Chrome cache");
        save("windows", "RustyClean — C: and D:", &render(&mut main, COLS, ROWS));

        let mut system = app();
        system.cat = CatSel::Cat(Category::System);
        system.dirty = true;
        select_safe(&mut system);
        put_cursor_on(&mut system, "WSL virtual disk");
        save("windows-system", "RustyClean — Windows System", &render(&mut system, COLS, ROWS));
    }
}
