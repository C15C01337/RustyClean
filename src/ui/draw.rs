//! Rendering. Every clickable thing registers its rectangle in `app.hits` as it
//! is drawn, so mouse hit-testing always matches what is on screen.

use super::app::{App, Btn, CatSel, Hit, Mode, SortKey, Tally, Totals};
use super::theme::{self, *};
use crate::clean::Summary;
use crate::fmtx;
use crate::model::{Action, Category, Disk, Item, Safety};
use crate::os;
use crate::planner;
use crate::scan::{PHASE_DONE, PHASE_PENDING, PHASE_RUNNING, PHASE_SKIPPED, PHASES};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Clear, Gauge, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap,
};
use std::cmp::Reverse;
use std::sync::atomic::Ordering::Relaxed;

const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const LABEL_W: usize = 12;

fn st(fg: Color) -> Style {
    Style::new().fg(fg)
}

fn bold(fg: Color) -> Style {
    Style::new().fg(fg).add_modifier(Modifier::BOLD)
}

fn spinner(app: &App) -> &'static str {
    SPIN[(app.tick as usize / 2) % SPIN.len()]
}

fn panel(title: String, focus: bool) -> Block<'static> {
    let edge = if focus { blend(ACCENT, BG, 0.55) } else { PANEL_EDGE };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(st(edge))
        .title(Span::styled(format!(" {title} "), bold(if focus { ACCENT } else { DIM })))
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(2));
    let h = h.min(area.height.saturating_sub(2));
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

fn chip(text: &str, color: Color) -> Span<'static> {
    Span::styled(format!(" {text} "), Style::new().fg(ON_COLOR).bg(color).add_modifier(Modifier::BOLD))
}

fn safety_chip(s: Safety) -> Span<'static> {
    let fg = if s == Safety::Protected { BRIGHT } else { ON_COLOR };
    Span::styled(format!(" {} ", s.label()), Style::new().fg(fg).bg(theme::safety(s)).add_modifier(Modifier::BOLD))
}

// ── buttons ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Normal,
    Primary,
    Danger,
    Toggle(bool),
    Disabled,
}

fn colors(kind: Kind, hov: bool) -> (Color, Color) {
    match kind {
        Kind::Normal => (if hov { BRIGHT } else { FG }, if hov { BTN_HOVER } else { BTN }),
        Kind::Primary => (ON_COLOR, if hov { ACCENT_HI } else { ACCENT }),
        Kind::Danger => (ON_COLOR, if hov { blend(CAUTION, BRIGHT, 0.7) } else { CAUTION }),
        Kind::Toggle(true) => (ON_COLOR, if hov { blend(PURPLE, BRIGHT, 0.7) } else { PURPLE }),
        Kind::Toggle(false) => (if hov { BRIGHT } else { FG }, if hov { BTN_HOVER } else { BTN }),
        Kind::Disabled => (FAINT, BAR),
    }
}

/// One-line button; returns the x after it (unchanged if it did not fit).
#[allow(clippy::too_many_arguments)] // a draw primitive: position, bounds, content, behaviour
fn button(f: &mut Frame, app: &mut App, x: u16, y: u16, limit: u16, label: &str, hit: Hit, kind: Kind) -> u16 {
    let text = format!(" {label} ");
    let w = fmtx::width(&text) as u16;
    if x + w > limit {
        return x;
    }
    let r = Rect::new(x, y, w, 1);
    let hov = kind != Kind::Disabled && app.hovered(r);
    let (fg, bg) = colors(kind, hov);
    let mut style = Style::new().fg(fg).bg(bg);
    if hov || matches!(kind, Kind::Primary | Kind::Danger | Kind::Toggle(true)) {
        style = style.add_modifier(Modifier::BOLD);
    }
    f.buffer_mut().set_string(x, y, &text, style);
    if kind != Kind::Disabled {
        app.hits.push((r, hit));
    }
    x + w + 1
}

/// Three-row "fat" button for dialogs.
fn big_button(f: &mut Frame, app: &mut App, r: Rect, label: &str, hit: Hit, kind: Kind, panel_bg: Color) {
    let hov = kind != Kind::Disabled && app.hovered(r);
    let (fg, bg) = colors(kind, hov);
    let buf = f.buffer_mut();
    let w = r.width as usize;
    buf.set_string(r.x, r.y, "▄".repeat(w), Style::new().fg(bg).bg(panel_bg));
    let text = fmtx::pad_right(&format!("{:^w$}", label, w = w), w);
    buf.set_string(r.x, r.y + 1, text, Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD));
    buf.set_string(r.x, r.y + 2, "▀".repeat(w), Style::new().fg(bg).bg(panel_bg));
    if kind != Kind::Disabled {
        app.hits.push((r, hit));
    }
}

// ── frame ──────────────────────────────────────────────────────────────────

pub fn draw(f: &mut Frame, app: &mut App) {
    app.tick = app.tick.wrapping_add(1);
    app.now = fmtx::now();
    app.rebuild_view();
    app.hits.clear();

    let area = f.area();
    f.buffer_mut().set_style(area, Style::new().bg(BG).fg(FG));
    if area.width < 72 || area.height < 18 {
        let msg = format!("rustyclean needs at least 72×18 (now {}×{})", area.width, area.height);
        f.render_widget(
            Paragraph::new(msg).style(st(REVIEW)).alignment(Alignment::Center),
            centered(area, area.width, 1),
        );
        return;
    }

    let totals = app.totals();
    let show_cards = area.height >= 30;
    let detail_h = if area.height >= 40 { 9 } else { 8 };
    let mut cons = vec![Constraint::Length(1)];
    if show_cards {
        cons.push(Constraint::Length(4));
    }
    cons.extend([Constraint::Length(1), Constraint::Min(6), Constraint::Length(detail_h), Constraint::Length(1)]);
    let rows = Layout::vertical(cons).split(area);
    let mut i = 0;
    let mut next = || {
        i += 1;
        rows[i - 1]
    };

    draw_header(f, app, next());
    if show_cards {
        draw_cards(f, app, next(), &totals);
    }
    draw_toolbar(f, app, next());
    let main = next();
    let side_w = if main.width >= 120 { 32 } else { 28 };
    let cols = Layout::horizontal([Constraint::Length(side_w), Constraint::Min(40)]).split(main);
    draw_sidebar(f, app, cols[0]);
    draw_list(f, app, cols[1]);
    draw_details(f, app, next());
    draw_footer(f, app, next(), &totals);

    app.modal_hits_from = app.hits.len();
    match &app.mode {
        Mode::Normal => {}
        Mode::Plan { armed } => {
            let armed = *armed;
            draw_plan(f, app, area, armed);
        }
        Mode::Cleaning => draw_cleaning(f, app, area),
        Mode::Result(s) => {
            let s = s.clone();
            draw_result(f, app, area, &s);
        }
        Mode::Help => draw_help(f, app, area),
        Mode::Disks => draw_disks(f, app, area),
    }
    draw_toast(f, app, area);
}

