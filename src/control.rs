// bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The control socket a running bibelot answers on.
//!
//! There is no shell to say `widgets.toggle` any more, so the cards are hidden
//! and shown by a signal or by a verb: `bibelot --toggle`, `--show` and
//! `--hide` are what a keybinding or a menu calls, and none of them may rewrite
//! the user's Scheme file.  The running program therefore listens on a small
//! Unix domain socket in the session's runtime directory
//! (`$XDG_RUNTIME_DIR/bibelot/control.sock`) and speaks one line each way:
//!
//! ```text
//! -> toggle
//! <- ok shown
//! <- ok hidden
//! <- error <reason>
//! ```
//!
//! The socket lives in a `0700` directory, is mode `0600`, and the peer uid of
//! every connection is checked with `SO_PEERCRED`, so another user on the same
//! machine cannot hide the desktop.  The listener is a blocking accept loop on
//! a thread of its own; the work happens on the GLib main loop, because that is
//! where the cards live.  Nothing about the cards is written back: a toggle is
//! runtime state, and a save of the settings file replaces it.
//!
//! A verb with no bibelot running is an error the caller reports, not a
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    /// Flip the cards, leaving the settings file alone.
    Toggle,
    /// Show every card.
    Show,
    /// Hide every card.
    Hide,
}

impl Verb {
    /// The word the socket carries.
    pub fn name(self) -> &'static str {
        match self {
            Verb::Toggle => "toggle",
            Verb::Show => "show",
            Verb::Hide => "hide",
        }
    }

    /// The word as a verb, or `None` when the line names something else.
    pub fn parse(line: &str) -> Option<Self> {
        match line.trim() {
            "toggle" => Some(Verb::Toggle),
            "show" => Some(Verb::Show),
            "hide" => Some(Verb::Hide),
            _ => None,
        }
    }

    /// The visibility this verb asks for, or `None` when it asks to flip
    /// whatever the cards are doing now.
    pub fn visibility(self) -> Option<bool> {
        match self {
            Verb::Toggle => None,
            Verb::Show => Some(true),
            Verb::Hide => Some(false),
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
    pub fn verb(&self) -> Verb {
        self.verb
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
                        "another bibelot already owns {}; this one draws its own cards \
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

/// `$XDG_RUNTIME_DIR/bibelot/control.sock`, or a per-user directory under
/// `TMPDIR` when the session has no runtime directory.
pub fn socket_path() -> PathBuf {
    runtime_directory().join("control.sock")
}

/// The directory this user's bibelot keeps its socket in.
pub fn runtime_directory() -> PathBuf {
    if let Some(directory) = std::env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty()) {
        return PathBuf::from(directory).join("bibelot");
    }

    let temporary = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));

    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let uid = unsafe { libc::geteuid() };

    temporary.join(format!("bibelot-{uid}"))
}

/// Ask the bibelot that is running to do one thing, and answer what it said.
///
/// A program that is not there is not an error to hide: the caller reports it
/// and exits non-zero.
pub fn ask(verb: Verb) -> Result<String, String> {
    ask_at(&socket_path(), verb)
}

/// [`ask`], against a named socket: the session's in a run, a temporary one in
/// a test.
pub fn ask_at(path: &Path, verb: Verb) -> Result<String, String> {
    let mut stream = UnixStream::connect(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::ConnectionRefused => format!(
            "no bibelot is running (no control socket at {}), so there is nothing to {}",
            path.display(),
            verb.name()
        ),
        _ => format!("could not reach bibelot at {}: {error}", path.display()),
    })?;

    stream
        .set_read_timeout(Some(REPLY_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(REPLY_TIMEOUT)))
        .map_err(|error| format!("could not prepare the control socket: {error}"))?;

    writeln!(stream, "{}", verb.name())
        .map_err(|error| format!("could not send '{}': {error}", verb.name()))?;

    let mut answer = String::new();

    BufReader::new(stream)
        .read_line(&mut answer)
        .map_err(|error| format!("bibelot did not answer: {error}"))?;

    let answer = answer.trim().to_owned();

    if let Some(reason) = answer.strip_prefix("error ") {
        Err(reason.to_owned())
    } else if answer.is_empty() {
        Err("bibelot closed the connection without an answer".to_owned())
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
        .unwrap_or_else(|_| "error bibelot did not answer in time".to_owned());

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
    fn no_bibelot_running_is_a_clear_error() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("control.sock");
        let error = ask_at(&path, Verb::Toggle).expect_err("nothing is listening");

        assert!(error.contains("no bibelot is running"), "{error}");
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(error.contains("toggle"), "{error}");

        // A socket file nobody listens on is the same answer: the program that
        // owned it is gone, and the verb is not retried against it.
        let stale = UnixListener::bind(&path).expect("a socket file is left behind");
        drop(stale);

        assert!(
            ask_at(&path, Verb::Show)
                .expect_err("a stale socket is not a running program")
                .contains("no bibelot is running")
        );
    }

    #[test]
    fn the_socket_and_its_directory_are_the_users_own() {
        let parent = tempfile::tempdir().expect("a temporary directory");
        let directory = parent.path().join("bibelot");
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

        assert!(error.contains("another bibelot"), "{error}");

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
}
