// bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The `bibelot` program: the desktop cards as their own process.
//!
//! Two things can say what the cards are, and the program reads them in this
//! order.
//!
//! A shell may write a snapshot and start this program with it:
//!
//! ```text
//! bibelot --bus /run/user/1000/whelk/bus.sock --settings /run/user/1000/whelk/widgets.json
//! ```
//!
//! and from then on talks to it over the control socket (`docs/ipc.org` in the
//! whelk repository).  A session with no shell starts the program with nothing
//! at all, or with `--config PATH`: this program evaluates its own Scheme
//! (`$XDG_CONFIG_HOME/bibelot/settings.scm` by default) and watches that file,
//! so a save redraws the cards without anything having to tell it.
//!
//! Two things are deliberately *not* the shell's.  The state file that
//! remembers where a card was dragged belongs to the card engine, and the
//! `(bibelot theme)` and `(bibelot config)` modules are read here rather than
//! by the host, because the cards and their rhythm are nobody else's business.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;

use gtk::gio;
use gtk::gio::prelude::ApplicationExtManual;
use gtk::glib;
use gtk::prelude::*;

use bibelot::client::{Client, Message, ROLE_WIDGETS};
use bibelot::document::{self, Snapshot};
use bibelot::guile::Guile;
use bibelot::settings;
use bibelot::skin::Skin;
use bibelot::widgets::SchemeValue;
use bibelot::{Widgets, theme};

/// The application id.  The cards are not an exported service -- the shell
/// starts them with a socket and stops them with a `quit`, and a session starts
/// them with its own settings file -- but a GTK application needs an id, and one
/// that names this project is the honest one.
const APPLICATION_ID: &str = "org.jointhefreeworld.bibelot";

/// How often the main loop looks at the frames the bus has queued.
///
/// This is not a poll of the shell: nothing is sent and nothing is asked.  It is
/// a GTK callback with no socket in it, which is the whole point of reading the
/// bus on another thread, and fifty milliseconds is a fifth of the shortest
/// repaint any card asks for.
const DRAIN: Duration = Duration::from_millis(50);

const USAGE: &str = "\
Usage: bibelot [OPTIONS]

Floating desktop widget cards.  A shell starts this program with the control
socket and the widgets snapshot it wrote for the user:

  --bus SOCKET      join this shell's control socket; no socket is opened when
                    the flag is left out
  --settings FILE   the snapshot to draw, when a shell wrote one
                    (default: $WHELK_RUNTIME_DIR/widgets.json)
  --config FILE     this program's own Scheme settings
                    (default: $XDG_CONFIG_HOME/bibelot/settings.scm)
  --print-cards     print the decoded cards and skin and exit, without a
                    display
  --version, -V     print the version and exit
  --help, -h        print this message and exit

The cards come from --settings when that file exists, from --config when it does
not, and from a desktop with no cards and the built-in skin when neither does.
A save of the settings file is picked up without a shell to announce it, and a
snapshot the shell rewrites is picked up when it announces the new generation.

The Scheme modules are found with $BIBELOT_SCHEME_DIR, beside the installed
binary, in the checkout of a debug build, and in /usr/share/guile/site/3.0.
";

fn main() -> ExitCode {
    let invocation = match parse_arguments(std::env::args().skip(1)) {
        Ok(invocation) => invocation,
        Err(error) => {
            eprintln!("bibelot: {error}");
            eprint!("{USAGE}");

            return ExitCode::from(2);
        }
    };

    match invocation {
        Invocation::Version => {
            println!("bibelot {}", bibelot::VERSION);

            ExitCode::SUCCESS
        }
        Invocation::Help => {
            print!("{USAGE}");

            ExitCode::SUCCESS
        }
        Invocation::Run(options) => run(options),
    }
}