// ── header & cards ─────────────────────────────────────────────────────────

fn draw_header(f: &mut Frame, app: &App, r: Rect) {
    let buf = f.buffer_mut();
    buf.set_style(r, Style::new().bg(BAR));
    let (x, _) = buf.set_stringn(
        r.x + 1,
        r.y,
        " ◆ rustyclean ",
        20,
        Style::new().fg(ON_COLOR).bg(ACCENT).add_modifier(Modifier::BOLD),
    );
    let tagline = if app.dry_run { " DRY-RUN " } else { "" };
    let (x, _) =
        buf.set_stringn(x + 1, r.y, tagline, 12, Style::new().fg(ON_COLOR).bg(PURPLE).add_modifier(Modifier::BOLD));

    let (x, _) = match disk_status(app) {
        Some((text, color)) => buf.set_stringn(x, r.y, text, 30, bold(color).bg(BAR)),
        None => (x, 0),
    };

    // The status is right-aligned; the subtitle only gets the room left between.
    let status = header_status(app);
    let w = status.width() as u16;
    let status_x = r.right().saturating_sub(w + 1);
    let fits = w > 0 && status_x > x + 1;
    let room = usize::from(if fits { status_x.saturating_sub(2) } else { r.right() }.saturating_sub(x + 1));
    if room >= 12 {
        let subtitle = fmtx::trunc_right("dev & AI-agent disk cleaner", room);
        buf.set_stringn(x + 1, r.y, subtitle, room, Style::new().fg(DIM).bg(BAR));
    }
    if fits {
        buf.set_line(status_x, r.y, &status, w);
    }
}

/// Which disks are shown, and how full they are: ` C: 12.0 GB · D: 402 GB free `.
fn disk_status(app: &App) -> Option<(String, Color)> {
    if app.cfg.disks.is_empty() || app.disks.is_empty() || matches!(app.mode, Mode::Disks) {
        return None;
    }
    let chosen: Vec<&Disk> = app.disks.iter().filter(|d| app.cfg.disks.contains(&d.root)).collect();
    // A sum would hide that one of them is nearly full, but only a few fit.
    let free = match chosen.len() {
        0 => return None,
        1..=3 => chosen.iter().map(|d| format!("{} {}", d.name(), fmtx::bytes(d.free))).collect::<Vec<_>>().join(" · "),
        n => format!("{n} disks {}", fmtx::bytes(chosen.iter().map(|d| d.free).sum())),
    };
    let color = if chosen.iter().any(|d| nearly_full(d)) { REVIEW } else { SAFE };
    Some((format!(" {free} free "), color))
}

fn nearly_full(d: &Disk) -> bool {
    d.free < d.total / 10
}

/// Scan phases and counters while scanning, the totals once it is done.
fn header_status(app: &App) -> Line<'static> {
    let mut spans: Vec<Span> = Vec::new();
    if let Some(h) = &app.scan {
        spans.push(Span::styled(format!("{} scanning ", spinner(app)), bold(ACCENT)));
        for (i, name) in PHASES.iter().enumerate() {
            let (sym, color) = match h.progress.phase(i) {
                PHASE_DONE => ("✓", SAFE),
                PHASE_RUNNING => (spinner(app), ACCENT),
                PHASE_SKIPPED => ("–", FAINT),
                PHASE_PENDING => ("·", FAINT),
                _ => ("?", FAINT),
            };
            spans.push(Span::styled(format!(" {name}"), st(DIM)));
            spans.push(Span::styled(sym.to_string(), st(color)));
        }
        spans.push(Span::styled(
            format!(
                "  {} files · {} dirs · {:.1}s ",
                fmtx::count(app.scan_files),
                fmtx::count(app.scan_dirs),
                h.started.elapsed().as_secs_f64()
            ),
            st(DIM),
        ));
    } else if let Some(secs) = app.scan_secs {
        spans.push(Span::styled("✓ ", bold(SAFE)));
        spans.push(Span::styled(
            format!(
                "scanned {} files + {} dirs in {:.2}s ",
                fmtx::count(app.scan_files),
                fmtx::count(app.scan_dirs),
                secs
            ),
            st(DIM),
        ));
    }
    Line::from(spans)
}

fn draw_cards(f: &mut Frame, app: &mut App, r: Rect, t: &Totals) {
    let cols = Layout::horizontal([Constraint::Ratio(1, 4); 4]).spacing(1).split(r);
    let hint_safe = if t.safe.count > 0 { "regenerable · press a to select" } else { "nothing yet" };
    card(f, app, cols[0], "◉ Safe to clean", t.safe, SAFE, hint_safe, None);
    card(f, app, cols[1], "◐ Needs review", t.review, REVIEW, "probably fine · check first", None);
    card(f, app, cols[2], "▲ Caution", t.caution, CAUTION, "costly or impossible to restore", None);
    let hint_sel = if t.selected.count > 0 { "click to review the plan ▶" } else { "nothing selected" };
    card(f, app, cols[3], "✓ Selected", t.selected, ACCENT, hint_sel, Some(Hit::Btn(Btn::Plan)));
}

#[allow(clippy::too_many_arguments)]
fn card(f: &mut Frame, app: &mut App, r: Rect, title: &str, t: Tally, color: Color, hint: &str, hit: Option<Hit>) {
    let hov = hit.is_some() && app.hovered(r) && t.count > 0;
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(st(if hov { color } else { blend(color, BG, 0.4) }))
        .title(Span::styled(format!(" {title} "), bold(color)));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let line1 = Line::from(vec![
        Span::styled(fmtx::bytes(t.bytes), bold(if t.count > 0 { BRIGHT } else { DIM })),
        Span::styled(format!("  {} item{}", fmtx::count(t.count as u64), if t.count == 1 { "" } else { "s" }), st(DIM)),
    ]);
    let buf = f.buffer_mut();
    buf.set_line(inner.x + 1, inner.y, &line1, inner.width.saturating_sub(1));
    buf.set_stringn(
        inner.x + 1,
        inner.y + 1,
        hint,
        inner.width.saturating_sub(1) as usize,
        st(if hov { color } else { FAINT }),
    );
    if let (Some(h), true) = (hit, t.count > 0) {
        app.hits.push((r, h));
    }
}

