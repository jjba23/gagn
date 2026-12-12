// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The `gagn` program: the desktop cards as their own process.
//!
//! Nothing starts this program with a socket any more.  It reads its own Scheme
//! settings (`$XDG_CONFIG_HOME/gagn/settings.scm` by default), watches that
//! file, and so a save redraws the cards with nothing having to tell it:
//!
//! ```text
//! gagn --config ~/.config/gagn/settings.scm
//! ```
//!
//! A snapshot is still readable -- `--settings PATH` wins while that file
//! exists, because it is the same desktop with the user's GUI overrides applied
//! -- and `--print-cards` prints the decode without a display.
//!
//! The three things a shell used to say are local now.  A `SIGUSR1` flips the
//! cards, and `--toggle`, `--show` and `--hide` ask the gagn that is already
//! running to do the same over its own control socket
//! (`$XDG_RUNTIME_DIR/gagn/control.sock`, see [`gagn::control`]);
//! `SIGTERM` and `SIGINT` end the program, which exits 0.  None of them rewrites
//! the settings file: visibility is runtime state, and the file belongs to the
//! user.
//!
//! Two things are deliberately the program's own.  The state file that
//! remembers where a card was dragged belongs to the card engine, and the
//! `(gagn theme)` and `(gagn config)` modules are read here rather than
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

use gagn::control::{self, Verb};
use gagn::document::{self, Snapshot};
use gagn::guile::Guile;
use gagn::settings;
use gagn::skin::Skin;
use gagn::widgets::{self, SchemeValue};
use gagn::{Widgets, catalogue, theme};

/// The application id.  The cards are not an exported service -- a session
/// starts them with its own settings file and ends them with a signal -- but a
/// GTK application needs an id, and one that names this project is the honest
/// one.
const APPLICATION_ID: &str = "org.jointhefreeworld.gagn";

/// The signals this program answers: a flip, and a goodbye.
const SIGNALS: [libc::c_int; 3] = [libc::SIGUSR1, libc::SIGTERM, libc::SIGINT];

const USAGE: &str = "\
Usage: gagn [OPTIONS]

Floating desktop widget cards.  The cards are drawn from this program's own
Scheme settings, and a save of that file redraws them:

  --config FILE     this program's own Scheme settings
                    (default: $XDG_CONFIG_HOME/gagn/settings.scm)
  --settings FILE   read a snapshot instead, when one exists
                    (default: $XDG_RUNTIME_DIR/gagn/widgets.json)
  --print-cards     print the decoded cards and skin and exit, without a
                    display
  --check           check the cards against the widget catalogue; warnings are
                    listed, and errors exit non-zero
  --list-widgets    list every widget kind, its size and its cadence, and exit
  --gallery         list the kinds grouped by what they are for, and exit
  --describe-widget KIND
                    explain one kind and every option it reads, and exit
  --toggle          flip the cards of the running gagn and exit
  --show            show the cards of the running gagn and exit
  --hide            hide the cards of the running gagn and exit
  --widgets         list the cards the running gagn is drawing and exit
  --show-widget ID  show one card of the running gagn and exit
  --hide-widget ID  hide one card of the running gagn and exit
  --refresh-widget ID
                    read one card again and exit
  --reset-widget ID send one card back to its configured place and exit
  --show-all-widgets
                    clear every hide, show the desktop, and exit
  --version, -V     print the version and exit
  --help, -h        print this message and exit

The cards come from --settings when that file exists, from --config when it does
not, and from a desktop with no cards and the built-in skin when neither does.

--toggle, --show, --hide, --widgets, --show-widget, --hide-widget,
--refresh-widget, --reset-widget and --show-all-widgets find the running program
through $XDG_RUNTIME_DIR/gagn/control.sock and never touch the settings file;
when no gagn is running they say so and exit non-zero.  A running program also flips
its cards on SIGUSR1 and exits cleanly on SIGTERM or SIGINT.

The Scheme modules are found with $GAGN_SCHEME_DIR, beside the installed
binary, in the checkout of a debug build, and in /usr/share/guile/site/3.0.
";

