// gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The control socket a running gagn answers on.
//!
//! There is no shell to say `widgets.toggle` any more, so the cards are hidden
//! and shown by a signal or by a verb: `gagn --toggle`, `--show` and
//! `--hide` are what a keybinding or a menu calls, and none of them may rewrite
//! the user's Scheme file.  A card can also be asked about on its own --
//! `--widgets` lists what is up, and `--show-widget`/`--hide-widget` move one
//! card -- because a desktop of six cards is not one switch.  The running
//! program therefore listens on a small Unix domain socket in the session's
//! runtime directory (`$XDG_RUNTIME_DIR/gagn/control.sock`) and speaks one
//! line each way, with a listing as a status line and one row per widget:
//!
//! ```text
//! -> toggle
//! <- ok shown
//! <- ok hidden
//! <- error <reason>
//! -> show-widget clock-1
//! <- ok shown
//! -> refresh-widget clock-1
//! <- ok refreshed
//! -> widgets
//! <- ok 2
//! <- clock-1  clock  Clock  shown  40,64  220x240
//! ```
//!
//! The socket lives in a `0700` directory, is mode `0600`, and the peer uid of
//! every connection is checked with `SO_PEERCRED`, so another user on the same
//! machine cannot hide the desktop.  The listener is a blocking accept loop on
//! a thread of its own; the work happens on the GLib main loop, because that is
//! where the cards live.  The settings file is never written back.  A global
//! toggle, show or hide is runtime state that a restart resets; a per-widget
//! hide is that card's own state, so it is stored in the state file beside its
//! position and cleared by `show-widget` or `show-all-widgets`.
//!
//! A verb with no gagn running is an error the caller reports, not a
//! connection retried: a keybinding that did nothing is worse than one that
//! says so.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

/// How long a client waits for the running program's answer before giving up.
/// A verb is one line of work; a program that needs longer is one that is gone.
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a connection may stay silent before it is closed.  A keybinding
/// that connects and says nothing must not hold the accept loop.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);

/// The verbs this program answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verb {
    /// Flip the cards, leaving the settings file alone.
    Toggle,
    /// Show every card.
    Show,
    /// Hide every card.
    Hide,
    /// List the cards this program is drawing, one line each.
    Widgets,
    /// Show one card, by the id its settings file gave it.
    ShowWidget(String),
    /// Hide one card, by the id its settings file gave it.
    HideWidget(String),
    /// Read one card again, by the id its settings file gave it.
    RefreshWidget(String),
    /// Send one card back to its configured place.
    ResetWidget(String),
    /// Clear every card's own hidden flag and show the desktop: one way back
    /// from any hide.
    ShowAllWidgets,
}

impl Verb {
    /// The line the socket carries.
    pub fn name(&self) -> String {
        match self {
            Verb::Toggle => "toggle".to_owned(),
            Verb::Show => "show".to_owned(),
            Verb::Hide => "hide".to_owned(),
            Verb::Widgets => "widgets".to_owned(),
            Verb::ShowWidget(id) => format!("show-widget {id}"),
            Verb::HideWidget(id) => format!("hide-widget {id}"),
            Verb::RefreshWidget(id) => format!("refresh-widget {id}"),
            Verb::ResetWidget(id) => format!("reset-widget {id}"),
            Verb::ShowAllWidgets => "show-all-widgets".to_owned(),
        }
    }

    /// The line as a verb, or `None` when the line names something else.
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();

