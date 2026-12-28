use pulsetop::app::{Action, App, Target};
use pulsetop::cli::{self, Command};
use pulsetop::model::Snapshot;
use pulsetop::sampler::Sampler;
use pulsetop::source::{self, demo::Demo, Source};
use pulsetop::{process, ui};
use ratatui::crossterm::event::{self, Event as TerminalEvent, KeyEvent};
use ratatui::DefaultTerminal;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use std::io::{self, IsTerminal};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

/// Everything that can wake the main thread.
enum Event {
    Key(KeyEvent),
    Redraw,
    Reading(io::Result<Snapshot>),
    Stop,
}

fn main() -> ExitCode {
    let (interval, demo) = match cli::parse(std::env::args().skip(1)) {
        Ok(Command::Run { interval, demo }) => (interval, demo),
        Ok(Command::Help) => {
            print!("{}", cli::HELP);
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("pulsetop {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("pulsetop: {message}\nTry 'pulsetop --help'.");
            return ExitCode::from(2);
        }
    };
    match start(interval, demo) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pulsetop: {e}");
            ExitCode::FAILURE
        }
    }
}

fn start(interval: Duration, demo: bool) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other("needs a terminal to draw in"));
    }
    // Anything that can fail early does so before the screen is taken over.
    let source: Box<dyn Source> = if demo {
        Box::new(Demo::default())
    } else {
        source::native()?
    };
    let mut signals = Signals::new([SIGHUP, SIGINT, SIGTERM])?;

    // Also installs a panic hook that restores the terminal.
    let mut terminal = ratatui::try_init()?;
    let result = (|| {
        let (events, inbox) = mpsc::channel();
        let sender = events.clone();
        let sampler = Sampler::spawn(source, interval, move |reading| {
            sender.send(Event::Reading(reading)).is_ok()
        })?;
        let sender = events.clone();
        thread::spawn(move || {
            if signals.forever().next().is_some() {
                let _ = sender.send(Event::Stop);
            }
        });
        thread::spawn(move || read_terminal(&events));
        run(&mut terminal, &inbox, &sampler, App::new(interval, demo))
    })();
    ratatui::restore();
    result
}

/// Forwards terminal input until it ends or nobody listens.
fn read_terminal(events: &Sender<Event>) {
    loop {
        let event = match event::read() {
            Ok(TerminalEvent::Key(key)) => Event::Key(key),
            Ok(TerminalEvent::Resize(..)) => Event::Redraw,
            Ok(_) => continue,
            Err(_) => Event::Stop,
        };
        let last = matches!(event, Event::Stop);
        if events.send(event).is_err() || last {
            return;
        }
    }
}

fn run(
    terminal: &mut DefaultTerminal,
    inbox: &Receiver<Event>,
    sampler: &Sampler,
    mut app: App,
) -> io::Result<()> {
    loop {
        terminal.draw(|frame| ui::draw(frame, &mut app))?;
        // Sleep until something happens, then take everything that is waiting
        // so that a burst of events costs one redraw.
        let Ok(first) = inbox.recv() else {
            return Ok(());
        };
        for event in std::iter::once(first).chain(inbox.try_iter()) {
            match event {
                Event::Stop => return Ok(()),
                Event::Redraw => {}
                Event::Reading(Ok(snapshot)) => app.on_snapshot(snapshot),
                Event::Reading(Err(e)) => app.status = Some(format!("Reading failed: {e}")),
                Event::Key(key) => match app.on_key(key) {
                    None => {}
                    Some(Action::Quit) => return Ok(()),
                    Some(Action::SetInterval(interval)) => sampler.set_interval(interval),
                    Some(Action::Terminate(target)) => {
                        app.status = Some(terminate(&target, app.demo));
                    }
                },
            }
        }
    }
}

fn terminate(target: &Target, demo: bool) -> String {
    let Target { pid, start, name } = target;
    // Demo PIDs are invented and could belong to a real process.
    if demo {
        return format!("Demo: {name} ({pid}) would have been asked to end");
    }
    match process::terminate(*pid, *start) {
        Ok(()) => format!("Asked {name} ({pid}) to end"),
        Err(e) => format!("Could not end {name} ({pid}): {e}"),
    }
}
