// bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The client half of the shell's control bus.
//!
//! WheLK no longer links the cards, so a reload, a request to hide every card
//! and the shell going away arrive as one JSON object per line over a Unix
//! domain socket; the protocol is `docs/ipc.org` in the whelk repository.  This
//! module is that client and nothing else: it opens the socket, says `hello`
//! with its role, sends a request when the program has one, and hands every
//! frame it reads to the caller in the order it arrived.
//!
//! Reading happens on its own thread.  A GTK main loop must never wait on a
//! socket: the shell may be restarting, and a desktop that stopped drawing
//! because a read had not answered yet would be worse than a late reload.  The
//! thread is where waiting costs nothing, and the frames wait in a queue for
//! the main loop to drain when it is ready for them.
//!
//! A dead socket is a state, not a failure.  The thread reports it, closes what
//! it had, and opens the next connection after a short delay that grows while
//! the shell stays away; nothing here panics over a closed socket, a malformed
//! frame or a shell that never answers.

use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::json::Json;

/// The role the shell addresses the cards by.  It is what makes
/// `widgets.toggle` reach this program and nothing else.
pub const ROLE_WIDGETS: &str = "widgets";

/// The largest frame this client will read: one line, one mebibyte, the same
/// ceiling the shell holds itself to.  A peer that sends more has lost its
/// framing, and growing a buffer for it is not a kindness.
pub const MAX_FRAME: usize = 1 << 20;

/// How long the client waits before opening the socket again.  Short, because
/// a shell that is restarting is usually back well inside a second, and a card
/// that stays hidden through a shell restart looks like a bug.
pub const FIRST_RETRY: Duration = Duration::from_millis(100);

/// The longest delay between two attempts.  A shell that is gone for good costs
/// one connection attempt every two seconds rather than a busy loop.
pub const MAX_RETRY: Duration = Duration::from_secs(2);

/// How long one request may wait to be written.  A request is a few hundred
/// bytes and the socket has room for thousands, so a write only waits when the
/// shell has stopped reading -- which is the moment the connection is worthless.
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);

/// One frame from the shell, in the shape the caller acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// The socket is open and `hello` has been sent.  Announced again after
    /// every reconnection, because a restarted shell knows nothing of the last
    /// one.
    Connected,
    /// The socket is gone, and the client is already waiting to try again.
    Disconnected { reason: String, retry: Duration },
    /// A push from the shell: `{"event":name,"data":...}`.
    Event { name: String, data: Json },
    /// The answer to a request this client sent, matched by its `id`.  A shell
    /// that cannot parse a frame answers without one, and that answer is
    /// reported under id 0.
    Reply {
        id: u64,
        result: Result<Json, String>,
    },
}

/// Why a request could not be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusError {
    pub message: String,
}

impl BusError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for BusError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for BusError {}

/// A connection to the shell's bus, kept open for the life of the program.
pub struct Client {
    /// The queue the reader thread fills, in arrival order.
    incoming: Receiver<Message>,
    /// The write half of the open connection, or `None` while the shell is
    /// away.  The reader thread owns the connection's lifetime and empties this
    /// as soon as the socket ends, so a request is never written into a socket
    /// that is already gone.
    outgoing: Arc<Mutex<Option<UnixStream>>>,
    /// This client's role, sent with every `hello`.
    role: String,
    /// The id of the next request.  Shared with the reader thread, which sends
    /// the greeting as a request of its own.
    next_id: Arc<AtomicU64>,
}

impl fmt::Debug for Client {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Client")
            .field("role", &self.role)
            .field("connected", &self.is_connected())
            .finish_non_exhaustive()
    }
}

impl Client {
    /// Connect to the bus at `path` as `role`, and keep it connected.
    ///
    /// Returns at once.  The socket is opened on the client's own thread, so a
    /// shell that is not there yet costs a delay before the first event and
    /// nothing else.
    pub fn connect(path: impl Into<PathBuf>, role: impl Into<String>) -> Self {
        let path = path.into();
        let role = role.into();
        let (sender, incoming) = mpsc::channel();
        let outgoing = Arc::new(Mutex::new(None));
        let next_id = Arc::new(AtomicU64::new(1));

        let thread_outgoing = Arc::clone(&outgoing);
        let thread_ids = Arc::clone(&next_id);
        let thread_role = role.clone();

        let spawned = thread::Builder::new()
            .name("bibelot-bus".to_owned())
            .spawn(move || {
                keep_connected(&path, &thread_role, &sender, &thread_outgoing, &thread_ids);
            });

        if let Err(error) = spawned {
            // The program keeps drawing the snapshot it read; it simply never
            // hears a reload.  That is worth a line, not a panic.
            eprintln!("bibelot: the bus thread could not start: {error}");
        }

        Self {
            incoming,
            outgoing,
            role,
            next_id,
        }
    }