        match line {
            "toggle" => Some(Verb::Toggle),
            "show" => Some(Verb::Show),
            "hide" => Some(Verb::Hide),
            "widgets" => Some(Verb::Widgets),
            "show-all-widgets" => Some(Verb::ShowAllWidgets),
            _ => {
                let (verb, id) = line.split_once(' ')?;
                let id = id.trim();

                if id.is_empty() {
                    return None;
                }

                match verb {
                    "show-widget" => Some(Verb::ShowWidget(id.to_owned())),
                    "hide-widget" => Some(Verb::HideWidget(id.to_owned())),
                    "refresh-widget" => Some(Verb::RefreshWidget(id.to_owned())),
                    "reset-widget" => Some(Verb::ResetWidget(id.to_owned())),
                    _ => None,
                }
            }
        }
    }

    /// The visibility this verb asks for, or `None` when it asks to flip
    /// whatever the cards are doing now, or names no whole-card visibility.
    pub fn visibility(&self) -> Option<bool> {
        match self {
            Verb::Toggle => None,
            Verb::Show => Some(true),
            Verb::Hide => Some(false),
            Verb::Widgets
            | Verb::ShowAllWidgets
            | Verb::ShowWidget(_)
            | Verb::HideWidget(_)
            | Verb::RefreshWidget(_)
            | Verb::ResetWidget(_) => None,
        }
    }

    /// The card a verb names, for every verb that names one.
    pub fn widget_id(&self) -> Option<&str> {
        match self {
            Verb::ShowWidget(id)
            | Verb::HideWidget(id)
            | Verb::RefreshWidget(id)
            | Verb::ResetWidget(id) => Some(id.as_str()),
            Verb::Toggle | Verb::Show | Verb::Hide | Verb::Widgets | Verb::ShowAllWidgets => None,
        }
    }

    /// What the verb is, in the words a person reads: `--widgets` is a list,
    /// `--show-widget clock-1` is a show of one card.
    pub fn description(&self) -> String {
        match self {
            Verb::Toggle => "toggle".to_owned(),
            Verb::Show => "show".to_owned(),
            Verb::Hide => "hide".to_owned(),
            Verb::Widgets => "list".to_owned(),
            Verb::ShowWidget(id) => format!("show {id}"),
            Verb::HideWidget(id) => format!("hide {id}"),
            Verb::RefreshWidget(id) => format!("refresh {id}"),
            Verb::ResetWidget(id) => format!("reset {id}"),
            Verb::ShowAllWidgets => "show every widget".to_owned(),
        }
    }
}

/// One request, waiting for the main loop to answer it.
///
/// The answer goes back through a channel because the connection lives on the
/// accept thread and the cards live on the main loop.  A request that is
/// dropped without an answer closes the client's connection instead of leaving
/// it waiting.
pub struct Request {
    verb: Verb,
    reply: Sender<String>,
}

impl Request {
    pub fn verb(&self) -> &Verb {
        &self.verb
    }

    /// Tell the client what happened, in one line.
    pub fn answer(self, text: impl Into<String>) {
        let _ = self.reply.send(text.into());
    }
}

/// The listening socket, held by the running program for as long as it runs.
#[derive(Debug)]
pub struct Server {
    path: PathBuf,
}

impl Server {
    /// Listen on this user's socket and hand every [`Verb`] to `handler`.
    pub fn bind<F>(handler: F) -> Result<Self, String>
    where
        F: Fn(Request) + Send + 'static,
    {
        Self::bind_at(socket_path(), handler)
    }

    /// Listen on `path`, which is the session's socket in a run and a temporary
    /// path in a test.
    pub fn bind_at<F>(path: PathBuf, handler: F) -> Result<Self, String>
    where
        F: Fn(Request) + Send + 'static,
    {
        if let Some(directory) = path.parent() {
            make_directory(directory)?;
        }

        let listener = match UnixListener::bind(&path) {
            Ok(listener) => listener,
            // A socket file with a program behind it is not this program's to
            // take; one left behind by a killed program is.
            Err(error) if error.kind() == ErrorKind::AddrInUse => {
                if UnixStream::connect(&path).is_ok() {
                    return Err(format!(
                        "another gagn already owns {}; this one draws its own cards \
                         without a control socket",
                        path.display()
                    ));
                }

                std::fs::remove_file(&path).map_err(|error| {
                    format!(
                        "could not clear the stale socket {}: {error}",
                        path.display()
                    )
                })?;

                UnixListener::bind(&path)
                    .map_err(|error| format!("could not listen on {}: {error}", path.display()))?
            }
            Err(error) => {
                return Err(format!("could not listen on {}: {error}", path.display()));
            }
        };

        // The directory already belongs to this user; the socket is opened no
        // wider than the session needs, so a second user cannot hide the cards
        // even if the directory somehow allows it.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("could not restrict {}: {error}", path.display()))?;

        std::thread::spawn(move || serve(&listener, &handler));

        Ok(Self { path })
    }

    /// Where this server listens, for the line the program prints at start.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // The socket is this process's own; a stale file would make the next
        // program's bind look like a collision.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `$XDG_RUNTIME_DIR/gagn/control.sock`, or a per-user directory under
/// `TMPDIR` when the session has no runtime directory.
pub fn socket_path() -> PathBuf {
    runtime_directory().join("control.sock")
}

/// The directory this user's gagn keeps its socket in.
pub fn runtime_directory() -> PathBuf {
    if let Some(directory) = std::env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty()) {
        return PathBuf::from(directory).join("gagn");
    }

    let temporary = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));

    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let uid = unsafe { libc::geteuid() };

    temporary.join(format!("gagn-{uid}"))
}

