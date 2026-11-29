// bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The `bibelot` program: the desktop cards as their own process.
//!
//! Nothing starts this program with a socket any more.  It reads its own Scheme
//! settings (`$XDG_CONFIG_HOME/bibelot/settings.scm` by default), watches that
//! file, and so a save redraws the cards with nothing having to tell it:
//!
//! ```text
//! bibelot --config ~/.config/bibelot/settings.scm
//! ```
//!
//! A snapshot is still readable -- `--settings PATH` wins while that file
//! exists, because it is the same desktop with the user's GUI overrides applied
//! -- and `--print-cards` prints the decode without a display.
//!
//! The three things a shell used to say are local now.  A `SIGUSR1` flips the
//! cards, and `--toggle`, `--show` and `--hide` ask the bibelot that is already
//! running to do the same over its own control socket
//! (`$XDG_RUNTIME_DIR/bibelot/control.sock`, see [`bibelot::control`]);
//! `SIGTERM` and `SIGINT` end the program, which exits 0.  None of them rewrites
//! the settings file: visibility is runtime state, and the file belongs to the
//! user.
//!
//! Two things are deliberately the program's own.  The state file that
//! remembers where a card was dragged belongs to the card engine, and the
//! `(bibelot theme)` and `(bibelot config)` modules are read here rather than
//! by a host, because the cards and their rhythm are nobody else's business.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::{Rc, Weak};

use gtk4 as gtk;

use gtk::gio;
use gtk::gio::prelude::ApplicationExtManual;
use gtk::glib;
use gtk::prelude::*;

use bibelot::control::{self, Verb};
use bibelot::document::{self, Snapshot};
use bibelot::guile::Guile;
use bibelot::settings;
use bibelot::skin::Skin;
use bibelot::widgets::SchemeValue;
use bibelot::{Widgets, theme};

/// The application id.  The cards are not an exported service -- a session
/// starts them with its own settings file and ends them with a signal -- but a
/// GTK application needs an id, and one that names this project is the honest
/// one.
const APPLICATION_ID: &str = "org.jointhefreeworld.bibelot";

/// The signals this program answers: a flip, and a goodbye.
const SIGNALS: [libc::c_int; 3] = [libc::SIGUSR1, libc::SIGTERM, libc::SIGINT];

const USAGE: &str = "\
Usage: bibelot [OPTIONS]

Floating desktop widget cards.  The cards are drawn from this program's own
Scheme settings, and a save of that file redraws them:

  --config FILE     this program's own Scheme settings
                    (default: $XDG_CONFIG_HOME/bibelot/settings.scm)
  --settings FILE   read a snapshot instead, when one exists
                    (default: $XDG_RUNTIME_DIR/bibelot/widgets.json)
  --print-cards     print the decoded cards and skin and exit, without a
                    display
  --toggle          flip the cards of the bibelot that is running and exit
  --show            show the cards of the running bibelot and exit
  --hide            hide the cards of the running bibelot and exit
  --version, -V     print the version and exit
  --help, -h        print this message and exit

The cards come from --settings when that file exists, from --config when it does
not, and from a desktop with no cards and the built-in skin when neither does.

--toggle, --show and --hide find the running program through
$XDG_RUNTIME_DIR/bibelot/control.sock and never touch the settings file; when no
bibelot is running they say so and exit non-zero.  A running program also flips
its cards on SIGUSR1 and exits cleanly on SIGTERM or SIGINT.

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
        Invocation::Control(verb) => ask_running(verb),
        Invocation::Run(options) => run(options),
    }
}