fn run(options: Options) -> ExitCode {
    // Guile is global and thread-affine, so there is exactly one runtime in a
    // process and it starts here, on the main thread, before the first card is
    // built.  The same handle serves `(bibelot config)` and `(bibelot theme)`: a
    // second runtime would be a Guile-level error, and a configuration read
    // through a different one would see different module state.
    let guile = match Guile::init(&theme::scheme_paths()) {
        Ok(guile) => Some(guile),
        Err(error) => {
            eprintln!(
                "bibelot: the Scheme modules are unavailable ({error}); \
                 a shell's snapshot still draws, and the cards use the built-in theme"
            );

            None
        }
    };

    if options.print_cards {
        return match print_cards(&options, guile.as_ref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("bibelot: {message}");

                ExitCode::FAILURE
            }
        };
    }

    let application = gtk::Application::builder()
        .application_id(APPLICATION_ID)
        .build();
    let surface = Rc::new(RefCell::new(Surface::new(&application, options, guile)));
    let started = Rc::new(Cell::new(false));

    application.connect_activate(move |_| {
        // The program parses its own flags, so the only thing that can activate
        // it twice is GTK itself; a second pass would build every card again.
        if started.replace(true) {
            return;
        }

        Surface::start(&surface);
    });

    // GTK is given a name and nothing else: handed the real argv it would try
    // to read `--bus` as one of its own options and fail.
    let status = application.run_with_args(&["bibelot"]);

    status.into()
}

/// The cards, read from whichever source this invocation has.
///
/// The order is the contract: a snapshot a shell wrote wins, because a shell
/// that wrote one evaluated the same settings and applied the user's GUI
/// overrides to them; then this program's own settings; then a desktop with
/// nothing on it, which is what a first run looks like.
fn source_document(options: &Options, guile: Option<&Guile>) -> Result<Snapshot, String> {
    if options.settings.is_file() {
        return document::load(&options.settings).map_err(|error| error.to_string());
    }

    if !options.config.is_file() {
        return Ok(document::empty(&options.config));
    }

    let Some(guile) = guile else {
        return Err(format!(
            "{} cannot be read because Guile did not start",
            options.config.display()
        ));
    };

    settings::read(guile, &options.config)
}

/// The `--print-cards` half: what the configuration decoded into, without a
/// display and without a card.
fn print_cards(options: &Options, guile: Option<&Guile>) -> Result<(), String> {
    let snapshot = source_document(options, guile)?;

    println!("bibelot {} · {}", bibelot::VERSION, snapshot.config);
    println!("{}", skin_line(&snapshot.skin));
    println!("{} card(s)", snapshot.cards.len());

    for (index, card) in snapshot.cards.iter().enumerate() {
        println!(
            "card {index}: {} at ({}, {}) {}x{} on {}, size {}, anchor {}",
            card.spec.kind,
            card.x,
            card.y,
            card.width,
            card.height,
            card.monitor,
            card.size.name(),
            card.anchor.name()
        );

        for (key, value) in &card.spec.options {
            println!("    {key} = {}", render(value));
        }
    }

    Ok(())
}

/// The material the cards are drawn with, key by key.
fn skin_line(skin: &Skin) -> String {
    let colour = |value: &Option<String>| value.clone().unwrap_or_else(|| "none".to_owned());

    format!(
        "skin foreground={} background={} accent={} border_color={} radius={} opacity={} \
         blur={} shine={} reflection={} flare={} font={} font_size={} frost={}",
        colour(&skin.foreground),
        colour(&skin.background),
        colour(&skin.accent),
        colour(&skin.border_color),
        skin.radius,
        skin.opacity,
        skin.blur,
        skin.shine,
        skin.reflection,
        skin.flare,
        colour(&skin.font),
        colour(&skin.font_size),
        if skin.frost.enabled { "on" } else { "off" }
    )
}

/// One option value, as a line a person reads.
fn render(value: &SchemeValue) -> String {
    match value {
        SchemeValue::Bool(value) => value.to_string(),
        SchemeValue::Integer(value) => value.to_string(),
        SchemeValue::Number(value) => value.to_string(),
        SchemeValue::Text(value) => format!("{value:?}"),
        SchemeValue::Symbol(value) => value.clone(),
        SchemeValue::List(values) => {
            let items: Vec<String> = values.iter().map(render).collect();

            format!("({})", items.join(" "))
        }
        SchemeValue::Alist(entries) => {
            let items: Vec<String> = entries
                .iter()
                .map(|(key, value)| format!("({key} . {})", render(value)))
                .collect();

            format!("({})", items.join(" "))
        }
        SchemeValue::Other => "#<unsupported>".to_owned(),
    }
}