// ── toolbar ────────────────────────────────────────────────────────────────

fn draw_toolbar(f: &mut Frame, app: &mut App, r: Rect) {
    let (y, limit) = (r.y, r.right());
    let dry = format!("◐ Dry-run {}", if app.dry_run { "ON" } else { "OFF" });
    let dry_w = fmtx::width(&dry) as u16 + 2;
    let left_limit = limit.saturating_sub(dry_w + 2);

    let mut x = r.x + 1;
    x = button(f, app, x, y, left_limit, "★ Select safe a", Hit::Btn(Btn::SelectSafe), Kind::Normal);
    x = button(f, app, x, y, left_limit, "✚ Select view A", Hit::Btn(Btn::SelectView), Kind::Normal);
    x = button(f, app, x, y, left_limit, "✕ Clear c", Hit::Btn(Btn::Clear), Kind::Normal);
    let sort = format!("⇅ {} {} s", app.sort.label(), if app.desc { "▼" } else { "▲" });
    x = button(f, app, x, y, left_limit, &sort, Hit::Btn(Btn::Sort), Kind::Normal);

    // Filter box.
    let room = left_limit.saturating_sub(x + 1);
    if room >= 14 {
        let w = room.min(34);
        let rect = Rect::new(x, y, w, 1);
        let hov = app.hovered(rect);
        let (text, style) = if app.editing {
            let caret = if app.tick % 12 < 6 { "▏" } else { " " };
            (format!(" ⌕ {}{caret}", app.filter), Style::new().fg(BRIGHT).bg(SEL))
        } else if app.filter.is_empty() {
            (
                " ⌕ Filter… /".to_string(),
                Style::new().fg(if hov { FG } else { DIM }).bg(if hov { BTN_HOVER } else { HOVER }),
            )
        } else {
            (format!(" ⌕ {}  esc ✕", app.filter), Style::new().fg(ACCENT).bg(HOVER))
        };
        let buf = f.buffer_mut();
        buf.set_style(rect, style);
        buf.set_stringn(x, y, fmtx::trunc_left(&text, w as usize), w as usize, style);
        app.hits.push((rect, Hit::Btn(Btn::Filter)));
    }
    button(f, app, limit - dry_w - 1, y, limit, &dry, Hit::Btn(Btn::DryRun), Kind::Toggle(app.dry_run));
}

// ── sidebar ────────────────────────────────────────────────────────────────

fn draw_sidebar(f: &mut Frame, app: &mut App, r: Rect) {
    app.side_area = r;
    let block = panel("Categories".into(), false);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let rows = app.sidebar();
    let max = rows.iter().filter(|(c, _)| matches!(c, CatSel::Cat(_))).map(|(_, t)| t.bytes).max().unwrap_or(1).max(1);

    let mut y = inner.y;
    for (i, (sel, t)) in rows.iter().enumerate() {
        if i == 2 && y < inner.bottom() {
            f.buffer_mut().set_stringn(
                inner.x + 1,
                y,
                "─".repeat(inner.width.saturating_sub(2) as usize),
                inner.width as usize,
                st(FAINT),
            );
            y += 1;
        }
        if y >= inner.bottom() {
            break;
        }
        let row = Rect::new(inner.x, y, inner.width, 1);
        let active = app.cat == *sel;
        let hov = app.hovered(row);
        let (icon, label, color) = match sel {
            CatSel::Top => ("★", "Top picks", SAFE),
            CatSel::All => ("◉", "All items", FG),
            CatSel::Cat(c) => (c.icon(), c.label(), theme::category(*c)),
        };
        let base = if active {
            SEL
        } else if hov {
            HOVER
        } else {
            BG
        };
        let buf = f.buffer_mut();
        buf.set_style(row, Style::new().bg(base));
        if let CatSel::Cat(_) = sel {
            let fill = ((t.bytes as f64 / max as f64) * inner.width as f64).round() as u16;
            buf.set_style(
                Rect::new(inner.x, y, fill.clamp(1, inner.width), 1),
                Style::new().bg(blend(color, base, 0.24)),
            );
        }
        let marker = if active { "▌" } else { " " };
        buf.set_string(inner.x, y, marker, st(ACCENT));
        buf.set_string(inner.x + 1, y, icon, st(color));
        let size = match (t.count, t.bytes) {
            (0, _) => "—".into(),
            (_, 0) if matches!(sel, CatSel::Cat(_)) => "locked".into(),
            (_, bytes) => fmtx::bytes(bytes),
        };
        let size_w = fmtx::width(&size) as u16;
        let label_w = inner.width.saturating_sub(size_w + 5) as usize;
        let label_style = if active { bold(BRIGHT) } else { st(FG) };
        buf.set_stringn(inner.x + 3, y, fmtx::trunc_right(label, label_w), label_w, label_style);
        buf.set_string(inner.right() - size_w - 1, y, &size, if active { bold(BRIGHT) } else { st(DIM) });
        app.hits.push((row, Hit::Cat(*sel)));
        y += 1;
    }

    // Legend at the bottom when there is room.
    let legend_y = inner.bottom().saturating_sub(2);
    if legend_y > y + 1 {
        let buf = f.buffer_mut();
        let line = Line::from(vec![
            Span::styled("■", st(SAFE)),
            Span::styled(" safe  ", st(FAINT)),
            Span::styled("■", st(REVIEW)),
            Span::styled(" review", st(FAINT)),
        ]);
        buf.set_line(inner.x + 1, legend_y, &line, inner.width.saturating_sub(1));
        let line = Line::from(vec![
            Span::styled("■", st(CAUTION)),
            Span::styled(" caution ", st(FAINT)),
            Span::styled("■", st(LOCKED)),
            Span::styled(" locked", st(FAINT)),
        ]);
        buf.set_line(inner.x + 1, legend_y + 1, &line, inner.width.saturating_sub(1));
    }
}

// ── item list ──────────────────────────────────────────────────────────────

struct Cols {
    chk: u16,
    pri: u16,
    size: u16,
    age: u16,
    safety: u16,
    name: u16,
    name_w: usize,
    loc: u16,
    loc_w: usize,
}

fn columns(inner: Rect) -> Cols {
    let x = inner.x;
    let fixed: u16 = 4 + 6 + 10 + 6 + 10;
    let flex = inner.width.saturating_sub(fixed + 2) as usize;
    let name_w = (flex * 52 / 100).max(10);
    let loc_w = flex.saturating_sub(name_w + 1);
    Cols {
        chk: x,
        pri: x + 4,
        size: x + 10,
        age: x + 20,
        safety: x + 26,
        name: x + 36,
        name_w,
        loc: x + 36 + name_w as u16 + 1,
        loc_w,
    }
}