    /// Whether a connection is open right now.  A caller that wants to know
    /// before it asks for something can look; a client that is not connected
    /// answers every request with an error instead of waiting.
    pub fn is_connected(&self) -> bool {
        self.outgoing
            .lock()
            .map(|slot| slot.is_some())
            .unwrap_or(false)
    }

    /// Send `hello` with this client's role.  The reader thread greets the shell
    /// on every connection it opens; the call is public because a caller whose
    /// connection has been idle may want to say it again.
    pub fn hello(&self) -> Result<u64, BusError> {
        let params = Json::object_of(vec![("role", Json::from(self.role.as_str()))]);

        self.request("hello", params)
    }

    /// Send one request and return its id.  The answer arrives as
    /// [`Message::Reply`] with that id, because waiting for it here would be
    /// waiting inside the caller's main loop.
    pub fn request(&self, method: &str, params: Json) -> Result<u64, BusError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let frame = request_frame(id, method, params);
        let mut slot = self
            .outgoing
            .lock()
            .map_err(|_| BusError::new("the bus connection's lock was poisoned"))?;
        let Some(stream) = slot.as_mut() else {
            return Err(BusError::new(format!(
                "the bus is not connected; '{method}' was not sent"
            )));
        };

        stream
            .write_all(frame.as_bytes())
            .and_then(|()| stream.flush())
            .map_err(|error| {
                BusError::new(format!("the shell could not take '{method}': {error}"))
            })?;

        Ok(id)
    }

    /// The next frame, waiting at most `timeout` for one.
    pub fn next_message(&self, timeout: Duration) -> Option<Message> {
        // A timeout and a dropped sender are the same answer to the caller:
        // nothing arrived.
        self.incoming.recv_timeout(timeout).ok()
    }

    /// Every frame that has already arrived, in order, without waiting.  This
    /// is what a main loop calls when it has a moment; the frames are a local
    /// queue, so draining it sends the shell nothing and asks it nothing.
    pub fn queued(&self) -> Vec<Message> {
        std::iter::from_fn(|| self.incoming.try_recv().ok()).collect()
    }
}

/// Why the reader thread stopped serving one connection.
enum Ending {
    /// The socket ended.  The client reopens it after the retry delay.
    Lost { reason: String, greeted: bool },
    /// The program dropped its client, so there is no one left to deliver to.
    Stop,
}

impl Ending {
    fn lost(reason: impl Into<String>) -> Self {
        Self::Lost {
            reason: reason.into(),
            greeted: false,
        }
    }

    /// A connection that had already been greeting the shell.  The next attempt
    /// starts from the short delay again: a shell that answers and then leaves
    /// is restarting, not unreachable.
    fn ended(reason: impl Into<String>) -> Self {
        Self::Lost {
            reason: reason.into(),
            greeted: true,
        }
    }
}

/// Open the socket, serve it, and open it again when it ends.  This is the
/// client's event loop, and it runs until the client is dropped.
fn keep_connected(
    path: &Path,
    role: &str,
    sender: &Sender<Message>,
    outgoing: &Mutex<Option<UnixStream>>,
    next_id: &AtomicU64,
) {
    let mut retry = FIRST_RETRY;

    loop {
        match serve(path, role, sender, outgoing, next_id) {
            Ending::Stop => return,
            Ending::Lost { reason, greeted } => {
                if greeted {
                    retry = FIRST_RETRY;
                }

                if sender
                    .send(Message::Disconnected { reason, retry })
                    .is_err()
                {
                    return;
                }

                thread::sleep(retry);
                retry = (retry * 2).min(MAX_RETRY);
            }
        }
    }
}