/// Ask the running gagn to do one thing, and answer what it said.
///
/// A program that is not there is not an error to hide: the caller reports it
/// and exits non-zero.
pub fn ask(verb: Verb) -> Result<String, String> {
    ask_at(&socket_path(), verb)
}

/// [`ask`], against a named socket: the session's in a run, a temporary one in
/// a test.
pub fn ask_at(path: &Path, verb: Verb) -> Result<String, String> {
    let name = verb.name();
    let stream = connect(path, &name, &verb.description())?;
    let mut answer = String::new();

    BufReader::new(stream)
        .read_line(&mut answer)
        .map_err(|error| format!("gagn did not answer: {error}"))?;

    status(&answer, &name)
}

/// Ask for a listing: the status line and every line under it.
///
/// `--widgets` is the one verb whose answer is a table, so the client reads to
/// the end of the connection instead of stopping at the status line.  The
/// socket closes after the answer, which is what ends the read.
pub fn ask_lines(verb: &Verb) -> Result<Vec<String>, String> {
    ask_lines_at(&socket_path(), verb)
}

/// [`ask_lines`], against a named socket.
pub fn ask_lines_at(path: &Path, verb: &Verb) -> Result<Vec<String>, String> {
    let name = verb.name();
    let stream = connect(path, &name, &verb.description())?;
    let mut lines = Vec::new();

    for line in BufReader::new(stream).lines() {
        let line = line.map_err(|error| format!("gagn did not answer: {error}"))?;

        lines.push(line);
    }

    let first = lines.first().cloned().unwrap_or_default();

    if let Some(reason) = first.trim().strip_prefix("error ") {
        return Err(reason.to_owned());
    }

    if first.trim().is_empty() {
        return Err(format!(
            "gagn closed the connection without answering '{name}'"
        ));
    }

    Ok(lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect())
}

/// One connection to the running program, with a verb written to it.
fn connect(path: &Path, name: &str, description: &str) -> Result<UnixStream, String> {
    let mut stream = UnixStream::connect(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::ConnectionRefused => format!(
            "no gagn is running (no control socket at {}), so there is nothing to {description}",
            path.display()
        ),
        _ => format!("could not reach gagn at {}: {error}", path.display()),
    })?;

    stream
        .set_read_timeout(Some(REPLY_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(REPLY_TIMEOUT)))
        .map_err(|error| format!("could not prepare the control socket: {error}"))?;

    writeln!(stream, "{name}").map_err(|error| format!("could not send '{name}': {error}"))?;

    Ok(stream)
}

/// The first line of an answer as a result: `error` is the client's error, a
/// status line is the answer.
fn status(answer: &str, name: &str) -> Result<String, String> {
    let answer = answer.trim().to_owned();

    if let Some(reason) = answer.strip_prefix("error ") {
        Err(reason.to_owned())
    } else if answer.is_empty() {
        Err(format!(
            "gagn closed the connection without answering '{name}'"
        ))
    } else {
        Ok(answer)
    }
}

fn serve<F>(listener: &UnixListener, handler: &F)
where
    F: Fn(Request),
{
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };

        // One bad connection is one lost verb, not a dead socket.
        let _ = handle(stream, handler);
    }
}

fn handle<F>(mut stream: UnixStream, handler: &F) -> std::io::Result<()>
where
    F: Fn(Request),
{
    if peer_uid(&stream) != Some(euid()) {
        return writeln!(stream, "error this socket belongs to another user");
    }

    stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    stream.set_write_timeout(Some(REPLY_TIMEOUT))?;

    let mut line = String::new();

    BufReader::new(stream.try_clone()?).read_line(&mut line)?;

    let Some(verb) = Verb::parse(&line) else {
        return writeln!(stream, "error unknown request '{}'", line.trim());
    };

    let (reply, answer) = mpsc::channel();
    let request = Request { verb, reply };

    // The handler hands the request to the main loop and returns; the answer
    // arrives here when the cards have moved.
    handler(request);

    let text = answer
        .recv_timeout(REPLY_TIMEOUT)
        .unwrap_or_else(|_| "error gagn did not answer in time".to_owned());

    writeln!(stream, "{text}")
}

/// The user id this process runs as.
fn euid() -> u32 {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

/// The uid on the other end of a connection, from `SO_PEERCRED`.
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;

    // SAFETY: `credentials` and `length` are live, initialized, and exactly the
    // sizes the kernel writes; `getsockopt` reads nothing else.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };

    (result == 0).then_some(credentials.uid)
}