fn draw_list(f: &mut Frame, app: &mut App, r: Rect) {
    let title = match app.cat {
        CatSel::Top => "★ Top picks · biggest safe wins".to_string(),
        CatSel::All => "All items".to_string(),
        CatSel::Cat(c) => format!("{} {}", c.icon(), c.label()),
    };
    let block = panel(format!("{title} · {}", fmtx::count(app.view.len() as u64)), true);
    let inner = block.inner(r);
    f.render_widget(block, r);
    app.list_area = inner;
    if inner.height < 2 {
        return;
    }
    let c = columns(inner);
    let rows = (inner.height - 1) as usize;
    app.list_rows = rows;

    // Header (click to sort).
    let hy = inner.y;
    f.buffer_mut().set_style(Rect::new(inner.x, hy, inner.width, 1), Style::new().bg(BAR));
    let heads: [(u16, u16, &str, Option<SortKey>); 7] = [
        (c.chk, 4, " ✓", None),
        (c.pri, 6, "PRI", Some(SortKey::Priority)),
        (c.size, 10, "     SIZE", Some(SortKey::Size)),
        (c.age, 6, "  AGE", Some(SortKey::Age)),
        (c.safety, 10, "SAFETY", Some(SortKey::Safety)),
        (c.name, c.name_w as u16, "NAME", Some(SortKey::Name)),
        (c.loc, c.loc_w as u16, "LOCATION", None),
    ];
    for (x, w, label, key) in heads {
        if w == 0 {
            continue;
        }
        let rect = Rect::new(x, hy, w, 1);
        let active = key == Some(app.sort) && app.cat != CatSel::Top;
        let hov = key.is_some() && app.hovered(rect);
        let mut text = label.to_string();
        if active {
            text.push_str(if app.desc { " ▼" } else { " ▲" });
        }
        let style = Style::new()
            .bg(if hov { BTN_HOVER } else { BAR })
            .fg(if active {
                ACCENT
            } else if hov {
                BRIGHT
            } else {
                DIM
            })
            .add_modifier(Modifier::BOLD);
        f.buffer_mut().set_stringn(x, hy, fmtx::pad_right(&text, w as usize), w as usize, style);
        if let Some(k) = key {
            app.hits.push((rect, Hit::Sort(k)));
        }
    }

    if app.view.is_empty() {
        let msg = if app.scanning() {
            format!("{} Scanning… results stream in as they are measured", spinner(app))
        } else if !app.filter.is_empty() {
            format!("No matches for “{}”  ·  esc clears the filter", app.filter)
        } else if app.scan_secs.is_none() {
            "Choose a disk to start".to_string()
        } else if app.cat == CatSel::Top {
            "No SAFE items over 1 MB. Check the other categories.".to_string()
        } else {
            "✨ Nothing to clean here".to_string()
        };
        let area = Rect::new(inner.x, inner.y + inner.height / 2, inner.width, 1);
        f.render_widget(Paragraph::new(msg).style(st(DIM)).alignment(Alignment::Center), area);
        return;
    }

    // Keep the cursor visible.
    if app.cursor < app.offset {
        app.offset = app.cursor;
    } else if app.cursor >= app.offset + rows {
        app.offset = app.cursor + 1 - rows;
    }
    app.offset = app.offset.min(app.view.len().saturating_sub(rows));

    let end = (app.offset + rows).min(app.view.len());
    for vi in app.offset..end {
        let y = inner.y + 1 + (vi - app.offset) as u16;
        let row = Rect::new(inner.x, y, inner.width.saturating_sub(1), 1);
        let idx = app.view[vi];
        let hov = app.hovered(row);
        draw_row(f, &app.items[idx], &c, row, vi == app.cursor, hov, app.now);
        app.hits.push((row, Hit::Row(vi)));
        app.hits.push((Rect::new(c.chk, y, 4, 1), Hit::Check(vi)));
    }

    if app.view.len() > rows {
        let mut state = ScrollbarState::new(app.view.len().saturating_sub(rows)).position(app.offset);
        let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .track_style(st(FAINT))
            .thumb_symbol("┃")
            .thumb_style(st(ACCENT));
        let area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
        f.render_stateful_widget(sb, area, &mut state);
    }
}

fn draw_row(f: &mut Frame, it: &Item, c: &Cols, row: Rect, cursor: bool, hov: bool, now: i64) {
    let buf = f.buffer_mut();
    let bg = if cursor {
        SEL
    } else if hov {
        HOVER
    } else {
        BG
    };
    buf.set_style(row, Style::new().bg(bg));
    let locked = it.safety == Safety::Protected;
    let y = row.y;

    let (chk, chk_style) = if locked {
        (" ⊘ ", st(LOCKED))
    } else if it.checked {
        ("[✓]", bold(ACCENT))
    } else {
        ("[ ]", st(if cursor || hov { FG } else { FAINT }))
    };
    buf.set_string(c.chk, y, chk, chk_style);

    let lvl = planner::level(it.score, it.safety) as usize;
    let pri_color = match lvl {
        5 => PURPLE,
        4 => ACCENT,
        3 => blend(ACCENT, DIM, 0.6),
        _ => DIM,
    };
    buf.set_string(c.pri, y, "▮".repeat(lvl), st(pri_color));
    buf.set_string(c.pri + lvl as u16, y, "▯".repeat(5 - lvl), st(FAINT));

    let big = it.bytes >= 1 << 30;
    let size_style = if locked {
        st(LOCKED)
    } else if big {
        bold(BRIGHT)
    } else {
        st(FG)
    };
    buf.set_string(c.size, y, fmtx::pad_left(&fmtx::bytes(it.bytes), 9), size_style);

    let age = if it.newest > 0 { fmtx::short_age(now - it.newest) } else { "—".into() };
    buf.set_string(c.age, y, fmtx::pad_left(&age, 5), st(DIM));

    let sc = theme::safety(it.safety);
    let badge = fmtx::pad_right(&format!(" {}", it.safety.label()), 8);
    let badge_fg = if locked { BRIGHT } else { ON_COLOR };
    buf.set_string(
        c.safety,
        y,
        badge,
        Style::new().fg(badge_fg).bg(blend(sc, bg, if cursor { 1.0 } else { 0.85 })).add_modifier(Modifier::BOLD),
    );

    let name_style = if locked {
        st(LOCKED)
    } else if it.checked {
        bold(BRIGHT)
    } else {
        st(FG)
    };
    let icon_color = theme::category(it.category());
    buf.set_string(c.name, y, it.category().icon(), st(if locked { LOCKED } else { icon_color }));
    let nw = c.name_w.saturating_sub(2);
    buf.set_stringn(c.name + 2, y, fmtx::trunc_right(&it.name, nw), nw, name_style);
    if c.loc_w > 3 {
        buf.set_stringn(
            c.loc,
            y,
            fmtx::trunc_left(&it.location, c.loc_w),
            c.loc_w,
            st(if cursor { DIM } else { FAINT }),
        );
    }
}