/// `--toggle`, `--show` and `--hide`: ask the program that is already running,
/// and exit non-zero when there is none.  Nothing here reads or writes a
/// settings file.
fn ask_running(verb: Verb) -> ExitCode {
    match control::ask(verb) {
        Ok(answer) => {
            let state = answer.strip_prefix("ok ").unwrap_or(&answer);

            println!("bibelot: cards {state}");

            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("bibelot: {message}");

            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> ExitCode {
    if options.print_cards {
        let guile = start_guile();

        return match print_cards(&options, guile.as_ref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("bibelot: {message}");

                ExitCode::FAILURE
            }
        };
    }

    // A desktop that must keep drawing through a save cannot let SIGTERM's
    // default action end it from under a paint.  The three signals are blocked
    // here -- before Guile, GTK or anything else starts a thread -- so every
    // thread inherits the block and the waiter below is the only one that ever
    // sees them.
    if let Err(message) = block_signals() {
        eprintln!("bibelot: {message}; a signal ends the cards the way it always did");
    } else {
        wait_for_signals();
    }

    let guile = start_guile();

    let application = gtk::Application::builder()
        .application_id(APPLICATION_ID)
        // Two bibelots are two sets of cards, not one program with two faces.
        // A verb reaches the first one through its control socket, so the second
        // has to run on its own to say that the socket is taken -- and a desktop
        // with two monitors and two settings files is allowed.
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    // The socket this run binds, so it can be unlinked after the loop: the
    // bound path is known only once a surface has started.
    let socket = Rc::new(RefCell::new(None::<PathBuf>));
    let surface = Rc::new(RefCell::new(Surface::new(
        &application,
        options,
        guile,
        Rc::clone(&socket),
    )));
    let started = Rc::new(Cell::new(false));

    // The control socket's thread and the signal thread both act on the cards,
    // and neither can hold an `Rc`: they marshal onto the main loop and look
    // the surface up here.
    install_current(&surface);

    application.connect_activate(move |_| {
        // The program parses its own flags, so the only thing that can activate
        // it twice is GTK itself; a second pass would build every card again.
        if started.replace(true) {
            return;
        }

        Surface::start(&surface);
    });

    // GTK is given a name and nothing else: handed the real argv it would try
    // to read `--config` as one of its own options and fail.
    let status = application.run_with_args(&["bibelot"]);

    // A card's window holds the application, which holds the callback that
    // holds the cards, so the objects outlive `run` and their own `Drop` never
    // gets to unlink the socket.  Doing it here is what tells the next
    // `--toggle` that nothing is running.
    if let Some(path) = socket.borrow().as_ref() {
        let _ = std::fs::remove_file(path);
    }

    status.into()
}

/// The one Guile runtime, started on the main thread.
///
/// Guile is global and thread-affine, so there is exactly one runtime in a
/// process and it starts before the first card is built.  The same handle
/// serves `(bibelot config)` and `(bibelot theme)`: a second runtime would be a
/// Guile-level error, and a configuration read through a different one would
/// see different module state.
fn start_guile() -> Option<Guile> {
    match Guile::init(&theme::scheme_paths()) {
        Ok(guile) => Some(guile),
        Err(error) => {
            eprintln!(
                "bibelot: the Scheme modules are unavailable ({error}); \
                 a snapshot still draws, and the cards use the built-in theme"
            );

            None
        }
    }
}

/// The cards, read from whichever source this invocation has.
///
/// The order is the contract: a snapshot wins while it exists, because whoever
/// wrote one evaluated the same settings and applied the user's GUI overrides
/// to them; then this program's own settings; then a desktop with nothing on
/// it, which is what a first run looks like.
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

/// The program's state: the cards it is drawing and the socket it answers on.
struct Surface {
    application: gtk::Application,
    /// Everything this run was asked for, kept whole so a reload re-reads the
    /// same sources a start would.
    options: Options,
    /// The per-user socket `--toggle`, `--show` and `--hide` reach this program
    /// on.  `None` when another bibelot already owns it, which is no reason to
    /// stop drawing these cards.
    control: RefCell<Option<control::Server>>,
    /// The path [`Surface::control`] bound, shared with the program so it can be
    /// unlinked when the loop ends.
    socket: Rc<RefCell<Option<PathBuf>>>,
    widgets: Widgets,
    /// The one Guile runtime, when it started.  It serves the cards *and* the
    /// theme; `None` means a snapshot is still readable and Scheme is not.
    guile: Option<Guile>,
    /// The generation the cards on screen were built from.  A snapshot naming
    /// the generation already drawn asks for nothing.
    generation: Option<u64>,
    /// The settings file's own watch, so a save redraws the cards without
    /// anything to announce it.  Dropping the monitor stops the watch.
    config_watch: RefCell<Option<(gio::FileMonitor, glib::SignalHandlerId)>>,
    /// Keeps the application alive while it has no window.  A hidden card set,
    /// or a snapshot with no cards in it, still has a card program, and showing
    /// the cards again must not have to start one.
    _hold: gio::ApplicationHoldGuard,
}

impl Surface {
    fn new(
        application: &gtk::Application,
        options: Options,
        guile: Option<Guile>,
        socket: Rc<RefCell<Option<PathBuf>>>,
    ) -> Self {
        Self {
            application: application.clone(),
            options,
            control: RefCell::new(None),
            socket,
            widgets: Widgets::new(),
            guile,
            generation: None,
            config_watch: RefCell::new(None),
            _hold: application.hold(),
        }
    }

    /// Draw the first cards, watch the settings file, and answer the verbs.
    fn start(surface: &Rc<RefCell<Self>>) {
        surface.borrow_mut().reload();
        Self::watch_config(surface);
        Self::listen(surface);
    }

    /// Reload when the settings file changes.  The watch is on the file, not on
    /// its directory: an editor that renames a temporary file over it still
    /// lands as a change to the file itself.  A file that did not exist when
    /// the program started is found at the next reload, or at the next start.
    ///
    /// This is the only reload path: nothing else tells this program that its
    /// configuration moved.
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

    /// Open the per-user control socket and answer every verb on the main loop,
    /// where the cards live.  A second bibelot finds the first one's socket and
    /// says so; it keeps drawing its own cards either way.
    fn listen(surface: &Rc<RefCell<Self>>) {
        let context = glib::MainContext::default();
        let server = control::Server::bind(move |request| {
            context.invoke(move || {
                let Some(surface) = current() else {
                    request.answer("error bibelot is going away");

                    return;
                };

                surface.borrow_mut().answer(request);
            });
        });

        match server {
            Ok(server) => {
                eprintln!("bibelot: control socket at {}", server.path().display());

                let state = surface.borrow();

                *state.socket.borrow_mut() = Some(server.path().to_owned());
                *state.control.borrow_mut() = Some(server);
            }
            Err(message) => eprintln!("bibelot: {message}"),
        }
    }

    /// One verb, answered: the cards move and nothing is written anywhere.
    fn answer(&mut self, request: control::Request) {
        let state = match request.verb().visibility() {
            Some(visible) => self.set_visible(visible),
            None => self.toggle_visibility(),
        };

        request.answer(format!("ok {state}"));
    }

    /// Hide or show every card without rebuilding any of them.
    fn set_visible(&mut self, visible: bool) -> &'static str {
        self.widgets.set_visible(visible);

        let state = if visible { "shown" } else { "hidden" };

        eprintln!("bibelot: the cards are {state}");

        state
    }

    /// What `SIGUSR1` and `--toggle` ask for.
    fn toggle_visibility(&mut self) -> &'static str {
        let visible = !self.widgets.visible();

        self.set_visible(visible)
    }

    /// Read the cards' source and put the cards it asks for on the desktop.
    ///
    /// A file that is not there, or one this program refuses, is reported and
    /// the cards already on screen stay; a save of the settings file is its own
    /// retry, so a bad file is never a reason to exit.
    fn reload(&mut self) {
        let snapshot = match source_document(&self.options, self.guile.as_ref()) {
            Ok(snapshot) => snapshot,
            Err(message) => {
                eprintln!("bibelot: {message}");

                return;
            }
        };

        // A snapshot carries the generation it was written for; a configuration
        // this program evaluated is always generation 0, and every read of it
        // is the current one.
        if self.options.settings.is_file() && self.generation == Some(snapshot.generation) {
            return;
        }

        let theme = document::theme(self.guile.as_ref());

        // The saved drag positions are keyed on the settings file the user
        // wrote, not on the snapshot: a card placed before this program existed
        // keeps its place.  A snapshot that names no Scheme file is keyed by the
        // snapshot's own path, as it always was.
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
}

thread_local! {
    /// The cards the control socket and the signals act on.  Neither the accept
    /// thread nor the signal thread can hold an `Rc`, so both marshal onto the
    /// main loop and look the surface up here.
    static CURRENT: RefCell<Option<Weak<RefCell<Surface>>>> = const { RefCell::new(None) };
}

fn install_current(surface: &Rc<RefCell<Surface>>) {
    CURRENT.with(|current| *current.borrow_mut() = Some(Rc::downgrade(surface)));
}

fn current() -> Option<Rc<RefCell<Surface>>> {
    CURRENT.with(|current| current.borrow().as_ref().and_then(Weak::upgrade))
}

/// The set of signals this program answers.
fn signal_set() -> libc::sigset_t {
    // SAFETY: `sigemptyset` and `sigaddset` initialize only the set they are
    // given, and every member of [`SIGNALS`] is a valid signal number.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();

        libc::sigemptyset(&mut set);

        for signal in SIGNALS {
            libc::sigaddset(&mut set, signal);
        }

        set
    }
}