/// Serve one connection: greet the shell, then read frames until the socket
/// ends.  Every way out of this function is named, so the caller can say what
/// went wrong and when it will try again.
fn serve(
    path: &Path,
    role: &str,
    sender: &Sender<Message>,
    outgoing: &Mutex<Option<UnixStream>>,
    next_id: &AtomicU64,
) -> Ending {
    let stream = match UnixStream::connect(path) {
        Ok(stream) => stream,
        Err(error) => {
            return Ending::lost(format!(
                "the bus at {} is unavailable: {error}",
                path.display()
            ));
        }
    };

    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(error) => {
            return Ending::lost(format!("the bus connection could not be shared: {error}"));
        }
    };

    let _ = writer.set_write_timeout(Some(WRITE_TIMEOUT));

    let id = next_id.fetch_add(1, Ordering::Relaxed);
    let hello = request_frame(
        id,
        "hello",
        Json::object_of(vec![("role", Json::from(role))]),
    );

    if let Err(error) = writer
        .write_all(hello.as_bytes())
        .and_then(|()| writer.flush())
    {
        return Ending::lost(format!("the bus would not take the greeting: {error}"));
    }

    // The greeting is written before the connection is announced, so a caller
    // that reacts to `Connected` already has a socket it can send on.
    match outgoing.lock() {
        Ok(mut slot) => *slot = Some(writer),
        Err(_) => return Ending::lost("the bus connection's lock was poisoned"),
    }

    if sender.send(Message::Connected).is_err() {
        close(outgoing);

        return Ending::Stop;
    }

    let mut reader = BufReader::new(stream);
    let mut line = String::new();

    loop {
        line.clear();

        match reader.read_line(&mut line) {
            Ok(0) => {
                close(outgoing);

                return Ending::ended("the shell closed the bus");
            }
            Ok(_) => {}
            Err(error) => {
                close(outgoing);

                return Ending::ended(format!("the bus could not be read: {error}"));
            }
        }

        let frame = line.trim_end_matches(['\n', '\r']);

        if frame.is_empty() {
            continue;
        }

        if frame.len() > MAX_FRAME {
            close(outgoing);

            return Ending::ended(format!(
                "the shell sent a frame larger than {MAX_FRAME} bytes"
            ));
        }

        // A frame that is neither an event nor a reply is not this program's
        // business: a newer shell may send one, and dropping the connection
        // over it would be the worse answer.
        let Some(message) = parse_frame(frame) else {
            continue;
        };

        if sender.send(message).is_err() {
            close(outgoing);

            return Ending::Stop;
        }
    }
}

/// Forget the connection, so a request that is sent from now on is refused
/// instead of written into a socket that has gone.
fn close(outgoing: &Mutex<Option<UnixStream>>) {
    if let Ok(mut slot) = outgoing.lock() {
        *slot = None;
    }
}

/// One request frame, as the shell reads it.
fn request_frame(id: u64, method: &str, params: Json) -> String {
    Json::object_of(vec![
        ("id", Json::from(id)),
        ("method", Json::from(method)),
        ("params", params),
    ])
    .line()
}

