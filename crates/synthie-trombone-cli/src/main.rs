//! `synthie-trombone`: play a Pink Trombone vocal tract in the terminal,
//! type text and hear it spoken, or sing the melody of a MIDI file.

#![forbid(unsafe_code)]

mod app;
mod audio;
mod midi;
mod sing;
mod ui;

#[cfg(test)]
mod screenshots;

use anyhow::Result;
use clap::{Parser, Subcommand};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{
        EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
        supports_keyboard_enhancement,
    },
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{io, panic, time::Duration};

/// Pink Trombone in the terminal: play a vocal tract, or have it speak and sing.
#[derive(Debug, Parser)]
#[command(name = "synthie-trombone", version, about)]
struct Cli {
    /// The subcommand. `None` starts the terminal UI.
    #[command(subcommand)]
    command: Option<Command>,
}

/// Subcommands that run without the terminal UI.
#[derive(Debug, Subcommand)]
enum Command {
    /// Sing the melody of a MIDI file into a WAV file.
    Sing(sing::SingArgs),
}

/// Parses the command line and runs the subcommand or the terminal UI.
fn main() -> Result<()> {
    match Cli::parse().command {
        Some(Command::Sing(args)) => sing::run(&args),
        None => tui(),
    }
}

/// Runs the terminal UI until the user quits.
///
/// Starts audio and MIDI, sets up the terminal, runs the event loop and restores the terminal.
/// A panic hook restores the terminal too.
fn tui() -> Result<()> {
    let original_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let _ = restore();
        original_hook(info);
    }));

    let (stream, link) = audio::start()?;
    let _stream = stream;
    let midi = midi::connect(&link.cmd);

    enable_raw_mode()?;
    let _restore = RestoreOnDrop;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    // Key releases (kitty protocol) let notes stop when keys come up.
    // Releases of text keys (the piano letters) are only reported when all
    // keys arrive as escape codes; alternate keys keep Shift+letter typing
    // working in that mode.
    let release = supports_keyboard_enhancement().unwrap_or(false)
        && execute!(
            stdout,
            PushKeyboardEnhancementFlags(
                KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
                    | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
            )
        )
        .is_ok();

    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
    let mut app = app::App::new(link, release);
    if !midi.port_names.is_empty() {
        app.status = format!("MIDI: {} · {}", midi.port_names.join(", "), app.status);
    }
    let result = run(&mut terminal, &mut app);

    if release {
        let _ = execute!(terminal.backend_mut(), PopKeyboardEnhancementFlags);
    }

    terminal.show_cursor()?;
    result
}

/// Calls [`restore`] when it goes out of scope.
///
/// [`tui`] makes one directly after it enables raw mode. Thus every return
/// from [`tui`], also an early return on an error, restores the terminal.
struct RestoreOnDrop;

impl Drop for RestoreOnDrop {
    fn drop(&mut self) {
        let _ = restore();
    }
}

/// Runs the event loop: one frame about every 16 ms. Returns when [`app::App::key`] asks to quit.
fn run(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>, app: &mut app::App) -> Result<()> {
    loop {
        app.tick();
        terminal.draw(|f| ui::draw(f, app))?;
        if event::poll(Duration::from_millis(16))? {
            // Drain everything queued so drags stay responsive.
            loop {
                match event::read()? {
                    Event::Key(k) => {
                        if app.key(k.into()) {
                            return Ok(());
                        }
                    }
                    Event::Mouse(m) => app.mouse(m),
                    _ => {}
                }
                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
    }
}

/// Leaves raw mode and the alternate screen, and turns mouse capture off.
fn restore() -> Result<()> {
    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture)?;
    Ok(())
}