/// Block [`SIGNALS`] in this thread, and so in every thread it later starts.
fn block_signals() -> Result<(), String> {
    let set = signal_set();
    // SAFETY: `set` is initialized and live; the previous mask is not asked
    // for, so nothing is written through a pointer.
    let failure = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) };

    if failure == 0 {
        Ok(())
    } else {
        Err(format!(
            "the signals could not be blocked (error {failure})"
        ))
    }
}

/// Wait for one of [`SIGNALS`] and hand it to the main loop.
///
/// Waiting is a thread of its own because a signal handler may only touch an
/// atomic and the cards must move on the main loop.  `sigwait` is what lets the
/// handler be ordinary code: nothing runs in the signal's own context, so
/// nothing here has to be async-signal-safe.
fn wait_for_signals() {
    let spawned = std::thread::Builder::new()
        .name("bibelot-signals".to_owned())
        .spawn(|| {
            let set = signal_set();

            loop {
                let mut signal: libc::c_int = 0;

                // SAFETY: `sigwait` writes one signal number into `signal` and
                // reads the set it is given; both live for the whole loop.
                if unsafe { libc::sigwait(&set, &mut signal) } != 0 {
                    continue;
                }

                // An idle callback is the one thing this thread may ask of the
                // main loop, and the only place the cards may move.
                glib::idle_add_once(move || deliver(signal));
            }
        });

    if let Err(error) = spawned {
        let set = signal_set();

        eprintln!(
            "bibelot: the signal thread could not start ({error}); \
             SIGTERM ends the cards the way it always did"
        );

        // SAFETY: `set` is the set `block_signals` filled, and unblocking it in
        // this thread is what puts the default action back.
        unsafe {
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        }
    }
}