/// The program's state: the cards it is drawing and the socket it listens to.
struct Surface {
    application: gtk::Application,
    /// Everything this run was asked for, kept whole so a reload re-reads the
    /// same sources a start would.
    options: Options,
    /// The shell's socket, when one was named.  Its reader thread reconnects on
    /// its own, so a shell that restarts costs a reload and not a restart of
    /// this program.
    client: Option<Client>,
    widgets: Widgets,
    /// The one Guile runtime, when it started.  It serves the cards *and* the
    /// theme; `None` means a snapshot is still readable and Scheme is not.
    guile: Option<Guile>,
    /// The generation the cards on screen were built from.  A `config-changed`
    /// naming the generation already drawn asks for nothing.
    generation: Option<u64>,
    /// The settings file's own watch, so a session-started desktop picks up a
    /// save without a shell to tell it.  Dropping the monitor stops the watch.
    config_watch: RefCell<Option<(gio::FileMonitor, glib::SignalHandlerId)>>,
    /// Keeps the application alive while it has no window.  A shell that hides
    /// every card, or a snapshot with no cards in it, still has a card program,
    /// and the next `config-changed` must not have to start one.
    _hold: gio::ApplicationHoldGuard,
}

impl Surface {
    fn new(application: &gtk::Application, options: Options, guile: Option<Guile>) -> Self {
        let client = options.bus.as_ref().map(|bus| {
            // A bus that is not there yet is not an error: the client reports
            // it and keeps trying, and the cards draw meanwhile.
            Client::connect(bus, ROLE_WIDGETS)
        });

        Self {
            application: application.clone(),
            options,
            client,
            widgets: Widgets::new(),
            guile,
            generation: None,
            config_watch: RefCell::new(None),
            _hold: application.hold(),
        }
    }

    /// Draw the first cards, watch the settings file, and start handing the
    /// bus's frames to [`Surface::handle`].
    fn start(surface: &Rc<RefCell<Self>>) {
        surface.borrow_mut().reload();
        Self::watch_config(surface);

        let queued = Rc::clone(surface);

        glib::timeout_add_local(DRAIN, move || {
            let messages = queued
                .borrow()
                .client
                .as_ref()
                .map(Client::queued)
                .unwrap_or_default();

            if messages.is_empty() {
                return glib::ControlFlow::Continue;
            }

            let mut surface = queued.borrow_mut();

            for message in messages {
                if matches!(surface.handle(message), glib::ControlFlow::Break) {
                    return glib::ControlFlow::Break;
                }
            }

            glib::ControlFlow::Continue
        });
    }

    /// Reload when the settings file changes.  The watch is on the file, not on
    /// its directory: an editor that renames a temporary file over it still
    /// lands as a change to the file itself.  A file that did not exist when the
    /// program started is found at the next reload, or at the next start.
    fn watch_config(surface: &Rc<RefCell<Self>>) {
        let config = surface.borrow().options.config.clone();

        if !config.is_file() {
            return;
        }

        let file = gio::File::for_path(&config);
        let monitor =
            match file.monitor_file(gio::FileMonitorFlags::NONE, None::<&gio::Cancellable>) {
                Ok(monitor) => monitor,
                Err(error) => {
                    eprintln!(
                        "bibelot: cannot watch {}: {error}; a save needs a restart",
                        config.display()
                    );

                    return;
                }
            };
        let weak = Rc::downgrade(surface);
        let handler = monitor.connect_changed(move |_, _, _, _| {
            if let Some(surface) = weak.upgrade() {
                surface.borrow_mut().reload();
            }
        });

        *surface.borrow().config_watch.borrow_mut() = Some((monitor, handler));
    }