fn make_directory(directory: &Path) -> Result<(), String> {
    std::fs::create_dir_all(directory)
        .map_err(|error| format!("could not create {}: {error}", directory.display()))?;
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("could not restrict {}: {error}", directory.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A frame's patience in the tests: long enough that a slow machine running
    /// the whole suite in parallel does not make a passing test flaky.
    const PATIENCE: Duration = Duration::from_secs(10);

    #[test]
    fn the_socket_lives_in_the_runtime_directory() {
        let path = socket_path();

        assert!(path.is_absolute(), "{} is relative", path.display());
        assert!(path.ends_with("control.sock"));
        assert!(runtime_directory().is_absolute());
    }

    #[test]
    fn the_verbs_round_trip_through_their_own_names() {
        assert_eq!(Verb::parse("toggle"), Some(Verb::Toggle));
        assert_eq!(Verb::parse(" toggle\n"), Some(Verb::Toggle));
        assert_eq!(Verb::parse("show"), Some(Verb::Show));
        assert_eq!(Verb::parse("hide\n"), Some(Verb::Hide));
        assert_eq!(Verb::parse("toggle please"), None);
        assert_eq!(Verb::parse(""), None);
        assert_eq!(Verb::Toggle.name(), "toggle");
        assert_eq!(Verb::Show.name(), "show");
        assert_eq!(Verb::Hide.name(), "hide");
        // Only a toggle asks for "whatever the cards are doing now, flipped".
        assert_eq!(Verb::Toggle.visibility(), None);
        assert_eq!(Verb::Show.visibility(), Some(true));
        assert_eq!(Verb::Hide.visibility(), Some(false));
    }

    /// One line each way: a verb goes in, an answer comes back, and the answer
    /// is what the running program said rather than what the client assumed.
    #[test]
    fn a_verb_is_answered_in_one_line() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("control.sock");
        let server = Server::bind_at(path.clone(), |request| {
            let visibility = request.verb().visibility().unwrap_or(false);

            request.answer(format!(
                "ok {}",
                if visibility { "shown" } else { "hidden" }
            ));
        })
        .expect("the cards listen");

        assert_eq!(server.path(), path);
        assert_eq!(
            ask_at(&path, Verb::Toggle).expect("an answer"),
            "ok hidden",
            "a toggle asks for the flip, and the program decides"
        );
        assert_eq!(ask_at(&path, Verb::Show).expect("an answer"), "ok shown");
        assert_eq!(ask_at(&path, Verb::Hide).expect("an answer"), "ok hidden");
    }

    /// An answer the program refuses is the client's error, in one line and
    /// without the client inventing a result.
    #[test]
    fn an_error_answer_is_an_error_and_not_a_result() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("control.sock");
        let _server = Server::bind_at(path.clone(), |request| {
            request.answer("error the cards are going away");
        })
        .expect("the cards listen");

        assert_eq!(
            ask_at(&path, Verb::Hide),
            Err("the cards are going away".to_owned())
        );
    }

    /// A line the program cannot read is answered too, so a client never hangs
    /// on a verb this build does not know.
    #[test]
    fn a_verb_the_program_does_not_know_is_refused_on_the_socket() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("control.sock");
        let _server = Server::bind_at(path.clone(), |request| {
            request.answer("ok hidden");
        })
        .expect("the cards listen");

        let mut stream = UnixStream::connect(&path).expect("the cards answer");
        stream
            .set_read_timeout(Some(PATIENCE))
            .expect("a read timeout");
        writeln!(stream, "wiggle").expect("the line is written");
        stream.flush().expect("the line is flushed");

        let mut answer = String::new();
        BufReader::new(stream)
            .read_line(&mut answer)
            .expect("an answer arrives");

        assert_eq!(answer.trim(), "error unknown request 'wiggle'");
    }

    #[test]
    fn no_gagn_running_is_a_clear_error() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("control.sock");
        let error = ask_at(&path, Verb::Toggle).expect_err("nothing is listening");

        assert!(error.contains("no gagn is running"), "{error}");
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(error.contains("toggle"), "{error}");

        // A socket file nobody listens on is the same answer: the program that
        // owned it is gone, and the verb is not retried against it.
        let stale = UnixListener::bind(&path).expect("a socket file is left behind");
        drop(stale);

        assert!(
            ask_at(&path, Verb::Show)
                .expect_err("a stale socket is not a running program")
                .contains("no gagn is running")
        );
    }

    #[test]
    fn the_socket_and_its_directory_are_the_users_own() {
        let parent = tempfile::tempdir().expect("a temporary directory");
        let directory = parent.path().join("gagn");
        let path = directory.join("control.sock");
        let _server = Server::bind_at(path.clone(), |request| request.answer("ok shown"))
            .expect("the cards listen");

        let socket = std::fs::metadata(&path).expect("the socket is there");
        let directory_mode = std::fs::metadata(&directory)
            .expect("the directory is there")
            .permissions()
            .mode()
            & 0o777;

        assert_eq!(socket.permissions().mode() & 0o777, 0o600);
        assert_eq!(directory_mode, 0o700);
    }

    /// A program killed while it owned the socket leaves the file behind; the
    /// next one takes it over instead of drawing without one.
    #[test]
    fn a_stale_socket_is_taken_over_and_a_live_one_is_reported() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("control.sock");
        let stale = UnixListener::bind(&path).expect("a socket file is left behind");

        drop(stale);

        let server = Server::bind_at(path.clone(), |request| request.answer("ok hidden"))
            .expect("the stale socket is nobody's");

        assert_eq!(ask_at(&path, Verb::Hide).expect("an answer"), "ok hidden");

        let error = Server::bind_at(path.clone(), |request| request.answer("ok hidden"))
            .expect_err("a second program cannot take the socket");

        assert!(error.contains("another gagn"), "{error}");

        drop(server);
        assert!(!path.exists(), "the socket is unlinked when it is dropped");
    }

    /// The handler runs once per verb, on the accept thread, which is what lets
    /// the main loop marshal the work to where the cards are.
    #[test]
    fn every_connection_is_one_request() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("control.sock");
        let seen = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&seen);
        let _server = Server::bind_at(path.clone(), move |request| {
            counter.fetch_add(1, Ordering::Relaxed);
            request.answer("ok shown");
        })
        .expect("the cards listen");

        assert_eq!(ask_at(&path, Verb::Show).expect("an answer"), "ok shown");
        assert_eq!(seen.load(Ordering::Relaxed), 1);
    }

    /// A per-widget verb carries the card's id, and the id is the whole
    /// difference between a card and the desktop it sits on.
    #[test]
    fn the_widget_verbs_carry_the_id_they_name() {
        assert_eq!(
            Verb::parse("show-widget clock-1"),
            Some(Verb::ShowWidget("clock-1".to_owned()))
        );
        assert_eq!(
            Verb::parse("hide-widget   notes"),
            Some(Verb::HideWidget("notes".to_owned())),
            "a verb splits on the first space, and the rest is the id"
        );
        assert_eq!(Verb::parse("show-widget"), None);
        assert_eq!(Verb::parse("show-widget "), None);
        assert_eq!(
            Verb::parse("refresh-widget berlin"),
            Some(Verb::RefreshWidget("berlin".to_owned()))
        );
        assert_eq!(
            Verb::parse("reset-widget berlin"),
            Some(Verb::ResetWidget("berlin".to_owned()))
        );
        assert_eq!(Verb::parse("show-all-widgets"), Some(Verb::ShowAllWidgets));
        assert_eq!(Verb::ShowAllWidgets.name(), "show-all-widgets");
        assert_eq!(
            Verb::ResetWidget("berlin".to_owned()).name(),
            "reset-widget berlin"
        );
        assert_eq!(
            Verb::RefreshWidget("berlin".to_owned()).widget_id(),
            Some("berlin")
        );
        assert_eq!(Verb::parse("widgets"), Some(Verb::Widgets));
        assert_eq!(
            Verb::ShowWidget("clock-1".to_owned()).name(),
            "show-widget clock-1"
        );
        assert_eq!(Verb::Widgets.visibility(), None);
    }

    /// A listing is a status line and one row per card.  The client reads the
    /// whole answer, because a card table that stops after its first line is
    /// not a table.
    #[test]
    fn a_listing_is_read_whole() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("control.sock");
        let _server = Server::bind_at(path.clone(), |request| {
            assert_eq!(request.verb(), &Verb::Widgets);
            request.answer(
                "ok 2\nclock-1\tclock\tClock\tshown\t40,64\t220x240\n\
                 notes-1\tnotes\tNotes\thidden\t40,320\t340x260",
            );
        })
        .expect("the cards listen");

        let lines = ask_lines_at(&path, &Verb::Widgets).expect("a listing");

        assert_eq!(lines[0], "ok 2");
        assert_eq!(lines[1].split('\t').count(), 6);
        assert!(lines[2].contains("hidden"));
    }
}
