//! Application state and input handling (keyboard + mouse).

use crate::clean::{self, CleanEvent, CleanHandle, Job, JobResult, Summary};
use crate::config::ScanConfig;
use crate::fmtx;
use crate::model::{Category, Disk, Item, Safety};
use crate::os;
use crate::scan::{self, ScanEvent, ScanHandle};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;
use std::cmp::Ordering;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use super::theme;

const MB: u64 = 1024 * 1024;
const TOP_PICKS: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatSel {
    Top,
    All,
    Cat(Category),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Priority,
    Size,
    Age,
    Name,
    Safety,
}

impl SortKey {
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Priority => "Priority",
            SortKey::Size => "Size",
            SortKey::Age => "Age",
            SortKey::Name => "Name",
            SortKey::Safety => "Safety",
        }
    }

    fn next(self) -> SortKey {
        match self {
            SortKey::Priority => SortKey::Size,
            SortKey::Size => SortKey::Age,
            SortKey::Age => SortKey::Name,
            SortKey::Name => SortKey::Safety,
            SortKey::Safety => SortKey::Priority,
        }
    }

    fn default_desc(self) -> bool {
        !matches!(self, SortKey::Name | SortKey::Safety)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Btn {
    SelectSafe,
    SelectView,
    Clear,
    Sort,
    Filter,
    DryRun,
    Rescan,
    Plan,
    Help,
    Quit,
    Cancel,
    Execute,
    Close,
    /// Open the disk picker.
    Disks,
    /// In the picker: scan the highlighted disk / all of them.
    ScanDisk,
    AllDisks,
    /// Start again with administrator rights.
    Admin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Btn(Btn),
    Cat(CatSel),
    Row(usize),
    Check(usize),
    Sort(SortKey),
    Disk(usize),
}

pub enum Mode {
    Normal,
    /// Choosing which disk to scan (Windows).
    Disks,
    Plan {
        armed: bool,
    },
    Cleaning,
    Result(Summary),
    Help,
}

#[derive(Clone, Copy, Default)]
pub struct Tally {
    pub bytes: u64,
    pub count: usize,
}

impl Tally {
    fn add(&mut self, b: u64) {
        self.bytes += b;
        self.count += 1;
    }
}

#[derive(Default)]
pub struct Totals {
    pub safe: Tally,
    pub review: Tally,
    pub caution: Tally,
    pub locked: Tally,
    pub selected: Tally,
    pub all: Tally,
}

pub struct Toast {
    pub text: String,
    pub at: Instant,
    pub color: Color,
}

pub struct App {
    pub cfg: Arc<ScanConfig>,
    pub items: Vec<Item>,
    pub view: Vec<usize>,
    pub dirty: bool,
    pub cat: CatSel,
    pub cursor: usize,
    pub offset: usize,
    pub sort: SortKey,
    pub desc: bool,
    pub filter: String,
    pub editing: bool,
    pub dry_run: bool,
    pub mode: Mode,
    /// Disks to choose from; empty where there is no such choice.
    pub disks: Vec<Disk>,
    pub detect_disks: fn() -> Vec<Disk>,
    pub disk_cursor: usize,

    pub scan: Option<ScanHandle>,
    pub scan_secs: Option<f64>,
    pub scan_files: u64,
    pub scan_dirs: u64,
    pub clean: Option<CleanHandle>,
    pub results: Vec<JobResult>,
    pub freed_session: u64,

    pub hits: Vec<(Rect, Hit)>,
    pub modal_hits_from: usize,
    pub mouse: Option<Position>,
    last_click: Option<(Instant, Hit)>,
    pub list_area: Rect,
    pub side_area: Rect,
    pub list_rows: usize,
    /// The user has navigated; until then the cursor stays on the top row while
    /// results stream in and re-sort.
    pub touched: bool,
    pub toast: Option<Toast>,
    pub quit: bool,
    pub tick: u64,
    pub now: i64,
}

impl App {
    pub fn new(cfg: ScanConfig, dry_run: bool) -> Self {
        App {
            cfg: Arc::new(cfg),
            items: Vec::new(),
            view: Vec::new(),
            dirty: true,
            cat: CatSel::All,
            cursor: 0,
            offset: 0,
            sort: SortKey::Priority,
            desc: true,
            filter: String::new(),
            editing: false,
            dry_run,
            mode: Mode::Normal,
            disks: Vec::new(),
            detect_disks: os::disks,
            disk_cursor: 0,
            scan: None,
            scan_secs: None,
            scan_files: 0,
            scan_dirs: 0,
            clean: None,
            results: Vec::new(),
            freed_session: 0,
            hits: Vec::new(),
            modal_hits_from: 0,
            mouse: None,
            last_click: None,
            list_area: Rect::default(),
            side_area: Rect::default(),
            list_rows: 10,
            touched: false,
            toast: None,
            quit: false,
            tick: 0,
            now: fmtx::now(),
        }
    }

    // ── background work ─────────────────────────────────────────────────

    pub fn start_scan(&mut self) {
        if self.scan.is_some() || self.clean.is_some() {
            return;
        }
        self.items.clear();
        self.view.clear();
        self.touched = false;
        self.cursor = 0;
        self.offset = 0;
        self.scan_secs = None;
        self.dirty = true;
        self.scan = Some(scan::start(self.cfg.clone()));
    }

    /// Offer the disks, with their current free space.
    pub fn open_disks(&mut self) {
        if self.disks.is_empty() || self.clean.is_some() {
            return;
        }
        self.refresh_disks();
        self.mode = Mode::Disks;
    }

    /// Look again: free space changes, and USB disks come and go.
    fn refresh_disks(&mut self) {
        if self.disks.is_empty() {
            return; // there is no choice of disks here (Linux, `--home`)
        }
        let now = (self.detect_disks)();
        if !now.is_empty() {
            self.disks = now;
        }
        self.disk_cursor = self.disk_cursor.min(self.disks.len().saturating_sub(1));
    }

    /// Scan one disk, or all of them, instead of whatever is being shown.
    fn scan_disks(&mut self, only: Option<usize>) {
        let chosen: Vec<_> = match only {
            Some(i) => self.disks.get(i).into_iter().map(|d| d.root.clone()).collect(),
            None => self.disks.iter().map(|d| d.root.clone()).collect(),
        };
        if chosen.is_empty() {
            return;
        }
        self.disk_cursor = only.unwrap_or(self.disk_cursor);
        self.cfg = Arc::new(self.cfg.on_disks(&chosen));
        self.mode = Mode::Normal;
        if let Some(h) = self.scan.take() {
            h.progress.cancel.store(true, Relaxed);
        }
        self.start_scan();
    }

    /// Nothing was scanned yet, so there is nothing to go back to.
    fn first_choice(&self) -> bool {
        self.scan.is_none() && self.scan_secs.is_none()
    }

    fn restart_as_admin(&mut self) {
        if self.clean.is_some() || !os::can_elevate() {
            return;
        }
        // Keep what was picked in the UI; a scope from the command line is
        // passed on as it is.
        let mut extra = Vec::new();
        if self.cfg.ask_disk && !self.first_choice() {
            for d in &self.cfg.disks {
                extra.extend(["--disk".to_string(), d.to_string_lossy().chars().take(1).collect()]);
            }
        }
        if self.dry_run && !std::env::args().any(|a| a == "--dry-run") {
            extra.push("--dry-run".into());
        }
        if os::restart_elevated(&extra) {
            self.quit = true;
        } else {
            self.notify("Windows did not start it as administrator", theme::REVIEW);
        }
    }

    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    pub fn busy(&self) -> bool {
        self.scan.is_some() || self.clean.is_some() || self.toast.is_some()
    }

    /// Drain the scanner and cleaner channels. Returns true if anything changed.
    pub fn poll_bg(&mut self) -> bool {
        let mut changed = false;
        let mut scan_done = false;
        if let Some(h) = &self.scan {
            loop {
                match h.rx.try_recv() {
                    Ok(ScanEvent::Item(it)) => {
                        self.items.push(*it);
                        changed = true;
                    }
                    Ok(ScanEvent::Done { secs }) => {
                        self.scan_secs = Some(secs);
                        scan_done = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        scan_done = true;
                        break;
                    }
                }
            }
            self.scan_files = h.progress.files.load(Relaxed);
            self.scan_dirs = h.progress.dirs.load(Relaxed);
        }
        if scan_done {
            self.scan = None;
            changed = true;
            let t = self.totals();
            self.notify(
                format!(
                    "Scan complete · {} reclaimable, {} of it safe",
                    fmtx::bytes(t.all.bytes - t.locked.bytes),
                    fmtx::bytes(t.safe.bytes)
                ),
                theme::SAFE,
            );
        }

        let mut finished: Option<Summary> = None;
        if let Some(h) = &self.clean {
            loop {
                match h.rx.try_recv() {
                    Ok(CleanEvent::Job(r)) => self.results.push(r),
                    Ok(CleanEvent::Finished(s)) => {
                        finished = Some(s);
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        if let Some(s) = finished {
            self.clean = None;
            self.apply_results(&s);
            self.refresh_disks();
            self.mode = Mode::Result(s);
            changed = true;
        }
        if changed {
            self.dirty = true;
        }
        if let Some(t) = &self.toast
            && t.at.elapsed() > Duration::from_millis(3500)
        {
            self.toast = None;
        }
        changed
    }

    fn apply_results(&mut self, s: &Summary) {
        let results = std::mem::take(&mut self.results);
        if s.dry_run {
            return;
        }
        self.freed_session += s.freed;
        let done: std::collections::HashSet<usize> = results.iter().filter(|r| r.ok).map(|r| r.id).collect();
        let keep = self.current().map(|it| it.id).filter(|id| !done.contains(id));
        self.items.retain(|it| !done.contains(&it.id));
        // `view` indexes into `items`: rebuild it now, before anything reads it.
        self.rebuild_view_keeping(keep);
        for r in results.iter().filter(|r| !r.ok) {
            if let Some(it) = self.items.iter_mut().find(|it| it.id == r.id) {
                it.checked = false;
                it.bytes = it.bytes.saturating_sub(r.freed);
                if let Some(e) = &r.error {
                    it.notes.insert(0, format!("cleanup failed: {e}"));
                }
            }
        }
        self.dirty = true;
    }

    pub fn notify(&mut self, text: impl Into<String>, color: Color) {
        self.toast = Some(Toast { text: text.into(), at: Instant::now(), color });
    }

    // ── derived data ────────────────────────────────────────────────────

    pub fn totals(&self) -> Totals {
        let mut t = Totals::default();
        for it in &self.items {
            t.all.add(it.bytes);
            match it.safety {
                Safety::Safe => t.safe.add(it.bytes),
                Safety::Review => t.review.add(it.bytes),
                Safety::Caution => t.caution.add(it.bytes),
                Safety::Protected => t.locked.add(it.bytes),
            }
            if it.checked {
                t.selected.add(it.bytes);
            }
        }
        t
    }

    fn top_picks(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.items.len())
            .filter(|&i| self.items[i].safety == Safety::Safe && self.items[i].bytes >= MB)
            .collect();
        v.sort_by(|&a, &b| self.items[b].score.partial_cmp(&self.items[a].score).unwrap_or(Ordering::Equal));
        v.truncate(TOP_PICKS);
        v
    }

    /// Sidebar rows. The sizes are what can be freed: LOCKED items count as
    /// items, but not towards the bytes.
    pub fn sidebar(&self) -> Vec<(CatSel, Tally)> {
        let mut per = [Tally::default(); Category::ALL.len()];
        let mut all = Tally::default();
        for it in &self.items {
            let i = Category::ALL.iter().position(|c| *c == it.category()).unwrap_or(0);
            let bytes = if it.selectable() { it.bytes } else { 0 };
            per[i].add(bytes);
            all.add(bytes);
        }
        let mut top = Tally::default();
        for i in self.top_picks() {
            top.add(self.items[i].bytes);
        }
        let mut rows = vec![(CatSel::Top, top), (CatSel::All, all)];
        for (i, c) in Category::ALL.iter().enumerate() {
            if per[i].count > 0 {
                rows.push((CatSel::Cat(*c), per[i]));
            }
        }
        rows
    }

    pub fn current(&self) -> Option<&Item> {
        self.view.get(self.cursor).and_then(|&i| self.items.get(i))
    }

    pub fn rebuild_view(&mut self) {
        if !self.dirty {
            return;
        }
        let keep = self.current().map(|it| it.id);
        self.rebuild_view_keeping(keep);
    }

    /// Rebuild the filtered, sorted view and put the cursor back on item `keep`.
    /// Must run right after `items` shrinks: `view` holds indices into it.
    fn rebuild_view_keeping(&mut self, keep: Option<usize>) {
        let needle = self.filter.to_lowercase();
        let matches = |it: &Item| {
            needle.is_empty()
                || it.name.to_lowercase().contains(&needle)
                || it.location.to_lowercase().contains(&needle)
                || it.rule.label.to_lowercase().contains(&needle)
        };
        let mut v: Vec<usize> = match self.cat {
            CatSel::Top => self.top_picks(),
            CatSel::All => (0..self.items.len()).collect(),
            CatSel::Cat(c) => (0..self.items.len()).filter(|&i| self.items[i].category() == c).collect(),
        };
        v.retain(|&i| matches(&self.items[i]));

        let now = self.now;
        let items = &self.items;
        let age = |it: &Item| if it.newest > 0 { now - it.newest } else { -1 };
        let cmp = |a: &usize, b: &usize| -> Ordering {
            let (x, y) = (&items[*a], &items[*b]);
            match self.sort {
                SortKey::Priority => x.score.partial_cmp(&y.score).unwrap_or(Ordering::Equal),
                SortKey::Size => x.bytes.cmp(&y.bytes),
                SortKey::Age => age(x).cmp(&age(y)),
                SortKey::Name => x.name.to_lowercase().cmp(&y.name.to_lowercase()),
                SortKey::Safety => x.safety.cmp(&y.safety).then(y.bytes.cmp(&x.bytes)),
            }
            .then(x.id.cmp(&y.id))
        };
        if self.cat != CatSel::Top {
            v.sort_by(|a, b| if self.desc { cmp(b, a) } else { cmp(a, b) });
        }
        self.view = v;
        let keep = if self.touched { keep } else { None };
        self.cursor = keep
            .and_then(|id| self.view.iter().position(|&i| self.items[i].id == id))
            .unwrap_or(0)
            .min(self.view.len().saturating_sub(1));
        self.dirty = false;
    }

    // ── actions ─────────────────────────────────────────────────────────

    fn toggle(&mut self, vi: usize) {
        let Some(&i) = self.view.get(vi) else { return };
        let it = &mut self.items[i];
        if it.selectable() {
            it.checked = !it.checked;
        } else {
            let why = it.notes.first().cloned().unwrap_or_else(|| "protected".into());
            self.notify(format!("Locked: {why}"), theme::LOCKED);
        }
    }

    fn select_where(&mut self, pred: impl Fn(&Item) -> bool) -> Tally {
        let mut t = Tally::default();
        for &i in &self.view {
            let it = &mut self.items[i];
            if it.selectable() && pred(it) && !it.checked {
                it.checked = true;
                t.add(it.bytes);
            }
        }
        t
    }

    fn select_safe(&mut self) {
        let t = self.select_where(|it| it.safety == Safety::Safe);
        if t.count == 0 {
            self.notify("No more SAFE items in this view", theme::DIM);
        } else {
            self.notify(format!("Selected {} safe items · {}", t.count, fmtx::bytes(t.bytes)), theme::SAFE);
        }
    }

    fn select_view(&mut self) {
        let t = self.select_where(|_| true);
        let mut msg = format!("Selected {} items · {}", t.count, fmtx::bytes(t.bytes));
        let risky =
            self.view.iter().filter(|&&i| self.items[i].checked && self.items[i].safety >= Safety::Review).count();
        if risky > 0 {
            msg.push_str(&format!(" ({risky} need review)"));
        }
        self.notify(msg, theme::REVIEW);
    }

    fn clear(&mut self) {
        let mut n = 0;
        for it in self.items.iter_mut().filter(|it| it.checked) {
            it.checked = false;
            n += 1;
        }
        self.notify(format!("Cleared {n} selections"), theme::DIM);
    }

    fn open_plan(&mut self) {
        if self.clean.is_some() {
            return;
        }
        if self.items.iter().any(|it| it.checked) {
            self.mode = Mode::Plan { armed: false };
        } else {
            self.notify("Nothing selected. Press a (or ★ Select safe) first", theme::REVIEW);
        }
    }

    fn execute(&mut self) {
        let has_caution = self.items.iter().any(|it| it.checked && it.safety == Safety::Caution);
        if let Mode::Plan { armed } = self.mode
            && has_caution
            && !armed
            && !self.dry_run
        {
            self.mode = Mode::Plan { armed: true };
            return;
        }
        let jobs: Vec<Job> = self.items.iter().filter(|it| it.checked && it.selectable()).map(Job::from_item).collect();
        if jobs.is_empty() {
            self.mode = Mode::Normal;
            return;
        }
        self.results.clear();
        self.clean = Some(clean::start(jobs, &self.cfg, self.dry_run));
        self.mode = Mode::Cleaning;
    }

    fn set_cat(&mut self, c: CatSel) {
        if self.cat != c {
            self.cat = c;
            self.cursor = 0;
            self.offset = 0;
            self.dirty = true;
        }
    }

    fn step_cat(&mut self, delta: i32) {
        let rows = self.sidebar();
        let i = rows.iter().position(|(c, _)| *c == self.cat).unwrap_or(0) as i32;
        let n = rows.len() as i32;
        let j = ((i + delta) % n + n) % n;
        self.set_cat(rows[j as usize].0);
    }

    fn move_cursor(&mut self, delta: isize) {
        self.touched = true;
        if self.view.is_empty() {
            return;
        }
        let max = self.view.len() as isize - 1;
        self.cursor = (self.cursor as isize + delta).clamp(0, max) as usize;
    }

    fn set_sort(&mut self, k: SortKey) {
        if self.sort == k {
            self.desc = !self.desc;
        } else {
            self.sort = k;
            self.desc = k.default_desc();
        }
        self.dirty = true;
    }

    pub fn press(&mut self, b: Btn) {
        match b {
            Btn::SelectSafe => self.select_safe(),
            Btn::SelectView => self.select_view(),
            Btn::Clear => self.clear(),
            Btn::Sort => {
                let k = self.sort.next();
                self.sort = k;
                self.desc = k.default_desc();
                self.dirty = true;
            }
            Btn::Filter => self.editing = true,
            Btn::DryRun => {
                self.dry_run = !self.dry_run;
                if let Mode::Plan { .. } = self.mode {
                    self.mode = Mode::Plan { armed: false };
                }
                let msg = if self.dry_run {
                    "Dry-run ON: nothing will be deleted"
                } else {
                    "Dry-run OFF: cleanup deletes for real"
                };
                self.notify(msg, if self.dry_run { theme::ACCENT } else { theme::REVIEW });
            }
            Btn::Rescan => {
                if matches!(self.mode, Mode::Result(_) | Mode::Help) {
                    self.mode = Mode::Normal;
                }
                if self.scanning() {
                    self.notify("Already scanning…", theme::DIM);
                } else {
                    self.start_scan();
                }
            }
            Btn::Plan => self.open_plan(),
            Btn::Help => self.mode = Mode::Help,
            Btn::Quit => self.quit = true,
            Btn::Cancel | Btn::Close => self.mode = Mode::Normal,
            Btn::Disks => self.open_disks(),
            Btn::ScanDisk => self.scan_disks(Some(self.disk_cursor)),
            Btn::AllDisks => self.scan_disks(None),
            Btn::Admin => self.restart_as_admin(),
            Btn::Execute => self.execute(),
        }
    }

    // ── keyboard ────────────────────────────────────────────────────────

    pub fn on_key(&mut self, k: KeyEvent) {
        if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('c')) {
            self.quit = true;
            return;
        }
        match self.mode {
            Mode::Help => {
                self.mode = Mode::Normal;
                return;
            }
            Mode::Cleaning => return,
            Mode::Disks => return self.on_disk_key(k),
            Mode::Result(_) => {
                match k.code {
                    KeyCode::Char('r') => {
                        self.mode = Mode::Normal;
                        self.start_scan();
                    }
                    KeyCode::Char('q') => self.quit = true,
                    _ => self.mode = Mode::Normal,
                }
                return;
            }
            Mode::Plan { .. } => {
                match k.code {
                    KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('q') => self.mode = Mode::Normal,
                    KeyCode::Enter | KeyCode::Char('y') => self.execute(),
                    KeyCode::Char('d') | KeyCode::Char('D') => self.press(Btn::DryRun),
                    _ => {}
                }
                return;
            }
            Mode::Normal => {}
        }

        if self.editing {
            match k.code {
                KeyCode::Esc => {
                    self.filter.clear();
                    self.editing = false;
                }
                KeyCode::Enter | KeyCode::Down | KeyCode::Tab => self.editing = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) => self.filter.push(c),
                _ => {}
            }
            self.dirty = true;
            return;
        }

        let page = self.list_rows.max(1) as isize;
        match k.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Esc => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.dirty = true;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::PageUp => self.move_cursor(-page),
            KeyCode::PageDown => self.move_cursor(page),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.cursor = self.view.len().saturating_sub(1),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab => self.step_cat(-1),
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => self.step_cat(1),
            KeyCode::Char(' ') => {
                self.toggle(self.cursor);
                self.move_cursor(1);
            }
            KeyCode::Char('a') => self.select_safe(),
            KeyCode::Char('A') => self.select_view(),
            KeyCode::Char('c') | KeyCode::Char('n') => self.clear(),
            KeyCode::Char('s') => self.press(Btn::Sort),
            KeyCode::Char('o') => {
                self.desc = !self.desc;
                self.dirty = true;
            }
            KeyCode::Char('/') => self.editing = true,
            KeyCode::Char('r') | KeyCode::F(5) => self.press(Btn::Rescan),
            KeyCode::Char('D') => self.press(Btn::DryRun),
            KeyCode::Char('v') => self.press(Btn::Disks),
            KeyCode::Char('u') => self.press(Btn::Admin),
            KeyCode::Enter | KeyCode::Char('p') | KeyCode::Char('d') | KeyCode::Delete => self.open_plan(),
            KeyCode::Char('?') | KeyCode::F(1) => self.mode = Mode::Help,
            _ => {}
        }
    }

    fn on_disk_key(&mut self, k: KeyEvent) {
        let last = self.disks.len().saturating_sub(1);
        // A disk's own letter wins over any command with that key.
        if let KeyCode::Char(c) = k.code
            && let Some(i) = self.disks.iter().position(|d| d.letter() == Some(c.to_ascii_uppercase()))
        {
            return self.scan_disks(Some(i));
        }
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.disk_cursor = self.disk_cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.disk_cursor = (self.disk_cursor + 1).min(last),
            KeyCode::Home => self.disk_cursor = 0,
            KeyCode::End => self.disk_cursor = last,
            KeyCode::Enter | KeyCode::Char(' ') => self.press(Btn::ScanDisk),
            KeyCode::Char('a') => self.press(Btn::AllDisks),
            KeyCode::Char('u') => self.press(Btn::Admin),
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Esc if self.first_choice() => self.quit = true,
            KeyCode::Esc => self.mode = Mode::Normal,
            _ => {}
        }
    }

    // ── mouse ───────────────────────────────────────────────────────────

    fn modal_open(&self) -> bool {
        !matches!(self.mode, Mode::Normal)
    }

    pub fn hit_at(&self, pos: Position) -> Option<Hit> {
        let from = if self.modal_open() { self.modal_hits_from.min(self.hits.len()) } else { 0 };
        self.hits[from..].iter().rev().find(|(r, _)| r.contains(pos)).map(|(_, h)| *h)
    }

    pub fn hovered(&self, r: Rect) -> bool {
        self.mouse.is_some_and(|m| r.contains(m))
    }

    pub fn on_mouse(&mut self, m: MouseEvent) {
        let pos = Position::new(m.column, m.row);
        self.mouse = Some(pos);
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Mode::Help = self.mode
                    && self.hit_at(pos).is_none()
                {
                    self.mode = Mode::Normal;
                    return;
                }
                if let Some(hit) = self.hit_at(pos) {
                    self.click(hit);
                } else if self.editing {
                    self.editing = false;
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                if let Some(Hit::Row(vi) | Hit::Check(vi)) = self.hit_at(pos) {
                    self.cursor = vi;
                    self.toggle(vi);
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp if matches!(self.mode, Mode::Disks) => {
                let down = matches!(m.kind, MouseEventKind::ScrollDown);
                let last = self.disks.len().saturating_sub(1);
                self.disk_cursor =
                    if down { (self.disk_cursor + 1).min(last) } else { self.disk_cursor.saturating_sub(1) };
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp if !self.modal_open() => {
                let down = matches!(m.kind, MouseEventKind::ScrollDown);
                if self.side_area.contains(pos) {
                    self.step_cat(if down { 1 } else { -1 });
                } else {
                    let d = if down { 3 } else { -3 };
                    self.move_cursor(d);
                    let max_off = self.view.len().saturating_sub(self.list_rows);
                    self.offset = (self.offset as isize + d).clamp(0, max_off as isize) as usize;
                }
            }
            _ => {}
        }
    }

    fn click(&mut self, hit: Hit) {
        let double = self.last_click.is_some_and(|(t, h)| h == hit && t.elapsed() < Duration::from_millis(400));
        self.last_click = Some((Instant::now(), hit));
        match hit {
            Hit::Btn(b) => self.press(b),
            Hit::Cat(c) => self.set_cat(c),
            Hit::Row(vi) => {
                self.touched = true;
                self.cursor = vi;
                if double {
                    self.toggle(vi);
                    self.last_click = None;
                }
            }
            Hit::Check(vi) => {
                self.touched = true;
                self.cursor = vi;
                self.toggle(vi);
                self.last_click = None;
            }
            Hit::Sort(k) => self.set_sort(k),
            Hit::Disk(i) => self.scan_disks(Some(i)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inuse::InUse;
    use crate::model::{Candidate, Measure};
    use crate::planner::{self, Ctx};
    use crate::rules;
    use ratatui::{Terminal, backend::TestBackend};
    use std::path::{Path, PathBuf};

    fn cfg() -> ScanConfig {
        ScanConfig::for_test(Path::new("/home/u"), Path::new("/tmp"))
    }

    fn items(n: usize) -> Vec<Item> {
        let inuse = InUse::default();
        let ctx = Ctx { now: 1_000_000_000, uid: 1000, inuse: &inuse, home: Path::new("/home/u") };
        let picks = [&rules::NODE_MODULES, &rules::NPM_CACHE, &rules::ML_MODELS, &rules::TMP_STALE, &rules::SYSTEM_TMP];
        (0..n)
            .map(|i| {
                let rule = picks[i % picks.len()];
                let mut c = Candidate::new(
                    rule,
                    format!("item {i} with a fairly long descriptive name"),
                    format!("/home/u/p{i}/x"),
                );
                c.m = Measure {
                    bytes: (i as u64 + 1) * 7_000_000,
                    files: 10 + i as u64,
                    newest: 1_000_000_000 - (i as i64) * 86_400,
                    ..Default::default()
                };
                if i % 7 == 0 {
                    c.notes.push("a note".into());
                }
                planner::build(i + 1, vec![c], &ctx)
            })
            .collect()
    }

    fn draw(app: &mut App, w: u16, h: u16) {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| super::super::draw::draw(f, app)).unwrap();
    }

    #[test]
    fn renders_every_mode_at_every_size() {
        let summary = Summary {
            freed: 123,
            ok: 3,
            failed: 7,
            failures: (0..7).map(|i| (format!("item {i}"), "permission denied".into())).collect(),
            log_path: Some(PathBuf::from("/home/u/.local/state/rustyclean/history.jsonl")),
            ..Default::default()
        };
        for (w, h) in [(40, 10), (72, 18), (80, 24), (100, 30), (120, 40), (160, 46), (240, 70)] {
            for n in [0, 1, 60] {
                let mut app = App::new(cfg(), false);
                app.items = items(n);
                app.dirty = true;
                for it in app.items.iter_mut().filter(|it| it.selectable()) {
                    it.checked = true;
                }
                app.filter = "item".into();
                app.mode = Mode::Normal;
                draw(&mut app, w, h);
                app.mode = Mode::Plan { armed: false };
                draw(&mut app, w, h);
                app.mode = Mode::Plan { armed: true };
                draw(&mut app, w, h);
                app.mode = Mode::Help;
                draw(&mut app, w, h);
                app.disks = demo_disks(n.min(9));
                app.mode = Mode::Disks;
                app.disk_cursor = app.disks.len().saturating_sub(1);
                draw(&mut app, w, h);
                app.mode = Mode::Result(summary.clone());
                draw(&mut app, w, h);
            }
        }
    }

    fn demo_disks(n: usize) -> Vec<Disk> {
        (0..n)
            .map(|i| Disk {
                root: PathBuf::from(format!("/disk{i}")),
                label: format!("Disk {i}"),
                fs: "NTFS".into(),
                total: 500 << 30,
                free: (i as u64) << 34,
                removable: i % 2 == 1,
                system: i == 0,
            })
            .collect()
    }

    fn key(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn picking_a_disk_limits_the_scan_to_it() {
        let root = crate::clean::tests::sandbox("pick");
        let mut disks = demo_disks(2);
        for (d, name) in disks.iter_mut().zip(["c", "d"]) {
            d.root = root.join(name);
            std::fs::create_dir_all(root.join(name).join("tmp")).unwrap();
            std::fs::create_dir_all(root.join(name).join("app/node_modules/x")).unwrap();
            std::fs::write(root.join(name).join("app/package.json"), "{}").unwrap();
            std::fs::write(root.join(name).join("app/node_modules/x/i.js"), "x".repeat(9000)).unwrap();
        }
        let cfg = ScanConfig { ask_disk: true, whole_disks: true, ..crate::clean::tests::cfg_for(&root.join("c")) };
        let mut app = App::new(cfg, false);
        app.disks = disks;
        app.detect_disks = Vec::new;
        app.open_disks();
        draw(&mut app, 100, 30);
        assert!(app.scan.is_none(), "nothing is scanned before a disk is chosen");

        // Click the second disk.
        let (area, _) = *app.hits.iter().find(|(_, h)| *h == Hit::Disk(1)).expect("disk rows are clickable");
        let at = |r: Rect| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: r.x + 2,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        };
        app.on_mouse(at(area));
        assert!(matches!(app.mode, Mode::Normal) && app.scanning());
        while app.scanning() {
            app.poll_bg();
        }
        let paths = |app: &App| -> Vec<PathBuf> { app.items.iter().map(|i| i.entries[0].path.clone()).collect() };
        assert_eq!(paths(&app), vec![root.join("d/app/node_modules")]);

        // Back to the picker with `v`, Esc keeps the results, `a` takes all disks.
        key(&mut app, KeyCode::Char('v'));
        assert!(matches!(app.mode, Mode::Disks));
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, Mode::Normal) && !app.quit && app.items.len() == 1);
        key(&mut app, KeyCode::Char('v'));
        key(&mut app, KeyCode::Char('a'));
        while app.scanning() {
            app.poll_bg();
        }
        assert_eq!(app.items.len(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_disks_are_offered_where_there_is_no_choice() {
        let mut app = App::new(cfg(), false);
        app.detect_disks = || demo_disks(2);
        app.refresh_disks(); // as after a cleanup
        app.open_disks();
        assert!(app.disks.is_empty() && matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn removing_cleaned_items_keeps_the_view_valid() {
        let mut app = App::new(cfg(), false);
        app.items = items(12);
        app.dirty = true;
        draw(&mut app, 120, 40);
        app.touched = true;
        app.cursor = app.view.len() - 1;
        // Clean everything except the item under the cursor and one other.
        let keep_id = app.current().unwrap().id;
        app.results = app
            .items
            .iter()
            .filter(|it| it.id != keep_id && it.id != 1)
            .map(|it| JobResult { id: it.id, name: it.name.clone(), freed: it.bytes, ok: true, error: None })
            .collect();
        app.apply_results(&Summary::default());
        assert_eq!(app.items.len(), 2);
        assert!(app.view.iter().all(|&i| i < app.items.len()));
        assert_eq!(app.current().map(|it| it.id), Some(keep_id), "cursor stays on its item");
        draw(&mut app, 120, 40);
    }
}