    /// Read the cards' source and put the cards it asks for on the desktop.
    ///
    /// A file that is not there, or one this program refuses, is reported and
    /// the cards already on screen stay.  A shell rewrites its snapshot on every
    /// reload and announces the new generation, and a save of the settings file
    /// is its own retry, so a bad file is never a reason to exit.
    fn reload(&mut self) {
        let snapshot = match source_document(&self.options, self.guile.as_ref()) {
            Ok(snapshot) => snapshot,
            Err(message) => {
                eprintln!("bibelot: {message}");

                return;
            }
        };

        // A shell's snapshot carries the generation it was written for; a
        // configuration this program evaluated is always generation 0, and every
        // read of it is the current one.
        if self.options.settings.is_file() && self.generation == Some(snapshot.generation) {
            return;
        }

        let theme = document::theme(self.guile.as_ref());

        // The saved drag positions are keyed on the settings file the user
        // wrote, not on the snapshot the shell handed us: a card placed before
        // this program existed keeps its place.  A snapshot that names no Scheme
        // file is keyed by the snapshot's own path, as it always was.
        let state = if snapshot.config.ends_with(".scm") {
            Path::new(&snapshot.config)
        } else {
            self.options.settings.as_path()
        };

        // `build` keeps the cards it already has when the configuration, the
        // material, the theme and the outputs are unchanged, so a save that
        // only moved the skin does not restart a note's file watch or a
        // player's MPRIS subscription.
        self.widgets.build(
            &self.application,
            &snapshot.cards,
            &snapshot.skin,
            &theme,
            state,
        );
        self.generation = Some(snapshot.generation);

        let source = if snapshot.whelk.is_empty() {
            "an unnamed writer".to_owned()
        } else {
            snapshot.whelk.clone()
        };

        eprintln!(
            "bibelot: generation {} ({source}) from {}: {} card(s)",
            snapshot.generation,
            snapshot.config,
            self.widgets.count()
        );
    }

    /// Act on one frame from the shell.  `Break` is the shell going away.
    fn handle(&mut self, message: Message) -> glib::ControlFlow {
        match message {
            Message::Connected => {
                eprintln!("bibelot: connected to the shell's bus");

                glib::ControlFlow::Continue
            }
            Message::Disconnected { reason, retry } => {
                eprintln!(
                    "bibelot: {reason}; trying again in {} ms",
                    retry.as_millis()
                );

                glib::ControlFlow::Continue
            }
            Message::Reply { id, result } => {
                // Nothing this program asks for is needed to draw a card, so a
                // refused request is a line in the log and not a state to
                // unwind.
                if let Err(error) = result {
                    eprintln!("bibelot: request {id} was refused: {error}");
                }

                glib::ControlFlow::Continue
            }
            Message::Event { name, .. } => match name.as_str() {
                "config-changed" => {
                    self.reload();

                    glib::ControlFlow::Continue
                }
                "widgets.toggle" => {
                    let visible = !self.widgets.visible();

                    self.widgets.set_visible(visible);

                    glib::ControlFlow::Continue
                }
                "widgets.show" => {
                    self.widgets.set_visible(true);

                    glib::ControlFlow::Continue
                }
                "widgets.hide" => {
                    self.widgets.set_visible(false);

                    glib::ControlFlow::Continue
                }
                "quit" => {
                    eprintln!("bibelot: the shell is going away");

                    self.application.quit();

                    glib::ControlFlow::Break
                }
                // A newer shell may name an event this program has never heard
                // of; ignoring it costs nothing and keeping the connection is
                // worth more than being strict about the vocabulary.
                _ => glib::ControlFlow::Continue,
            },
        }
    }
}

/// The command line, once it is known to be a run.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    /// The shell's socket.  `None` when no shell was named, which is the
    /// session's case: read the settings file and watch it.
    bus: Option<PathBuf>,
    /// The shell's snapshot.  It is only read when the file exists.
    settings: PathBuf,
    /// This program's own Scheme settings.
    config: PathBuf,
    print_cards: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Invocation {
    Run(Options),
    Version,
    Help,
}

/// Read the flags: the two a shell passes, the one a session passes, and the
/// three that answer a person.
fn parse_arguments(arguments: impl Iterator<Item = String>) -> Result<Invocation, String> {
    let mut arguments = arguments;
    let mut options = Options {
        bus: None,
        settings: runtime_directory().join("widgets.json"),
        config: settings::default_config_path(),
        print_cards: false,
    };

    while let Some(argument) = arguments.next() {
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
            None => (argument, None),
        };

        match name.as_str() {
            "--bus" | "--settings" | "--config" => {
                let value = match inline {
                    Some(value) if !value.is_empty() => value,
                    _ => arguments
                        .next()
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| format!("'{name}' needs a path"))?,
                };

                match name.as_str() {
                    "--bus" => options.bus = Some(PathBuf::from(value)),
                    "--settings" => options.settings = PathBuf::from(value),
                    _ => options.config = PathBuf::from(value),
                }
            }
            "--print-cards" => options.print_cards = true,
            "--version" | "-V" | "-v" => return Ok(Invocation::Version),
            "--help" | "-h" => return Ok(Invocation::Help),
            other => return Err(format!("unknown option '{other}'")),
        }
    }

    Ok(Invocation::Run(options))
}