/// One frame as the message it is.
///
/// The shape decides, never the order: a client may be sent an event while it
/// waits for a reply, so an object with an `event` is a push and an object with
/// `ok` is an answer, whichever arrived first.
fn parse_frame(frame: &str) -> Option<Message> {
    let value = Json::parse(frame).ok()?;

    if let Some(name) = value.get_str("event") {
        let data = value.get("data").cloned().unwrap_or(Json::Null);

        return Some(Message::Event {
            name: name.to_owned(),
            data,
        });
    }

    // The shell answers an unparsable frame without an `id`; id 0 is not one
    // this client ever sends, so such an answer is reported and matches nothing.
    let id = value
        .get("id")
        .and_then(Json::as_i64)
        .and_then(|id| u64::try_from(id).ok())
        .unwrap_or(0);

    match value.get("ok") {
        Some(Json::Bool(true)) => Some(Message::Reply {
            id,
            result: Ok(value.get("result").cloned().unwrap_or(Json::Null)),
        }),
        Some(Json::Bool(false)) => Some(Message::Reply {
            id,
            result: Err(value
                .get_str("error")
                .unwrap_or("the shell answered an error")
                .to_owned()),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    /// A frame's timeout in the tests: long enough that a slow machine running
    /// the whole suite in parallel does not make a passing test flaky.
    const PATIENCE: Duration = Duration::from_secs(10);

    fn read_frame(stream: &UnixStream) -> String {
        let mut reader = BufReader::new(stream.try_clone().expect("a clone of the socket"));
        let mut line = String::new();

        reader.read_line(&mut line).expect("a frame arrives");

        assert!(!line.is_empty(), "the client closed the socket");

        line
    }

    fn send(stream: &UnixStream, frame: &str) {
        let mut writer = stream.try_clone().expect("a clone of the socket");

        writer
            .write_all(format!("{frame}\n").as_bytes())
            .expect("the frame is written");
        writer.flush().expect("the frame is flushed");
    }

    #[test]
    fn a_greeting_a_reply_and_an_event_arrive_in_the_order_they_were_sent() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("bus.sock");
        let listener = UnixListener::bind(&path).expect("the fake shell listens");

        let shell = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("the client connects");
            let greeting = read_frame(&stream);

            assert!(greeting.contains(r#""method":"hello""#), "{greeting}");
            assert!(greeting.contains(r#""role":"widgets""#), "{greeting}");

            // A reply, an event and a request's reply: the client has to tell
            // them apart by their shape and keep them in order.
            send(&stream, r#"{"id":1,"ok":true,"result":{"generation":3}}"#);
            send(
                &stream,
                r#"{"event":"config-changed","data":{"generation":4}}"#,
            );
            read_frame(&stream);
            send(&stream, r#"{"id":2,"ok":false,"error":"no"}"#);
            thread::sleep(Duration::from_millis(400));
        });

        let client = Client::connect(&path, ROLE_WIDGETS);

        assert_eq!(client.next_message(PATIENCE), Some(Message::Connected));
        assert_eq!(
            client.next_message(PATIENCE),
            Some(Message::Reply {
                id: 1,
                result: Ok(Json::object_of(vec![("generation", Json::from(3))])),
            })
        );
        assert_eq!(
            client.next_message(PATIENCE),
            Some(Message::Event {
                name: "config-changed".to_owned(),
                data: Json::object_of(vec![("generation", Json::from(4))]),
            })
        );
        assert!(
            client.request("ping", Json::Null).is_ok(),
            "a request takes the next id"
        );
        assert_eq!(
            client.next_message(PATIENCE),
            Some(Message::Reply {
                id: 2,
                result: Err("no".to_owned()),
            })
        );
        // Nothing else is waiting: the queue refuses to invent a frame.
        assert!(
            !matches!(
                client.next_message(Duration::from_millis(50)),
                Some(Message::Event { .. } | Message::Reply { .. })
            ),
            "no frame the shell did not send is delivered"
        );

        shell.join().expect("the fake shell finishes");
    }

    #[test]
    fn a_shell_that_goes_away_is_reported_and_greeted_again() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("bus.sock");
        let listener = UnixListener::bind(&path).expect("the fake shell listens");

        let shell = thread::spawn(move || {
            // The first shell answers the greeting and then goes away.
            let (stream, _) = listener.accept().expect("the client connects");
            read_frame(&stream);
            drop(stream);

            // The second one is there when the client comes back.
            let (stream, _) = listener.accept().expect("the client reconnects");
            read_frame(&stream);
            send(&stream, r#"{"event":"widgets.hide","data":null}"#);
            thread::sleep(Duration::from_millis(400));
        });

        let client = Client::connect(&path, ROLE_WIDGETS);

        assert_eq!(client.next_message(PATIENCE), Some(Message::Connected));
        assert!(
            matches!(
                client.next_message(PATIENCE),
                Some(Message::Disconnected { .. })
            ),
            "the lost shell is announced"
        );
        assert_eq!(client.next_message(PATIENCE), Some(Message::Connected));
        assert_eq!(
            client.next_message(PATIENCE),
            Some(Message::Event {
                name: "widgets.hide".to_owned(),
                data: Json::Null,
            })
        );

        shell.join().expect("the fake shell finishes");
    }

    #[test]
    fn a_missing_shell_is_an_error_a_request_can_be_told_about() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("nothing-here.sock");
        let client = Client::connect(&path, ROLE_WIDGETS);

        assert!(
            client.request("ping", Json::Null).is_err(),
            "a request without a bus must not wait"
        );
        assert!(!client.is_connected());
        assert!(client.hello().is_err());

        // The client keeps trying instead of giving up or panicking: the first
        // attempt is reported, with the delay before the next one.
        assert!(matches!(
            client.next_message(PATIENCE),
            Some(Message::Disconnected { .. })
        ));
    }

    #[test]
    fn a_frame_that_is_neither_an_event_nor_a_reply_is_ignored() {
        assert_eq!(parse_frame(r#"{"what":"is this"}"#), None);
        assert_eq!(parse_frame("not json"), None);
        assert_eq!(
            parse_frame(r#"{"event":"quit","data":null}"#),
            Some(Message::Event {
                name: "quit".to_owned(),
                data: Json::Null,
            })
        );
        // A shell that cannot parse a frame answers without an id.
        assert_eq!(
            parse_frame(r#"{"ok":false,"error":"invalid JSON"}"#),
            Some(Message::Reply {
                id: 0,
                result: Err("invalid JSON".to_owned()),
            })
        );
    }
}