fn main() -> ExitCode {
    let invocation = match parse_arguments(std::env::args().skip(1)) {
        Ok(invocation) => invocation,
        Err(error) => {
            eprintln!("gagn: {error}");
            eprint!("{USAGE}");

            return ExitCode::from(2);
        }
    };

    match invocation {
        Invocation::Version => {
            println!("gagn {}", gagn::VERSION);

            ExitCode::SUCCESS
        }
        Invocation::Help => {
            print!("{USAGE}");

            ExitCode::SUCCESS
        }
        Invocation::Control(verb) => ask_running(verb),
        Invocation::ListWidgets => {
            print!("{}", catalogue::table());

            ExitCode::SUCCESS
        }
        Invocation::Gallery => {
            print!("{}", catalogue::gallery());

            ExitCode::SUCCESS
        }
        Invocation::DescribeWidget(name) => match catalogue::describe(&name) {
            Ok(text) => {
                print!("{text}");

                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("gagn: {message}");

                ExitCode::from(2)
            }
        },
        Invocation::Run(options) => run(options),
    }
}

/// `--toggle`, `--show` and `--hide`: ask the program that is already running,
/// and exit non-zero when there is none.  Nothing here reads or writes a
/// settings file.
fn ask_running(verb: Verb) -> ExitCode {
    // A listing answers with a status line and one row per card; every other
    // verb answers with one line.
    if matches!(verb, Verb::Widgets) {
        return match control::ask_lines(&verb) {
            Ok(lines) => {
                let rows: Vec<&str> = lines.iter().skip(1).map(String::as_str).collect();

                if rows.is_empty() {
                    eprintln!("gagn: no widgets are up");
                }

                for row in rows {
                    println!("{row}");
                }

                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("gagn: {message}");

                ExitCode::FAILURE
            }
        };
    }

    let widget = verb.widget_id().map(str::to_owned);
    let show_all = matches!(verb, Verb::ShowAllWidgets);
    let asked_to_show = matches!(verb, Verb::ShowWidget(_));

    match control::ask(verb) {
        Ok(answer) => {
            let state = answer.strip_prefix("ok ").unwrap_or(&answer);

            match widget {
                Some(id) => {
                    println!("gagn: widget '{id}' {state}");

                    // Showing one card cannot show a desktop that is hidden;
                    // say so and name the two ways out, rather than exit 0
                    // after an action with no visible effect.
                    if asked_to_show && state == "hidden" {
                        eprintln!(
                            "gagn: the desktop is hidden; 'gagn --show' shows it, \
                             'gagn --show-all-widgets' shows every card"
                        );
                    }
                }
                None if show_all => println!("gagn: {state}"),
                None => println!("gagn: cards {state}"),
            }

            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("gagn: {message}");

            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> ExitCode {
    if options.check {
        let guile = start_guile();

        return match check_cards(&options, guile.as_ref()) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("gagn: {message}");

                ExitCode::FAILURE
            }
        };
    }

    if options.print_cards {
        let guile = start_guile();

        return match print_cards(&options, guile.as_ref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("gagn: {message}");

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
        eprintln!("gagn: {message}; a signal ends the cards the way it always did");
    } else {
        wait_for_signals();
    }

    let guile = start_guile();

    let application = gtk::Application::builder()
        .application_id(APPLICATION_ID)
        // Two gagns are two sets of cards, not one program with two faces.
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
    let status = application.run_with_args(&["gagn"]);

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
/// serves `(gagn config)` and `(gagn theme)`: a second runtime would be a
/// Guile-level error, and a configuration read through a different one would
/// see different module state.
fn start_guile() -> Option<Guile> {
    match Guile::init(&theme::scheme_paths()) {
        Ok(guile) => Some(guile),
        Err(error) => {
            eprintln!(
                "gagn: the Scheme modules are unavailable ({error}); \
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

    // `--check` and `--print-cards` are questions about a named file, so a
    // missing one is the answer: a checker that passes on a typo is worse than
    // no checker.  A run is different -- a session starts before its first
    // snapshot is written -- so a named path there is a loud fallback.
    let inspecting = options.check || options.print_cards;

    if options.settings_named {
        if inspecting {
            return Err(format!("{} is not a file", options.settings.display()));
        }

        eprintln!(
            "gagn: {} is not a file; reading {}",
            options.settings.display(),
            options.config.display()
        );
    }

    if !options.config.is_file() {
        if options.config_named {
            if inspecting {
                return Err(format!("{} is not a file", options.config.display()));
            }

            eprintln!(
                "gagn: {} is not a file; drawing an empty desktop until it appears",
                options.config.display()
            );
        }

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
    let ids = widgets::unique_ids(&snapshot.cards);

    println!(
        "gagn {} · {}",
        gagn::VERSION,
        source_label(options, &snapshot)
    );
    println!("{}", skin_line(&snapshot.skin));
    println!("{} card(s)", snapshot.cards.len());

    for (index, card) in snapshot.cards.iter().enumerate() {
        println!("{}", catalogue::card_line(card, index, &ids[index]));

        for (key, value) in &card.spec.options {
            println!("    {key} = {}", render(value));
        }
    }

    for note in &snapshot.notes {
        eprintln!("gagn: {}", note.line());
    }

    Ok(())
}

/// The file a decoded snapshot came from, for a header line.  A
/// `widgets.json` need not carry its own path, so the path this invocation read
/// is the honest answer when it does not.
fn source_label(options: &Options, snapshot: &Snapshot) -> String {
    if !snapshot.config.is_empty() {
        return snapshot.config.clone();
    }

    if options.settings.is_file() {
        options.settings.display().to_string()
    } else {
        options.config.display().to_string()
    }
}

/// The `--check` half: the decoded cards, what the catalogue thinks of them,
/// and an exit code a script can trust.
///
/// A warning is a value the card ignores or clamps and still draws; an error is
/// a desktop that cannot be what the file asked for: an unknown kind, two cards
/// sharing one id, a dropped widget row, or a skin that is not an alist.  Only
/// the errors fail the command, so a settings file with a favourite typo in it
/// is still a file worth drawing.
fn check_cards(options: &Options, guile: Option<&Guile>) -> Result<ExitCode, String> {
    let snapshot = source_document(options, guile)?;
    let ids = widgets::unique_ids(&snapshot.cards);
    let issues = catalogue::check(&snapshot.cards);

    println!(
        "gagn {} · {}",
        gagn::VERSION,
        source_label(options, &snapshot)
    );

    for (index, card) in snapshot.cards.iter().enumerate() {
        println!("{}", catalogue::card_line(card, index, &ids[index]));
    }

    println!("{} card(s)", snapshot.cards.len());

    for note in &snapshot.notes {
        println!("{}", note.line());
    }

    for issue in &issues {
        println!("{}", issue.line());
    }

    let issue_errors = issues
        .iter()
        .filter(|issue| issue.severity == catalogue::Severity::Error)
        .count();
    let note_errors = snapshot.notes.iter().filter(|note| note.error).count();
    let errors = issue_errors + note_errors;
    let warnings = (issues.len() - issue_errors) + (snapshot.notes.len() - note_errors);

    if issues.is_empty() && snapshot.notes.is_empty() {
        println!("no problems found");
    } else {
        println!("{errors} error(s), {warnings} warning(s)");
    }

    Ok(if errors > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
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
    /// on.  `None` when another gagn already owns it, which is no reason to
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
                        "gagn: cannot watch {}: {error}; a save needs a restart",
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
    /// where the cards live.  A second gagn finds the first one's socket and
    /// says so; it keeps drawing its own cards either way.
    fn listen(surface: &Rc<RefCell<Self>>) {
        let context = glib::MainContext::default();
        let server = control::Server::bind(move |request| {
            context.invoke(move || {
                let Some(surface) = current() else {
                    request.answer("error gagn is going away");

                    return;
                };

                surface.borrow_mut().answer(request);
            });
        });

        match server {
            Ok(server) => {
                eprintln!("gagn: control socket at {}", server.path().display());

                let state = surface.borrow();

                *state.socket.borrow_mut() = Some(server.path().to_owned());
                *state.control.borrow_mut() = Some(server);
            }
            Err(message) => eprintln!("gagn: {message}"),
        }
    }

    /// One verb, answered: the cards move and nothing is written anywhere,
    /// except a widget's own visibility, which is state the next run reads.
    fn answer(&mut self, request: control::Request) {
        let verb = request.verb().clone();

        if matches!(verb, Verb::Widgets) {
            let summaries = self.widgets.summaries();
            let mut answer = format!("ok {}", summaries.len());

            for summary in &summaries {
                answer.push('\n');
                answer.push_str(&summary.line());
            }

            request.answer(answer);

            return;
        }

        if matches!(verb, Verb::ShowAllWidgets) {
            let count = self.widgets.show_all_widgets();
            let state = format!("{count} widget(s) shown");

            eprintln!("gagn: {state}");
            request.answer(format!("ok {state}"));

            return;
        }

        let widget = match &verb {
            Verb::ShowWidget(id) => Some((self.widgets.set_widget_visible(id, true), None)),
            Verb::HideWidget(id) => Some((self.widgets.set_widget_visible(id, false), None)),
            Verb::RefreshWidget(id) => Some((self.widgets.refresh_widget(id), Some("refreshed"))),
            Verb::ResetWidget(id) => Some((self.widgets.reset_widget(id), Some("reset"))),
            Verb::Toggle | Verb::Show | Verb::Hide | Verb::Widgets | Verb::ShowAllWidgets => None,
        };

        if let Some((outcome, action)) = widget {
            match outcome {
                Ok(summary) => {
                    // A show or hide of a card says what the card is now, not
                    // what the verb asked for: a hidden desktop keeps a shown
                    // card hidden, and the answer has to admit it.
                    let state = action.unwrap_or(if summary.visible { "shown" } else { "hidden" });

                    eprintln!("gagn: '{}' {state}", summary.id);
                    request.answer(format!("ok {state}"));
                }
                Err(message) => request.answer(format!("error {message}")),
            }

            return;
        }

        let state = match verb.visibility() {
            Some(visible) => self.set_visible(visible),
            None => self.toggle_visibility(),
        };

        request.answer(format!("ok {state}"));
    }

    /// Hide or show every card without rebuilding any of them.
    fn set_visible(&mut self, visible: bool) -> &'static str {
        self.widgets.set_visible(visible);

        let state = if visible { "shown" } else { "hidden" };

        eprintln!("gagn: the cards are {state}");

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
                eprintln!("gagn: {message}");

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
            "gagn: generation {} ({source}) from {}: {} card(s)",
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
        .name("gagn-signals".to_owned())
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
            "gagn: the signal thread could not start ({error}); \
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
        eprintln!("gagn: signal {signal}: the cards are going away");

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
    check: bool,
    /// Whether the path was this invocation's word or the default one.  A
    /// named file that is missing is a typo; a default one that is missing is
    /// a first run.
    config_named: bool,
    settings_named: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Invocation {
    Run(Options),
    /// `--toggle`, `--show`, `--hide`, `--widgets` and the per-widget verbs: a
    /// verb for the program that is running.
    Control(Verb),
    /// `--list-widgets`: every kind in the catalogue, with no display.
    ListWidgets,
    /// `--gallery`: the same catalogue grouped by what each kind is for, the
    /// way a desktop's gadget gallery files its toys.
    Gallery,
    /// `--describe-widget KIND`: one kind and its options, with no display.
    DescribeWidget(String),
    Version,
    Help,
}

/// Read the value a flag names, inline (`--config=FILE`) or after it.
fn named_value(
    name: &str,
    inline: Option<String>,
    arguments: &mut impl Iterator<Item = String>,
) -> Result<String, String> {
    match inline {
        Some(value) if !value.is_empty() => Ok(value),
        _ => arguments
            .next()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("'{name}' needs a value")),
    }
}

/// Read the flags: the two that name a file, the catalogue's own questions, the
/// verbs that ask the running program for something, and the three that answer
/// a person.
fn parse_arguments(arguments: impl Iterator<Item = String>) -> Result<Invocation, String> {
    let mut arguments = arguments;
    let mut options = Options {
        settings: control::runtime_directory().join("widgets.json"),
        config: settings::default_config_path(),
        print_cards: false,
        check: false,
        config_named: false,
        settings_named: false,
    };

    while let Some(argument) = arguments.next() {
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
            None => (argument, None),
        };

        match name.as_str() {
            "--settings" | "--config" => {
                let value = named_value(&name, inline, &mut arguments)?;

                if name == "--settings" {
                    options.settings = PathBuf::from(value);
                    options.settings_named = true;
                } else {
                    options.config = PathBuf::from(value);
                    options.config_named = true;
                }
            }
            "--show-widget" | "--hide-widget" | "--refresh-widget" | "--reset-widget" => {
                let value = named_value(&name, inline, &mut arguments)?;
                let verb = match name.as_str() {
                    "--show-widget" => Verb::ShowWidget(value),
                    "--hide-widget" => Verb::HideWidget(value),
                    "--refresh-widget" => Verb::RefreshWidget(value),
                    _ => Verb::ResetWidget(value),
                };

                return Ok(Invocation::Control(verb));
            }
            "--describe-widget" => {
                return Ok(Invocation::DescribeWidget(named_value(
                    &name,
                    inline,
                    &mut arguments,
                )?));
            }
            "--toggle" | "--show" | "--hide" | "--widgets" | "--show-all-widgets" => {
                if inline.is_some() {
                    return Err(format!("'{name}' takes no value"));
                }

                let verb = match name.as_str() {
                    "--toggle" => Verb::Toggle,
                    "--show" => Verb::Show,
                    "--hide" => Verb::Hide,
                    "--show-all-widgets" => Verb::ShowAllWidgets,
                    _ => Verb::Widgets,
                };

                return Ok(Invocation::Control(verb));
            }
            "--list-widgets" => {
                if inline.is_some() {
                    return Err(format!("'{name}' takes no value"));
                }

                return Ok(Invocation::ListWidgets);
            }
            "--gallery" => {
                if inline.is_some() {
                    return Err(format!("'{name}' takes no value"));
                }

                return Ok(Invocation::Gallery);
            }
            "--print-cards" => options.print_cards = true,
            "--check" => options.check = true,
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
        let run = options(&["--config", "/home/joe/.config/gagn/settings.scm"]);

        assert_eq!(
            run.config,
            PathBuf::from("/home/joe/.config/gagn/settings.scm")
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
            "/run/user/1000/gagn/widgets.json",
            "--config",
            "/home/joe/.config/gagn/settings.scm",
        ]);

        assert_eq!(
            run.settings,
            PathBuf::from("/run/user/1000/gagn/widgets.json")
        );
        assert_eq!(
            run.config,
            PathBuf::from("/home/joe/.config/gagn/settings.scm")
        );

        let inline = options(&[
            "--config=/home/joe/.config/gagn/settings.scm",
            "--settings=/run/user/1000/gagn/widgets.json",
        ]);

        assert_eq!(inline, run);
    }

    #[test]
    fn print_cards_is_a_flag_of_its_own() {
        assert!(options(&["--print-cards"]).print_cards);
        assert!(options(&["--print-cards", "--config=x.scm"]).print_cards);
        assert!(!options(&["--config=x.scm"]).print_cards);
        assert!(!options(&["--check"]).print_cards);
    }

    #[test]
    fn check_is_a_flag_of_its_own() {
        assert!(options(&["--check"]).check);
        assert!(options(&["--check", "--config=x.scm"]).check);
        assert!(!options(&["--print-cards"]).check);
        assert!(!options(&["--config=x.scm"]).check);
    }

    #[test]
    fn the_catalogue_questions_need_no_display_or_settings_file() {
        assert_eq!(parse(&["--list-widgets"]), Ok(Invocation::ListWidgets));
        assert_eq!(parse(&["--gallery"]), Ok(Invocation::Gallery));
        assert_eq!(
            parse(&["--describe-widget", "clock"]),
            Ok(Invocation::DescribeWidget("clock".to_owned()))
        );
        assert_eq!(
            parse(&["--describe-widget=now-playing"]),
            Ok(Invocation::DescribeWidget("now-playing".to_owned()))
        );
        assert!(parse(&["--describe-widget"]).is_err());
        assert!(parse(&["--list-widgets=all"]).is_err());
        assert!(parse(&["--gallery=all"]).is_err());
    }

    #[test]
    fn the_widget_verbs_carry_the_id_they_name() {
        assert_eq!(
            parse(&["--show-widget", "clock-1"]),
            Ok(Invocation::Control(Verb::ShowWidget("clock-1".to_owned())))
        );
        assert_eq!(
            parse(&["--hide-widget=notes"]),
            Ok(Invocation::Control(Verb::HideWidget("notes".to_owned())))
        );
        assert_eq!(
            parse(&["--refresh-widget", "clock-1"]),
            Ok(Invocation::Control(Verb::RefreshWidget(
                "clock-1".to_owned()
            )))
        );
        assert_eq!(
            parse(&["--reset-widget=clock-1"]),
            Ok(Invocation::Control(Verb::ResetWidget("clock-1".to_owned())))
        );
        assert_eq!(
            parse(&["--show-all-widgets"]),
            Ok(Invocation::Control(Verb::ShowAllWidgets))
        );
        assert!(parse(&["--show-widget"]).is_err());
        assert!(parse(&["--hide-widget", ""]).is_err());
    }

    #[test]
    fn the_three_verbs_are_not_a_run() {
        assert_eq!(parse(&["--toggle"]), Ok(Invocation::Control(Verb::Toggle)));
        assert_eq!(parse(&["--show"]), Ok(Invocation::Control(Verb::Show)));
        assert_eq!(parse(&["--hide"]), Ok(Invocation::Control(Verb::Hide)));
        assert_eq!(
            parse(&["--widgets"]),
            Ok(Invocation::Control(Verb::Widgets))
        );
        assert!(parse(&["--widgets=all"]).is_err());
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
        for flag in [
            "--settings",
            "--config",
            "--show-widget",
            "--hide-widget",
            "--refresh-widget",
            "--reset-widget",
            "--describe-widget",
        ] {
            let error = parse(&[flag]).expect_err("a flag with no value is an error");

            assert!(error.contains(flag), "{error}");
            assert!(parse(&[flag, ""]).is_err(), "an empty value is not a value");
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