/// Act on a signal that arrived: flip the cards, or go away.
fn deliver(signal: libc::c_int) {
    let Some(surface) = current() else {
        return;
    };

    if signal == libc::SIGUSR1 {
        surface.borrow_mut().toggle_visibility();
    } else {
        eprintln!("bibelot: signal {signal}: the cards are going away");

        surface.borrow().application.quit();
    }
}

/// The command line, once it is known to be a run.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    /// The snapshot to draw, if one exists.  A session has none.
    settings: PathBuf,
    /// This program's own Scheme settings.
    config: PathBuf,
    print_cards: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Invocation {
    Run(Options),
    /// `--toggle`, `--show` or `--hide`: a verb for the program that is running.
    Control(Verb),
    Version,
    Help,
}

/// Read the flags: the two that name a file, the three that ask the running
/// program for something, and the three that answer a person.
fn parse_arguments(arguments: impl Iterator<Item = String>) -> Result<Invocation, String> {
    let mut arguments = arguments;
    let mut options = Options {
        settings: control::runtime_directory().join("widgets.json"),
        config: settings::default_config_path(),
        print_cards: false,
    };

    while let Some(argument) = arguments.next() {
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
            None => (argument, None),
        };

        match name.as_str() {
            "--settings" | "--config" => {
                let value = match inline {
                    Some(value) if !value.is_empty() => value,
                    _ => arguments
                        .next()
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| format!("'{name}' needs a path"))?,
                };

                if name == "--settings" {
                    options.settings = PathBuf::from(value);
                } else {
                    options.config = PathBuf::from(value);
                }
            }
            "--toggle" | "--show" | "--hide" => {
                if inline.is_some() {
                    return Err(format!("'{name}' takes no value"));
                }

                let verb = match name.as_str() {
                    "--toggle" => Verb::Toggle,
                    "--show" => Verb::Show,
                    _ => Verb::Hide,
                };

                return Ok(Invocation::Control(verb));
            }
            "--print-cards" => options.print_cards = true,
            "--version" | "-V" | "-v" => return Ok(Invocation::Version),
            "--help" | "-h" => return Ok(Invocation::Help),
            other => return Err(format!("unknown option '{other}'")),
        }
    }

    Ok(Invocation::Run(options))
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
    fn a_session_reads_its_own_settings_file() {
        let run = options(&["--config", "/home/joe/.config/bibelot/settings.scm"]);

        assert_eq!(
            run.config,
            PathBuf::from("/home/joe/.config/bibelot/settings.scm")
        );
        // The snapshot keeps its default, which simply is not a file.
        assert_eq!(run.settings.file_name(), Some("widgets.json".as_ref()));
        assert!(!run.print_cards);

        let nothing = options(&[]);

        assert_eq!(nothing.config, settings::default_config_path());
        assert_eq!(nothing.settings, run.settings);
    }

    #[test]
    fn the_snapshot_and_the_settings_file_are_read_in_either_order_or_with_an_equals() {
        let run = options(&[
            "--settings",
            "/run/user/1000/bibelot/widgets.json",
            "--config",
            "/home/joe/.config/bibelot/settings.scm",
        ]);

        assert_eq!(
            run.settings,
            PathBuf::from("/run/user/1000/bibelot/widgets.json")
        );
        assert_eq!(
            run.config,
            PathBuf::from("/home/joe/.config/bibelot/settings.scm")
        );

        let inline = options(&[
            "--config=/home/joe/.config/bibelot/settings.scm",
            "--settings=/run/user/1000/bibelot/widgets.json",
        ]);

        assert_eq!(inline, run);
    }

    #[test]
    fn print_cards_is_a_flag_of_its_own() {
        assert!(options(&["--print-cards"]).print_cards);
        assert!(options(&["--print-cards", "--config=x.scm"]).print_cards);
        assert!(!options(&["--config=x.scm"]).print_cards);
    }

    #[test]
    fn the_three_verbs_are_not_a_run() {
        assert_eq!(parse(&["--toggle"]), Ok(Invocation::Control(Verb::Toggle)));
        assert_eq!(parse(&["--show"]), Ok(Invocation::Control(Verb::Show)));
        assert_eq!(parse(&["--hide"]), Ok(Invocation::Control(Verb::Hide)));
        // A verb is the whole invocation: the flags before it are read and the
        // ones after it are not, and a verb never draws a card.
        assert_eq!(
            parse(&["--config", "/nowhere.scm", "--toggle"]),
            Ok(Invocation::Control(Verb::Toggle))
        );
        assert!(parse(&["--toggle=yes"]).is_err(), "a verb takes no value");
        assert!(parse(&["--wiggle"]).is_err(), "a verb is not invented");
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
        for flag in ["--settings", "--config"] {
            let error = parse(&[flag]).expect_err("a flag with no value is an error");

            assert!(error.contains(flag), "{error}");
            assert!(parse(&[flag, ""]).is_err(), "an empty path is not a path");
        }

        assert!(parse(&["--nonsense"]).is_err());
        assert!(parse(&["--bus", "/run/user/1000/whelk/bus.sock"]).is_err());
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