// ── details ────────────────────────────────────────────────────────────────

fn label(s: &str) -> Span<'static> {
    Span::styled(fmtx::pad_right(s, LABEL_W), st(DIM))
}

fn draw_details(f: &mut Frame, app: &App, r: Rect) {
    let block = panel("Details".into(), false);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let Some(it) = app.current() else {
        let msg = "Pick an item to see what it is, why it can go and how it comes back.";
        f.render_widget(Paragraph::new(msg).style(st(FAINT)), inner.inner(ratatui::layout::Margin::new(1, 0)));
        return;
    };

    let mut lines: Vec<Line> = Vec::new();
    let action = match &it.action {
        _ if !it.selectable() => "will not be touched".to_string(),
        Action::Delete => "deletes files".to_string(),
        a => a.describe(),
    };
    lines.push(Line::from(vec![
        Span::styled(it.name.clone(), bold(BRIGHT)),
        Span::raw("  "),
        chip(it.category().label(), theme::category(it.category())),
        Span::raw(" "),
        safety_chip(it.safety),
        Span::styled(format!("  → {action}"), st(DIM)),
    ]));

    let mut where_spans = vec![label("Where"), Span::styled(it.location.clone(), st(FG))];
    if it.entries.len() > 1 {
        let largest: Vec<String> = it
            .entries
            .iter()
            .take(3)
            .map(|e| format!("{} ({})", crate::rules::file_name(&e.path), fmtx::bytes(e.bytes)))
            .collect();
        where_spans.push(Span::styled(format!("  largest: {}", largest.join(", ")), st(FAINT)));
    }
    lines.push(Line::from(where_spans));

    let mut facts = vec![format!("{} on disk", fmtx::bytes(it.bytes))];
    if it.files > 0 {
        let unit = if matches!(it.action, Action::Command { .. }) { "objects" } else { "files" };
        facts.push(format!("{} {unit}", fmtx::count(it.files)));
    }
    if it.newest > 0 {
        facts.push(format!("modified {} ago", fmtx::ago(app.now - it.newest)));
    }
    if let Some(u) = it.last_used.filter(|&u| u > it.newest + 60) {
        facts.push(format!("last read {} ago", fmtx::ago(app.now - u)));
    }
    if it.partial {
        facts.push("some parts unreadable".into());
    }
    lines.push(Line::from(vec![label("Size"), Span::styled(facts.join(" · "), st(FG))]));
    lines.push(Line::from(vec![label("Why"), Span::styled(it.rule.why, st(FG))]));
    lines.push(Line::from(vec![label("Comes back"), Span::styled(it.rule.regen, st(FG))]));
    if !it.notes.is_empty() {
        let color = match it.safety {
            Safety::Protected => LOCKED,
            Safety::Caution => CAUTION,
            _ => REVIEW,
        };
        let sym = if it.safety == Safety::Protected { "🔒 " } else { "⚠ " };
        lines.push(Line::from(vec![label("Note"), Span::styled(format!("{sym}{}", it.notes.join(" · ")), st(color))]));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner.inner(ratatui::layout::Margin::new(1, 0)));
}

// ── footer ─────────────────────────────────────────────────────────────────

fn draw_footer(f: &mut Frame, app: &mut App, r: Rect, t: &Totals) {
    f.buffer_mut().set_style(r, Style::new().bg(BAR));
    let (y, limit) = (r.y, r.right());
    let mut x = r.x + 1;
    let plan = if t.selected.count > 0 {
        format!("▶ Review & clean · {} ⏎", fmtx::bytes(t.selected.bytes))
    } else {
        "▶ Review & clean ⏎".to_string()
    };
    let kind = if t.selected.count > 0 { Kind::Primary } else { Kind::Disabled };
    x = button(f, app, x, y, limit, &plan, Hit::Btn(Btn::Plan), kind);
    let rescan_kind = if app.scanning() { Kind::Disabled } else { Kind::Normal };
    x = button(f, app, x, y, limit, "⟳ Rescan r", Hit::Btn(Btn::Rescan), rescan_kind);
    if !app.disks.is_empty() {
        x = button(f, app, x, y, limit, "◫ Disks v", Hit::Btn(Btn::Disks), Kind::Normal);
    }
    if os::can_elevate() {
        x = button(f, app, x, y, limit, "⇧ Run as admin u", Hit::Btn(Btn::Admin), Kind::Normal);
    }
    x = button(f, app, x, y, limit, "? Help", Hit::Btn(Btn::Help), Kind::Normal);
    x = button(f, app, x, y, limit, "Quit q", Hit::Btn(Btn::Quit), Kind::Normal);

    let mut spans = Vec::new();
    if app.freed_session > 0 {
        spans.push(Span::styled(format!("freed {} this session  ", fmtx::bytes(app.freed_session)), bold(SAFE)));
    }
    spans.push(Span::styled("↑↓ move · space select · ←→ category · / filter · right-click toggles", st(FAINT)));
    let line = Line::from(spans);
    let w = line.width() as u16;
    if x + w + 2 < limit {
        f.buffer_mut().set_line(limit - w - 1, y, &line, w);
    }
}

// ── dialogs ────────────────────────────────────────────────────────────────

/// Rows `text` takes when word-wrapped to `width` columns (long words break).
fn wrapped_rows(text: &str, width: usize) -> usize {
    let width = width.max(1);
    let (mut rows, mut col) = (1, 0);
    for word in text.split_inclusive(' ') {
        let w = fmtx::width(word.trim_end_matches(' '));
        if col > 0 && col + w > width {
            rows += 1;
            col = 0;
        }
        if w > width {
            rows += (w - 1) / width;
            col = w % width;
        } else {
            col += w;
        }
        col += fmtx::width(word) - w;
    }
    rows
}