/// The directory the shell keeps its socket and its snapshots in.  The three
/// spellings are the ones the shell itself tries, in the same order, so a card
/// program started by hand reads the same files the running shell wrote.
fn runtime_directory() -> PathBuf {
    if let Some(value) = std::env::var_os("WHELK_RUNTIME_DIR").filter(|value| !value.is_empty()) {
        return PathBuf::from(value);
    }

    if let Some(value) = std::env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty()) {
        return PathBuf::from(value).join("whelk");
    }

    let temporary = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));

    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let uid = unsafe { libc::geteuid() };

    temporary.join(format!("whelk-{uid}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Invocation, String> {
        parse_arguments(arguments.iter().map(|argument| (*argument).to_owned()))
    }

    fn options(argument: &[&str]) -> Options {
        match parse(argument) {
            Ok(Invocation::Run(options)) => options,
            other => panic!("{other:?} is not a run"),
        }
    }

    #[test]
    fn the_shells_two_flags_are_read_in_either_order_or_with_an_equals() {
        let run = options(&[
            "--bus",
            "/run/user/1000/whelk/bus.sock",
            "--settings",
            "/run/user/1000/whelk/widgets.json",
        ]);

        assert_eq!(
            run.bus.as_deref(),
            Some(Path::new("/run/user/1000/whelk/bus.sock"))
        );
        assert_eq!(
            run.settings,
            PathBuf::from("/run/user/1000/whelk/widgets.json")
        );

        let inline = options(&[
            "--settings=/run/user/1000/whelk/widgets.json",
            "--bus=/run/user/1000/whelk/bus.sock",
        ]);

        assert_eq!(inline, run);
    }

    #[test]
    fn a_session_passes_only_its_own_settings_file() {
        let run = options(&["--config", "/home/joe/.config/bibelot/settings.scm"]);

        assert_eq!(run.bus, None, "no socket is joined unless one is named");
        assert_eq!(
            run.config,
            PathBuf::from("/home/joe/.config/bibelot/settings.scm")
        );
        // The shell's snapshot keeps its default, which simply is not a file.
        assert_eq!(run.settings.file_name(), Some("widgets.json".as_ref()));
        assert!(!run.print_cards);
        assert_eq!(options(&[]).bus, None, "no flag at all is a run");
    }

    #[test]
    fn print_cards_is_a_flag_of_its_own() {
        assert!(options(&["--print-cards"]).print_cards);
        assert!(options(&["--print-cards", "--config=x.scm"]).print_cards);
        assert!(!options(&["--config=x.scm"]).print_cards);
    }

    #[test]
    fn the_questions_a_person_asks_are_answered() {
        assert_eq!(parse(&["--version"]), Ok(Invocation::Version));
        assert_eq!(parse(&["-V"]), Ok(Invocation::Version));
        assert_eq!(parse(&["--help"]), Ok(Invocation::Help));
        assert_eq!(parse(&["-h"]), Ok(Invocation::Help));
    }

    #[test]
    fn a_flag_that_needs_a_path_and_has_none_is_an_error_with_a_reason() {
        for flag in ["--bus", "--settings", "--config"] {
            let error = parse(&[flag]).expect_err("a flag with no value is an error");

            assert!(error.contains(flag), "{error}");
            assert!(parse(&[flag, ""]).is_err(), "an empty path is not a path");
        }

        assert!(parse(&["--nonsense"]).is_err());
    }

    #[test]
    fn the_option_values_are_rendered_the_way_a_settings_file_wrote_them() {
        assert_eq!(render(&SchemeValue::Integer(340)), "340");
        assert_eq!(render(&SchemeValue::Number(0.5)), "0.5");
        assert_eq!(render(&SchemeValue::Bool(true)), "true");
        assert_eq!(
            render(&SchemeValue::Text("Berlin".to_owned())),
            "\"Berlin\""
        );
        assert_eq!(render(&SchemeValue::Symbol("medium".to_owned())), "medium");
        assert_eq!(
            render(&SchemeValue::List(vec![SchemeValue::Text("a".to_owned())])),
            "(\"a\")"
        );
    }
}
