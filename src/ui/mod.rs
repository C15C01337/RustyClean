//! Terminal UI: setup, event loop, teardown.

mod app;
mod draw;
#[cfg(test)]
mod snapshot;
pub mod theme;

use crate::config::ScanConfig;
use crate::os;
use app::{App, Mode};
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::SetTitle;
use std::io::{self, stdout};
use std::time::Duration;

pub fn run(cfg: ScanConfig, dry_run: bool) -> io::Result<()> {
    let mut terminal = ratatui::try_init()?;
    execute!(stdout(), EnableMouseCapture, SetTitle("RustyClean"))?;
    // ratatui's panic hook restores the screen; also give the mouse back.
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(stdout(), DisableMouseCapture);
        prev(info);
    }));

    let ask = cfg.ask_disk;
    let mut app = App::new(cfg, dry_run);
    // With `--home` the scope is that folder, and there is no disk to choose.
    app.disks = if app.cfg.disks.is_empty() { Vec::new() } else { os::disks() };
    app.open_disks();
    if !ask || app.disks.is_empty() {
        app.mode = Mode::Normal;
        app.start_scan();
    }
    let result = event_loop(&mut terminal, &mut app);

    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    result?;
    if app.freed_session > 0 {
        println!("rustyclean: freed {} this session.", crate::fmtx::bytes(app.freed_session));
    }
    Ok(())
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> io::Result<()> {
    let mut redraw = true;
    loop {
        if app.poll_bg() {
            redraw = true;
        }
        if redraw || app.busy() {
            terminal.draw(|f| draw::draw(f, app))?;
            redraw = false;
        }
        if app.quit {
            return Ok(());
        }
        let timeout = Duration::from_millis(if app.busy() { 50 } else { 250 });
        if event::poll(timeout)? {
            // Drain everything that is queued (mouse motion can be chatty) before redrawing.
            loop {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => app.on_key(k),
                    Event::Mouse(m) => app.on_mouse(m),
                    Event::Resize(..) => {}
                    _ => {}
                }
                if app.quit || !event::poll(Duration::ZERO)? {
                    break;
                }
            }
            redraw = true;
        } else if app.editing {
            redraw = true; // blink the caret
        }
    }
}