/// Outer height of a [`dialog`] of width `w` holding `lines` above a row of
/// big buttons: borders + margins (4), wrapped body, spacer (1), buttons (3).
fn dialog_height(lines: &[Line], area: Rect, w: u16) -> u16 {
    let inner = usize::from(w.min(area.width.saturating_sub(2)).saturating_sub(6));
    let rows: usize = lines
        .iter()
        .map(|l| wrapped_rows(&l.spans.iter().map(|s| s.content.as_ref()).collect::<String>(), inner))
        .sum();
    u16::try_from(rows + 8).unwrap_or(u16::MAX).min(area.height.saturating_sub(2))
}

fn dialog(f: &mut Frame, area: Rect, w: u16, h: u16, title: &str, color: Color) -> (Rect, Rect) {
    let r = centered(area, w, h);
    f.render_widget(Clear, r);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(st(color))
        .style(Style::new().bg(BAR).fg(FG))
        .title(Span::styled(format!(" {title} "), bold(color)));
    let inner = block.inner(r);
    f.render_widget(block, r);
    (r, inner.inner(ratatui::layout::Margin::new(2, 1)))
}

fn draw_disks(f: &mut Frame, app: &mut App, area: Rect) {
    let n = app.disks.len();
    // Three rows per disk with a gap, two without when space is short.
    let room = usize::from(area.height.saturating_sub(2 + 4 + 2 + 4));
    let step = if n * 3 <= room { 3 } else { 2 };
    let shown = (room / step).clamp(1, n.max(1));
    let h = (shown * step + 2 + 4 + 4) as u16;
    let (_, inner) = dialog(f, area, 84, h, "Choose a disk to scan", ACCENT);
    let intro = "Scanning only looks. Nothing is deleted until you select items and confirm.";
    f.buffer_mut().set_stringn(inner.x, inner.y, intro, inner.width as usize, st(DIM));

    // Scroll so that the highlighted disk is visible.
    let first = (app.disk_cursor + 1).saturating_sub(shown);
    for (i, d) in app.disks.clone().iter().enumerate().skip(first).take(shown) {
        let y = inner.y + 2 + ((i - first) * step) as u16;
        let r = Rect::new(inner.x, y, inner.width, 2);
        if r.bottom() + 3 > inner.bottom() {
            break;
        }
        draw_disk(f, d, r, i == app.disk_cursor, app.hovered(r));
        app.hits.push((r, Hit::Disk(i)));
    }

    let by = inner.bottom().saturating_sub(3);
    let first_choice = app.scan.is_none() && app.scan_secs.is_none();
    let (label, hit) = if first_choice { ("Quit q", Btn::Quit) } else { ("Cancel esc", Btn::Cancel) };
    big_button(f, app, Rect::new(inner.x, by, 13, 3), label, Hit::Btn(hit), Kind::Normal, BAR);
    if os::can_elevate() {
        let r = Rect::new(inner.x + 15, by, 19, 3);
        big_button(f, app, r, "⇧ Run as admin u", Hit::Btn(Btn::Admin), Kind::Normal, BAR);
    }
    let go = app.disks.get(app.disk_cursor).map_or("Scan ⏎".into(), |d| format!("Scan {} ⏎", d.name()));
    let go_w = (fmtx::width(&go) as u16 + 4).max(14);
    let go_x = inner.right().saturating_sub(go_w);
    big_button(f, app, Rect::new(go_x, by, go_w, 3), &go, Hit::Btn(Btn::ScanDisk), Kind::Primary, BAR);
    if n > 1 {
        let r = Rect::new(go_x.saturating_sub(17), by, 15, 3);
        big_button(f, app, r, "All disks a", Hit::Btn(Btn::AllDisks), Kind::Normal, BAR);
    }
}

fn draw_disk(f: &mut Frame, d: &Disk, r: Rect, active: bool, hov: bool) {
    let bg = if active {
        SEL
    } else if hov {
        HOVER
    } else {
        BAR
    };
    let buf = f.buffer_mut();
    buf.set_style(r, Style::new().bg(bg));
    if active {
        buf.set_string(r.x, r.y, "▌", st(ACCENT));
        buf.set_string(r.x, r.y + 1, "▌", st(ACCENT));
    }
    let mut name = vec![Span::styled(fmtx::pad_right(&d.name(), 5), bold(BRIGHT))];
    let label = match (d.label.as_str(), d.system) {
        ("", true) => "Windows",
        ("", false) => "Local disk",
        (l, _) => l,
    };
    name.push(Span::styled(label.to_string(), st(FG)));
    let what: Vec<&str> =
        [d.fs.as_str(), if d.system { "Windows is here" } else { "" }, if d.removable { "removable" } else { "" }]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
    name.push(Span::styled(format!("  {}", what.join(" · ")), st(DIM)));
    buf.set_line(r.x + 2, r.y, &Line::from(name), r.width.saturating_sub(3));

    let color = if nearly_full(d) { CAUTION } else { ACCENT };
    let text = format!("{} free of {}", fmtx::bytes(d.free), fmtx::bytes(d.total));
    let text_w = fmtx::width(&text) as u16;
    let bar_w = r.width.saturating_sub(2 + 5 + 2 + 24);
    let full = (d.used() as f64 / d.total.max(1) as f64 * f64::from(bar_w)).round() as u16;
    let full = full.min(bar_w);
    let x = r.x + 7;
    buf.set_string(x, r.y + 1, "█".repeat(full as usize), st(blend(color, bg, 0.8)));
    buf.set_string(x + full, r.y + 1, "█".repeat((bar_w - full) as usize), st(BTN));
    buf.set_string(
        r.right().saturating_sub(text_w + 1),
        r.y + 1,
        &text,
        if nearly_full(d) { bold(color) } else { st(FG) },
    );
}

fn draw_plan(f: &mut Frame, app: &mut App, area: Rect, armed: bool) {
    let sel: Vec<&Item> = app.items.iter().filter(|it| it.checked && it.selectable()).collect();
    let total: u64 = sel.iter().map(|it| it.bytes).sum();
    let mut per: Vec<(Category, usize, u64)> = Vec::new();
    for c in Category::ALL {
        let (n, b) = sel.iter().filter(|it| it.category() == c).fold((0, 0), |(n, b), it| (n + 1, b + it.bytes));
        if n > 0 {
            per.push((c, n, b));
        }
    }
    per.sort_by_key(|&(_, _, bytes)| Reverse(bytes));
    let review: Vec<&&Item> = sel.iter().filter(|it| it.safety == Safety::Review).collect();
    let caution: Vec<&&Item> = sel.iter().filter(|it| it.safety == Safety::Caution).collect();
    let commands: Vec<String> = sel
        .iter()
        .filter_map(|it| match &it.action {
            Action::Command { .. } => Some(it.action.describe().trim_start_matches("run ").to_string()),
            Action::Delete => None,
        })
        .collect();

    let mut lines: Vec<Line> = Vec::new();
    let verb = if app.dry_run { "Simulate freeing" } else { "Free" };
    lines.push(Line::from(vec![
        Span::styled(format!("{verb} "), st(FG)),
        Span::styled(fmtx::bytes(total), bold(BRIGHT)),
        Span::styled(format!(" across {} item{}", sel.len(), if sel.len() == 1 { "" } else { "s" }), st(FG)),
        if app.dry_run { Span::styled("   dry run: nothing is deleted", bold(PURPLE)) } else { Span::raw("") },
    ]));
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(format!("{:<24}{:>7}{:>12}", "CATEGORY", "ITEMS", "SIZE"), bold(DIM))));
    let max = per.first().map(|p| p.2).unwrap_or(1).max(1);
    for (c, n, b) in &per {
        let bar_w = ((*b as f64 / max as f64) * 18.0).round() as usize;
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", c.icon()), st(theme::category(*c))),
            Span::styled(fmtx::pad_right(c.label(), 22), st(FG)),
            Span::styled(format!("{:>7}", n), st(DIM)),
            Span::styled(fmtx::pad_left(&fmtx::bytes(*b), 12), bold(FG)),
            Span::styled(format!("  {}", "█".repeat(bar_w.max(1))), st(blend(theme::category(*c), BAR, 0.7))),
        ]));
    }
    lines.push(Line::raw(""));
    let names = |v: &[&&Item]| -> String {
        let mut s: Vec<String> = v.iter().take(3).map(|it| it.name.clone()).collect();
        if v.len() > 3 {
            s.push(format!("+{} more", v.len() - 3));
        }
        s.join(", ")
    };
    if !review.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("◐ ", bold(REVIEW)),
            Span::styled(
                format!("{} REVIEW item{}: ", review.len(), if review.len() == 1 { "" } else { "s" }),
                bold(REVIEW),
            ),
            Span::styled(names(&review), st(FG)),
        ]));
    }
    if !caution.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("▲ ", bold(CAUTION)),
            Span::styled(
                format!(
                    "{} CAUTION item{} cannot easily be restored: ",
                    caution.len(),
                    if caution.len() == 1 { "" } else { "s" }
                ),
                bold(CAUTION),
            ),
            Span::styled(names(&caution), st(FG)),
        ]));
    }
    if !commands.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("$ ", bold(ACCENT)),
            Span::styled(format!("runs {}", commands.join(" · ")), st(DIM)),
        ]));
    }
    lines.push(Line::from(Span::styled(
        "↺ In-use paths are re-checked right before deleting; symlinks are never followed.",
        st(FAINT),
    )));

    let w = 84u16.min(area.width.saturating_sub(4));
    let h = dialog_height(&lines, area, w);
    let color = if armed { CAUTION } else { ACCENT };
    let (_, inner) = dialog(f, area, w, h, "Cleanup plan", color);
    let body = Rect::new(inner.x, inner.y, inner.width, inner.height.saturating_sub(3));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);

    // Buttons.
    let by = inner.bottom().saturating_sub(3);
    let dry = if app.dry_run { "◐ Dry-run ON" } else { "◐ Dry-run OFF" };
    big_button(f, app, Rect::new(inner.x, by, 17, 3), dry, Hit::Btn(Btn::DryRun), Kind::Toggle(app.dry_run), BAR);
    let (go_label, go_kind) = if app.dry_run {
        ("Simulate ⏎".to_string(), Kind::Primary)
    } else if armed {
        ("Click again to confirm".to_string(), Kind::Danger)
    } else {
        (format!("Delete {} ⏎", fmtx::bytes(total)), Kind::Danger)
    };
    let go_w = (fmtx::width(&go_label) as u16 + 6).max(20);
    let go_x = inner.right().saturating_sub(go_w);
    big_button(f, app, Rect::new(go_x, by, go_w, 3), &go_label, Hit::Btn(Btn::Execute), go_kind, BAR);
    let cancel_x = go_x.saturating_sub(15);
    big_button(f, app, Rect::new(cancel_x, by, 13, 3), "Cancel esc", Hit::Btn(Btn::Cancel), Kind::Normal, BAR);
}

fn draw_cleaning(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(h) = &app.clean else { return };
    let p = &h.progress;
    let done = p.jobs_done.load(Relaxed);
    let files = p.files_removed.load(Relaxed);
    let freed = p.bytes_done.load(Relaxed);
    let jobs_ratio = done as f64 / p.total_jobs.max(1) as f64;
    let ratio = if p.total_files > 0 && !app.dry_run {
        (0.7 * (files as f64 / p.total_files as f64) + 0.3 * jobs_ratio).min(if done == p.total_jobs {
            1.0
        } else {
            0.99
        })
    } else {
        jobs_ratio
    };
    let current = p.current.lock().map(|s| s.clone()).unwrap_or_default();
    let elapsed = h.started.elapsed().as_secs_f64();
    let title = if app.dry_run { "Simulating" } else { "Cleaning" };
    let (_, inner) = dialog(f, area, 66, 10, title, ACCENT);
    let spin = spinner(app);
    let buf = f.buffer_mut();
    buf.set_line(
        inner.x,
        inner.y,
        &Line::from(vec![
            Span::styled(format!("{spin} "), bold(ACCENT)),
            Span::styled(format!("{} of {} items done", done, p.total_jobs), bold(BRIGHT)),
        ]),
        inner.width,
    );
    let gauge = Gauge::default()
        .gauge_style(Style::new().fg(ACCENT).bg(BTN))
        .ratio(ratio.clamp(0.0, 1.0))
        .label(Span::styled(format!("{:.0}%", ratio * 100.0), bold(BRIGHT)));
    f.render_widget(gauge, Rect::new(inner.x, inner.y + 2, inner.width, 1));
    let buf = f.buffer_mut();
    buf.set_stringn(
        inner.x,
        inner.y + 4,
        format!(
            "{} files removed · {} of {} freed · {:.1}s",
            fmtx::count(files),
            fmtx::bytes(freed),
            fmtx::bytes(p.total_bytes),
            elapsed
        ),
        inner.width as usize,
        st(FG),
    );
    buf.set_stringn(
        inner.x,
        inner.y + 5,
        fmtx::trunc_right(&format!("now: {current}"), inner.width as usize),
        inner.width as usize,
        st(DIM),
    );
}

fn draw_result(f: &mut Frame, app: &mut App, area: Rect, s: &Summary) {
    let mut lines: Vec<Line> = Vec::new();
    let head = if s.dry_run {
        format!("Would free {} (dry run, nothing deleted)", fmtx::bytes(s.freed))
    } else {
        format!("Freed {} in {:.1}s", fmtx::bytes(s.freed), s.secs)
    };
    lines.push(Line::from(vec![
        Span::styled(if s.failed == 0 { "✓ " } else { "◐ " }, bold(if s.failed == 0 { SAFE } else { REVIEW })),
        Span::styled(head, bold(BRIGHT)),
    ]));
    lines.push(Line::from(Span::styled(
        format!("{} item{} cleaned · {} failed", s.ok, if s.ok == 1 { "" } else { "s" }, s.failed),
        st(DIM),
    )));
    if !s.failures.is_empty() {
        lines.push(Line::raw(""));
        for (name, err) in s.failures.iter().take(5) {
            lines.push(Line::from(vec![
                Span::styled("✗ ", bold(CAUTION)),
                Span::styled(format!("{name}: "), st(FG)),
                Span::styled(err.clone(), st(DIM)),
            ]));
        }
        if s.failures.len() > 5 {
            lines.push(Line::from(Span::styled(format!("…and {} more", s.failures.len() - 5), st(DIM))));
        }
    }
    let free: Vec<String> = app
        .disks
        .iter()
        .filter(|d| !s.dry_run && app.cfg.covers(&d.root))
        .map(|d| format!("{} {}", d.name(), fmtx::bytes(d.free)))
        .collect();
    if !free.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![Span::styled("Free now ", st(DIM)), Span::styled(free.join("  ·  "), bold(FG))]));
    }
    if let Some(p) = &s.log_path {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled("History  ", st(DIM)),
            Span::styled(fmtx::tilde(p, &app.cfg.home), st(FAINT)),
        ]));
    }
    let h = dialog_height(&lines, area, 76);
    let title = if s.dry_run { "Dry run complete" } else { "Cleanup complete" };
    let (_, inner) = dialog(f, area, 76, h, title, if s.failed == 0 { SAFE } else { REVIEW });
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        Rect::new(inner.x, inner.y, inner.width, inner.height.saturating_sub(3)),
    );
    let by = inner.bottom().saturating_sub(3);
    big_button(
        f,
        app,
        Rect::new(inner.right().saturating_sub(14), by, 14, 3),
        "Close ⏎",
        Hit::Btn(Btn::Close),
        Kind::Primary,
        BAR,
    );
    big_button(
        f,
        app,
        Rect::new(inner.right().saturating_sub(30), by, 14, 3),
        "⟳ Rescan r",
        Hit::Btn(Btn::Rescan),
        Kind::Normal,
        BAR,
    );
}

fn draw_help(f: &mut Frame, app: &mut App, area: Rect) {
    let mut keys = vec![
        ("↑ ↓  j k", "move"),
        ("PgUp PgDn", "page"),
        ("← →  Tab", "switch category"),
        ("space", "select / unselect"),
        ("a", "select every SAFE item in view"),
        ("A", "select everything in view"),
        ("c", "clear selection"),
        ("s  o", "cycle sort · reverse order"),
        ("/", "filter by name or path"),
        ("⏎  d", "review the plan, then clean"),
        ("D", "toggle dry-run"),
        ("r  F5", "rescan"),
    ];
    if !app.disks.is_empty() {
        keys.push(("v", "choose another disk"));
    }
    if os::can_elevate() {
        keys.push(("u", "run as administrator, to clean Windows' own leftovers"));
    }
    keys.push(("q", "quit"));
    let mut lines: Vec<Line> = vec![Line::from(Span::styled("Keyboard", bold(ACCENT)))];
    for (k, v) in keys {
        lines.push(Line::from(vec![Span::styled(fmtx::pad_right(k, 13), bold(BRIGHT)), Span::styled(v, st(FG))]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled("Mouse", bold(ACCENT))));
    lines.push(Line::from(Span::styled(
        "Click buttons, categories and column headers. Click [ ] or right-click a row to select it; double-click toggles; wheel scrolls.",
        st(FG),
    )));
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled("Safety levels", bold(ACCENT))));
    for (s, text) in [
        (Safety::Safe, "regenerable cache/temp; nothing of yours is lost"),
        (Safety::Review, "probably fine: recently used, unusual, or not reproducible"),
        (Safety::Caution, "history, models, volumes: costly or impossible to restore"),
        (Safety::Protected, "in use by a running process, or not yours; never touched"),
    ] {
        let fg = if s == Safety::Protected { BRIGHT } else { ON_COLOR };
        let chip = Span::styled(
            format!(" {:<7} ", s.label()),
            Style::new().fg(fg).bg(theme::safety(s)).add_modifier(Modifier::BOLD),
        );
        lines.push(Line::from(vec![chip, Span::styled(format!(" {text}"), st(FG))]));
    }
    let h = dialog_height(&lines, area, 78);
    let (_, inner) = dialog(f, area, 78, h, "Help", ACCENT);
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        Rect::new(inner.x, inner.y, inner.width, inner.height.saturating_sub(3)),
    );
    let by = inner.bottom().saturating_sub(3);
    big_button(
        f,
        app,
        Rect::new(inner.right().saturating_sub(14), by, 14, 3),
        "Close",
        Hit::Btn(Btn::Close),
        Kind::Primary,
        BAR,
    );
}

fn draw_toast(f: &mut Frame, app: &App, area: Rect) {
    let Some(t) = &app.toast else { return };
    let text = format!(" {} ", t.text);
    let w = (fmtx::width(&text) as u16 + 1).min(area.width.saturating_sub(4));
    let r = Rect::new(area.right().saturating_sub(w + 2), area.bottom().saturating_sub(3), w, 1);
    let buf = f.buffer_mut();
    buf.set_style(r, Style::new().bg(BTN));
    buf.set_string(r.x, r.y, "▌", Style::new().fg(t.color).bg(BTN));
    buf.set_stringn(
        r.x + 1,
        r.y,
        fmtx::trunc_right(&text, w as usize - 1),
        w as usize - 1,
        Style::new().fg(BRIGHT).bg(BTN),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_like_a_paragraph() {
        assert_eq!(wrapped_rows("", 10), 1);
        assert_eq!(wrapped_rows("short line", 10), 1);
        assert_eq!(wrapped_rows("aaa bbb", 3), 2);
        assert_eq!(wrapped_rows("aaaa bbbb cccc", 9), 2);
        assert_eq!(wrapped_rows("abcdefghij", 4), 3, "a long word breaks");
    }
}
