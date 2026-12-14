use std::collections::VecDeque;
use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rand::Rng;
use tungstenite::Message;
use tungstenite::stream::MaybeTlsStream;

use crate::{ChatMessage, Error, ParsedLine, RaidNotice, RoomModes, UserNotice, parse_line};

const IRC_URL: &str = "wss://irc-ws.chat.twitch.tv:443";
/// The bound on one TCP connect. `tungstenite::connect` resolves and connects
/// with no timeout, so a blackholed network would leave the reader in
/// `Connecting` until the OS gave up, if it ever did.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_millis(500);
/// A write into a half-open peer can block until the OS gives up. Bound it, and
/// treat a timeout as a dead link rather than a message to retry: half a line
/// on the wire cannot be resumed.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// A connection must stay up this long before it earns a backoff reset. A peer
/// that accepts the socket and drops it at once would otherwise reset the
/// ladder from its close reply and retry at one second forever.
const STABLE_LINK: Duration = Duration::from_secs(30);
/// Twitch sends its own PING about every five minutes. A link that has been
/// silent this long gets one client PING, so a half-open TCP is noticed.
const IDLE_PING: Duration = Duration::from_secs(90);
/// No inbound line for this long means the link is dead even if the OS has not
/// reported a close. The client pings at 90 seconds, so a healthy link answers
/// well inside this window and a half-open socket is noticed in minutes rather
/// than after the next server ping.
const DEAD_LINK: Duration = Duration::from_secs(150);
/// A reconnect burst must not turn into an unbounded queue on the reader
/// thread. Messages beyond this backlog are dropped; connected, room id, and
/// disconnected events still block so the UI cannot miss a state change.
const EVENT_BACKLOG: usize = 512;
const COMMAND_BACKLOG: usize = 64;
const MESSAGE_MAX_CHARS: usize = 500;

#[derive(Clone, PartialEq, Eq)]
pub struct ChatCredentials {
    pub login: String,
    pub token: String,
}

impl std::fmt::Debug for ChatCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatCredentials")
            .field("login", &self.login)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum ChatEvent {
    Connected,
    Disconnected(String),
    RoomId(String),
    /// The room modes after a `ROOMSTATE`, sent on join and on every change.
    RoomModes(RoomModes),
    Message(ChatMessage),
    /// This many queued sends were discarded by a disconnect. They never
    /// reached Twitch, so the UI must remove their local echoes.
    SendDropped(usize),
    /// A moderator deleted this message. The id is absent when Twitch did not
    /// name one, in which case nothing can be removed locally.
    ClearMessage(Option<String>),
    /// A `/clear` (no target) or a timeout (target is the login).
    ClearChat(Option<String>),
    Notice {
        message_id: Option<String>,
        text: String,
    },
    /// A raider sent viewers into this channel.
    Raid(RaidNotice),
    /// A sub, resub, gift, or announcement, shown as one system row.
    UserNotice(UserNotice),
}

pub struct ChatConnection {
    events: Arc<Mailbox>,
    commands: SyncSender<String>,
    channel: String,
    send_enabled: bool,
    joined: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl ChatConnection {
    pub fn connect(channel: &str, credentials: Option<ChatCredentials>) -> Result<Self, Error> {
        Self::connect_at(IRC_URL, channel, credentials)
    }

    /// Connect to another IRC websocket, for the local fixture chat.
    pub fn connect_at(
        url: &str,
        channel: &str,
        credentials: Option<ChatCredentials>,
    ) -> Result<Self, Error> {
        let channel = channel.trim().trim_start_matches('#').to_ascii_lowercase();
        if channel.is_empty()
            || channel.len() > 25
            || !channel
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            return Err(Error::InvalidChannel);
        }

        if credentials
            .as_ref()
            .is_some_and(|credentials| validate_credentials(credentials).is_none())
        {
            return Err(Error::Twitch(
                "chat login and token must be non-empty single lines".to_string(),
            ));
        }
        let send_enabled = credentials.is_some();

        let (commands, command_rx) = mpsc::sync_channel(COMMAND_BACKLOG);
        let stop = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mailbox::new(stop.clone()));
        let tx = events.clone();
        let joined = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread_joined = joined.clone();
        let thread_channel = channel.clone();
        let thread_url = url.to_string();

        let worker = std::thread::spawn(move || {
            run(
                thread_url,
                thread_channel,
                credentials,
                tx,
                command_rx,
                thread_joined,
                thread_stop,
            )
        });

        Ok(Self {
            events,
            commands,
            channel,
            send_enabled,
            joined,
            stop,
            worker: Some(worker),
        })
    }

    pub fn try_recv(&self) -> Option<ChatEvent> {
        self.events.try_recv()
    }

    /// How many chat rows the bounded queue dropped since this connection
    /// opened. The newest rows are the ones kept.
    pub fn dropped_rows(&self) -> u64 {
        self.events.dropped()
    }

    /// Queue one chat message. The socket thread drops the command if the
    /// connection is between joins, so a stale queue cannot send into a new
    /// channel. A full queue is a local send failure, not a disconnect.
    pub fn send(&self, message: &str) -> bool {
        if !send_ready(self.send_enabled, self.joined.load(Ordering::Relaxed)) {
            return false;
        }
        let Some(message) = validate_message(message) else {
            return false;
        };
        let line = format!("PRIVMSG #{} :{message}", self.channel);
        self.commands.try_send(line).is_ok()
    }
}

fn send_ready(send_enabled: bool, joined: bool) -> bool {
    send_enabled && joined
}

impl Drop for ChatConnection {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);

        // A channel switch must not wait for the old socket: the reader can sit
        // in a 500 ms read or a write timeout. Join the thread on a reaper so
        // it still cannot outlive the connection. The queue is shared, so the
        // stop flag is what closes it for the writer, and the reaper then only
        // waits for the socket to notice the stop.
        if let Some(worker) = self.worker.take() {
            let _ = std::thread::Builder::new()
                .name("spectate-chat-reaper".to_string())
                .spawn(move || {
                    let _ = worker.join();
                });
        }
    }
}

fn discard_commands(commands: &Receiver<String>) -> usize {
    let mut dropped = 0;
    while commands.try_recv().is_ok() {
        dropped += 1;
    }
    dropped
}

/// 1, 2, 4, 8, 16, 30, 30 seconds plus jitter. A reset connection starts over
/// at one second.
pub(crate) fn reconnect_delay(attempt: u32) -> Duration {
    let seconds = (1u64 << attempt.min(5)).min(30);
    Duration::from_secs(seconds) + Duration::from_millis(rand::rng().random_range(0..500))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkAction {
    Wait,
    Ping,
    Dead,
}

/// Whether a connection has lasted long enough to prove the ladder works, and
/// therefore may reset it.
fn stable_link(connected_for: Duration) -> bool {
    connected_for >= STABLE_LINK
}

fn link_action(idle: Duration, pinged: bool) -> LinkAction {
    if idle >= DEAD_LINK {
        LinkAction::Dead
    } else if idle >= IDLE_PING && !pinged {
        LinkAction::Ping
    } else {
        LinkAction::Wait
    }
}

/// The socket thread's queue to the UI, bounded at `EVENT_BACKLOG`. A full
/// queue drops its oldest message, so a viewer who falls behind sees the chat
/// that just arrived instead of a stale wall, and memory stops at the bound.
/// A control event is never dropped: it evicts a queued message.
struct Mailbox {
    /// Set by `ChatConnection::drop`. A write after that has no reader.
    closed: Arc<AtomicBool>,
    items: Mutex<VecDeque<ChatEvent>>,
    dropped: AtomicU64,
}

impl Mailbox {
    fn new(closed: Arc<AtomicBool>) -> Self {
        Self {
            closed,
            items: Mutex::new(VecDeque::new()),
            dropped: AtomicU64::new(0),
        }
    }

    fn push(&self, event: ChatEvent) -> bool {
        if self.closed.load(Ordering::Relaxed) {
            return false;
        }
        let mut items = self
            .items
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if items.len() >= EVENT_BACKLOG {
            let victim = items
                .iter()
                .position(|queued| matches!(queued, ChatEvent::Message(_)))
                .unwrap_or(0);
            if let Some(removed) = items.remove(victim)
                && matches!(removed, ChatEvent::Message(_))
            {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
        items.push_back(event);
        true
    }

    fn try_recv(&self) -> Option<ChatEvent> {
        self.items
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
    }

    fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Queue one event. False means the connection is closed, not that the queue
/// was full: a full queue drops its oldest message and keeps going.
fn send_event(tx: &Mailbox, event: ChatEvent) -> bool {
    tx.push(event)
}

fn run(
    url: String,
    channel: String,
    credentials: Option<ChatCredentials>,
    tx: Arc<Mailbox>,
    commands: Receiver<String>,
    joined: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let mut attempt = 0u32;

    while !stop.load(Ordering::Relaxed) {
        let link = LinkState {
            joined: &joined,
            stop: &stop,
            attempt: &mut attempt,
        };
        let reason = match connect_once(&url, &channel, credentials.as_ref(), &tx, &commands, link)
        {
            Ok(()) => "chat closed".to_string(),
            Err(err) => err.to_string(),
        };

        joined.store(false, Ordering::Relaxed);
        let dropped = discard_commands(&commands);
        if dropped > 0 && !send_event(&tx, ChatEvent::SendDropped(dropped)) {
            return;
        }
        if !send_event(&tx, ChatEvent::Disconnected(reason)) {
            return;
        }

        let delay = reconnect_delay(attempt);
        attempt = attempt.saturating_add(1);
        if sleep_unless_stopped(delay, &stop) {
            return;
        }
    }
}

struct LinkState<'a> {
    joined: &'a AtomicBool,
    stop: &'a AtomicBool,
    attempt: &'a mut u32,
}

fn connect_once(
    url: &str,
    channel: &str,
    credentials: Option<&ChatCredentials>,
    tx: &Mailbox,
    commands: &Receiver<String>,
    link: LinkState<'_>,
) -> Result<(), Error> {
    link.joined.store(false, Ordering::Relaxed);
    let mut socket = connect_websocket(url)?;
    set_read_timeout(socket.get_mut())?;
    set_write_timeout(socket.get_mut())?;
    let connected_at = Instant::now();

    let guest = rand::rng().random_range(10_000..99_999);
    for line in registration_lines(channel, credentials, guest) {
        socket.send(Message::text(line.to_string()))?;
    }

    if !send_event(tx, ChatEvent::Connected) {
        return Ok(());
    }

    let mut sent_room = false;
    let mut modes = RoomModes::default();
    let mut last_inbound = Instant::now();
    let mut ping_sent = false;

    loop {
        if link.stop.load(Ordering::Relaxed) {
            return Ok(());
        }

        match link_action(last_inbound.elapsed(), ping_sent) {
            LinkAction::Dead => {
                return Err(Error::Twitch("chat link is dead".to_string()));
            }
            LinkAction::Ping => {
                socket.send(Message::text("PING :tmi.twitch.tv"))?;
                ping_sent = true;
            }
            LinkAction::Wait => {}
        }

        while let Ok(line) = commands.try_recv() {
            socket.send(Message::text(line))?;
        }

        let message = match socket.read() {
            Ok(message) => message,
            Err(err) if is_timeout(&err) => {
                // A read timeout only means no line arrived, not that the link
                // failed. A silent link that outlives the stable window has
                // proved the reconnect works, so reset the ladder here too;
                // otherwise the next drop waits through the grown backoff.
                if stable_link(connected_at.elapsed()) {
                    *link.attempt = 0;
                }
                continue;
            }
            Err(err) => return Err(err.into()),
        };

        last_inbound = Instant::now();
        ping_sent = false;
        // Only a link that stayed up resets the ladder. Any line, including a
        // close reply, proves the socket opened but not that it works.
        if stable_link(connected_at.elapsed()) {
            *link.attempt = 0;
        }

        match message {
            Message::Text(text) => {
                for line in text.as_str().lines() {
                    match parse_line(line) {
                        ParsedLine::Ping(token) => {
                            socket.send(Message::text(format!("PONG :{token}")))?;
                        }
                        ParsedLine::Reconnect => return Ok(()),
                        ParsedLine::RoomState(update) => {
                            // Twitch answers a JOIN with ROOMSTATE, so this is
                            // the first proof the room exists and accepts
                            // messages. Until then a send would be queued into
                            // a room that may have rejected the join.
                            link.joined.store(true, Ordering::Relaxed);
                            if let Some(id) = update.room_id.clone()
                                && !sent_room
                            {
                                sent_room = true;
                                if !send_event(tx, ChatEvent::RoomId(id)) {
                                    return Ok(());
                                }
                            }
                            modes.apply(&update);
                            if !send_event(tx, ChatEvent::RoomModes(modes.clone())) {
                                return Ok(());
                            }
                        }
                        ParsedLine::Notice {
                            message_id, text, ..
                        } => {
                            if !send_event(tx, ChatEvent::Notice { message_id, text }) {
                                return Ok(());
                            }
                        }
                        ParsedLine::ClearMessage { message_id } => {
                            if !send_event(tx, ChatEvent::ClearMessage(message_id)) {
                                return Ok(());
                            }
                        }
                        ParsedLine::ClearChat { target } => {
                            if !send_event(tx, ChatEvent::ClearChat(target)) {
                                return Ok(());
                            }
                        }
                        ParsedLine::Raid(raid) => {
                            if !send_event(tx, ChatEvent::Raid(raid)) {
                                return Ok(());
                            }
                        }
                        ParsedLine::UserNotice(notice) => {
                            if !send_event(tx, ChatEvent::UserNotice(notice)) {
                                return Ok(());
                            }
                        }
                        ParsedLine::Message { room_id, message } => {
                            if let Some(id) = room_id
                                && !sent_room
                            {
                                sent_room = true;
                                if !send_event(tx, ChatEvent::RoomId(id)) {
                                    return Ok(());
                                }
                            }
                            if !send_event(tx, ChatEvent::Message(message)) {
                                return Ok(());
                            }
                        }
                        ParsedLine::Ignore => {}
                    }
                }
            }
            Message::Ping(payload) => {
                socket.send(Message::Pong(payload))?;
            }
            Message::Close(_) => return Ok(()),
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}

fn registration_lines(
    channel: &str,
    credentials: Option<&ChatCredentials>,
    guest: u32,
) -> Vec<String> {
    let mut lines = vec!["CAP REQ :twitch.tv/tags twitch.tv/commands".to_string()];
    match credentials {
        Some(credentials) => {
            let login = credentials.login.trim();
            let token = credentials.token.trim();
            let token = token.strip_prefix("oauth:").unwrap_or(token);
            lines.push(format!("PASS oauth:{token}"));
            lines.push(format!("NICK {login}"));
        }
        None => lines.push(format!("NICK justinfan{guest}")),
    }
    lines.push(format!("JOIN #{channel}"));
    lines
}

fn validate_credentials(credentials: &ChatCredentials) -> Option<()> {
    let login = credentials.login.trim();
    let token = credentials.token.trim();
    (!login.is_empty()
        && !token.is_empty()
        && !login.chars().any(char::is_control)
        && !token.chars().any(char::is_control))
    .then_some(())
}

fn validate_message(message: &str) -> Option<&str> {
    let message = message.trim();
    (!message.is_empty()
        && message.chars().count() <= MESSAGE_MAX_CHARS
        && !message.chars().any(char::is_control))
    .then_some(message)
}

/// Connect a websocket with a bounded TCP connect. DNS and the HTTP upgrade
/// keep tungstenite's own handling; only the TCP connect gets a deadline, and
/// each resolved address gets the same one.
pub(crate) fn connect_websocket(
    url: &str,
) -> Result<tungstenite::WebSocket<MaybeTlsStream<TcpStream>>, Error> {
    let parsed = url::Url::parse(url).map_err(|err| Error::Http(err.to_string()))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| Error::Http("the websocket url has no host".to_string()))?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| Error::Http("the websocket url has no port".to_string()))?;
    let mut last = None;

    for address in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(stream) => {
                // Bound the upgrade too: a peer that accepts the socket and then
                // says nothing would otherwise hold the thread forever. Both
                // callers set their own read and write timeouts after this.
                stream.set_read_timeout(Some(CONNECT_TIMEOUT))?;
                stream.set_write_timeout(Some(CONNECT_TIMEOUT))?;
                let (socket, _) =
                    tungstenite::client_tls(url, stream).map_err(|err| match err {
                        tungstenite::HandshakeError::Failure(err) => err,
                        tungstenite::HandshakeError::Interrupted(_) => {
                            tungstenite::Error::Io(io::Error::from(io::ErrorKind::WouldBlock))
                        }
                    })?;
                return Ok(socket);
            }
            Err(err) => last = Some(err),
        }
    }

    Err(Error::Io(last.unwrap_or_else(|| {
        io::Error::other("the websocket host has no address")
    })))
}

pub(crate) fn set_read_timeout(stream: &mut MaybeTlsStream<TcpStream>) -> io::Result<()> {
    match stream {
        MaybeTlsStream::Plain(stream) => stream.set_read_timeout(Some(READ_TIMEOUT)),
        MaybeTlsStream::Rustls(stream) => stream.sock.set_read_timeout(Some(READ_TIMEOUT)),
        _ => Ok(()),
    }
}

pub(crate) fn set_write_timeout(stream: &mut MaybeTlsStream<TcpStream>) -> io::Result<()> {
    match stream {
        MaybeTlsStream::Plain(stream) => stream.set_write_timeout(Some(WRITE_TIMEOUT)),
        MaybeTlsStream::Rustls(stream) => stream.sock.set_write_timeout(Some(WRITE_TIMEOUT)),
        _ => Ok(()),
    }
}

pub(crate) fn is_timeout(err: &tungstenite::Error) -> bool {
    matches!(
        err,
        tungstenite::Error::Io(err)
            if matches!(
                err.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
    )
}

pub(crate) fn sleep_unless_stopped(duration: Duration, stop: &AtomicBool) -> bool {
    let mut remaining = duration;
    let step = Duration::from_millis(100);

    while !remaining.is_zero() {
        if stop.load(Ordering::Relaxed) {
            return true;
        }
        let sleep = remaining.min(step);
        std::thread::sleep(sleep);
        remaining = remaining.saturating_sub(sleep);
    }

    stop.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials() -> ChatCredentials {
        ChatCredentials {
            login: "Viewer".to_string(),
            token: "abc123".to_string(),
        }
    }

    #[test]
    fn registered_clients_pass_the_token_before_the_nick() {
        assert_eq!(
            registration_lines("somebody", Some(&credentials()), 42),
            vec![
                "CAP REQ :twitch.tv/tags twitch.tv/commands".to_string(),
                "PASS oauth:abc123".to_string(),
                "NICK Viewer".to_string(),
                "JOIN #somebody".to_string(),
            ]
        );
    }

    #[test]
    fn anonymous_readers_keep_a_guest_nick() {
        assert_eq!(
            registration_lines("somebody", None, 42),
            vec![
                "CAP REQ :twitch.tv/tags twitch.tv/commands".to_string(),
                "NICK justinfan42".to_string(),
                "JOIN #somebody".to_string(),
            ]
        );
    }

    #[test]
    fn oauth_prefix_is_not_duplicated() {
        let credentials = ChatCredentials {
            login: "viewer".to_string(),
            token: "oauth:abc123".to_string(),
        };
        assert_eq!(
            registration_lines("somebody", Some(&credentials), 42)[1],
            "PASS oauth:abc123"
        );
    }

    #[test]
    fn credentials_must_be_single_non_empty_lines() {
        assert!(validate_credentials(&credentials()).is_some());
        assert!(
            validate_credentials(&ChatCredentials {
                login: "".to_string(),
                token: "abc123".to_string(),
            })
            .is_none()
        );
        assert!(
            validate_credentials(&ChatCredentials {
                login: "viewer".to_string(),
                token: "abc\n123".to_string(),
            })
            .is_none()
        );
    }

    #[test]
    fn messages_must_be_short_single_lines() {
        assert_eq!(validate_message(" hello "), Some("hello"));
        assert_eq!(validate_message(""), None);
        assert_eq!(validate_message("one\ntwo"), None);
        let longest = "x".repeat(MESSAGE_MAX_CHARS);
        assert!(validate_message(&longest).is_some());
        assert_eq!(validate_message(&format!("{longest}x")), None);
    }

    #[test]
    fn credentials_debug_does_not_print_the_token() {
        let debug = format!("{:?}", credentials());

        assert!(debug.contains("Viewer"));
        assert!(!debug.contains("abc123"));
    }

    #[test]
    fn sends_need_an_authenticated_joined_socket() {
        assert!(!send_ready(false, false));
        assert!(!send_ready(false, true));
        assert!(!send_ready(true, false));
        assert!(send_ready(true, true));
    }

    #[test]
    fn a_silent_link_pings_then_dies() {
        assert_eq!(
            link_action(Duration::from_secs(89), false),
            LinkAction::Wait
        );
        assert_eq!(link_action(IDLE_PING, false), LinkAction::Ping);
        assert_eq!(link_action(IDLE_PING, true), LinkAction::Wait);
        assert_eq!(link_action(DEAD_LINK, true), LinkAction::Dead);
    }

    #[test]
    fn the_backoff_ladder_resets_only_after_a_stable_link() {
        assert!(!stable_link(Duration::ZERO));
        assert!(!stable_link(Duration::from_secs(29)));
        assert!(stable_link(STABLE_LINK));
        assert!(stable_link(Duration::from_secs(31)));
    }

    /// A channel switch closes the old connection while its reader may be in a
    /// read or write timeout. The drop must return at once, and the worker must
    /// still be joined: the test server sees its socket close.
    #[test]
    fn a_dropped_connection_does_not_wait_for_its_socket() {
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (accepted, accepted_rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            accepted.send(()).unwrap();
            // Hold the link open until the client closes it.
            while socket.read().is_ok() {}
        });

        let url = format!("ws://127.0.0.1:{port}");
        let chat = ChatConnection::connect_at(&url, "somebody", None).unwrap();
        accepted_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the test server accepted the socket");

        let started = Instant::now();
        drop(chat);
        let waited = started.elapsed();
        assert!(
            waited < Duration::from_millis(250),
            "the drop waited on the old socket thread: {waited:?}"
        );

        server.join().unwrap();
    }

    #[test]
    fn a_send_waits_for_the_room_state() {
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (registered, registered_rx) = mpsc::channel();
        let (confirm, confirm_rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            for _ in 0..4 {
                socket.read().unwrap();
            }
            registered.send(()).unwrap();
            // Wait until the test has checked that a send is refused, so the
            // assertion cannot race the confirmation it is about.
            confirm_rx.recv().unwrap();
            socket
                .send(tungstenite::Message::text(
                    "@room-id=1 :tmi.twitch.tv ROOMSTATE #somebody\r\n",
                ))
                .unwrap();
            while socket.read().is_ok() {}
        });

        let url = format!("ws://127.0.0.1:{port}");
        let chat = ChatConnection::connect_at(&url, "somebody", Some(credentials())).unwrap();
        registered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the test server saw the registration");

        assert!(
            !chat.send("too soon"),
            "a send was accepted before Twitch confirmed the join"
        );
        confirm.send(()).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while !chat.send("hello") {
            assert!(
                Instant::now() < deadline,
                "ROOMSTATE never opened the connection for sends"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        drop(chat);
        server.join().unwrap();
    }

    /// A link that stays silent past the stable window is healthy, so the read
    /// timeout must reset the ladder. Without that reset the reconnect after
    /// the close waits eight seconds instead of one. Intentionally slow: the
    /// window is a real thirty seconds.
    #[test]
    fn a_silent_stable_link_resets_the_reconnect_ladder() {
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (closed, closed_rx) = mpsc::channel();
        let (reconnected, reconnected_rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            for connection in 0..5 {
                let (stream, _) = listener.accept().unwrap();
                let mut socket = tungstenite::accept(stream).unwrap();
                if connection < 3 {
                    continue;
                }
                if connection == 3 {
                    std::thread::sleep(super::STABLE_LINK + Duration::from_secs(2));
                    closed.send(Instant::now()).unwrap();
                    continue;
                }
                reconnected.send(Instant::now()).unwrap();
                while socket.read().is_ok() {}
            }
        });

        let url = format!("ws://127.0.0.1:{port}");
        let chat = ChatConnection::connect_at(&url, "somebody", None).unwrap();
        let closed_at = closed_rx
            .recv_timeout(Duration::from_secs(60))
            .expect("the silent connection never closed");
        let accepted_at = reconnected_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the client never reconnected after the silent link");

        let waited = accepted_at.duration_since(closed_at);
        assert!(
            waited < Duration::from_secs(4),
            "a stable silent link kept its attempt count: {waited:?}"
        );

        drop(chat);
        server.join().unwrap();
    }

    #[test]
    fn a_blackholed_connect_returns_within_the_bound() {
        let started = Instant::now();
        let result = super::connect_websocket("ws://192.0.2.1:81");
        let waited = started.elapsed();

        assert!(result.is_err(), "a blackholed address connected");
        assert!(
            waited < super::CONNECT_TIMEOUT + Duration::from_secs(2),
            "a connect outlived its bound: {waited:?}"
        );
    }

    #[test]
    fn reconnect_backoff_is_capped_and_jittered() {
        for (attempt, base) in [(0, 1), (1, 2), (2, 4), (3, 8), (4, 16), (5, 30), (9, 30)] {
            let delay = reconnect_delay(attempt);
            assert!(delay >= Duration::from_secs(base), "{attempt}: {delay:?}");
            assert!(
                delay < Duration::from_secs(base) + Duration::from_millis(500),
                "{attempt}: {delay:?}"
            );
        }
    }

    #[test]
    fn discarded_sends_are_counted_and_reported() {
        let (commands, receiver) = mpsc::sync_channel(4);
        commands.send("one".to_string()).unwrap();
        commands.send("two".to_string()).unwrap();
        assert_eq!(discard_commands(&receiver), 2);
        assert_eq!(discard_commands(&receiver), 0);

        let mailbox = Mailbox::new(Arc::new(AtomicBool::new(false)));
        assert!(send_event(&mailbox, ChatEvent::SendDropped(2)));
        assert!(matches!(
            mailbox.try_recv(),
            Some(ChatEvent::SendDropped(2))
        ));
    }

    fn message(index: usize) -> ChatMessage {
        ChatMessage {
            id: index.to_string(),
            author: crate::Author {
                name: "viewer".to_string(),
                login: "viewer".to_string(),
                color: None,
                badges: Vec::new(),
            },
            text: "hello".to_string(),
            emotes: Vec::new(),
            sent_at: None,
            reply: None,
        }
    }

    /// A burst that outruns the UI stops at the bound and keeps the newest
    /// rows: a viewer who falls behind wants the chat that just arrived.
    #[test]
    fn a_burst_keeps_the_newest_rows_and_a_fixed_bound() {
        let mailbox = Mailbox::new(Arc::new(AtomicBool::new(false)));
        let total = super::EVENT_BACKLOG + 88;
        for index in 0..total {
            assert!(send_event(&mailbox, ChatEvent::Message(message(index))));
        }

        let mut ids = Vec::new();
        while let Some(event) = mailbox.try_recv() {
            match event {
                ChatEvent::Message(message) => ids.push(message.id),
                other => panic!("unexpected event: {other:?}"),
            }
        }

        assert_eq!(ids.len(), super::EVENT_BACKLOG, "memory stops at the bound");
        assert_eq!(ids.first().map(String::as_str), Some("88"));
        assert_eq!(ids.last().cloned(), Some((total - 1).to_string()));
        assert_eq!(mailbox.dropped(), 88);
    }

    /// A control event is not a row: it must survive a full queue.
    #[test]
    fn a_control_event_evicts_a_row_not_itself() {
        let mailbox = Mailbox::new(Arc::new(AtomicBool::new(false)));
        for index in 0..super::EVENT_BACKLOG {
            assert!(send_event(&mailbox, ChatEvent::Message(message(index))));
        }
        assert!(send_event(
            &mailbox,
            ChatEvent::Disconnected("closed".to_string())
        ));

        let mut ids = Vec::new();
        let mut disconnected = false;
        while let Some(event) = mailbox.try_recv() {
            match event {
                ChatEvent::Message(message) => ids.push(message.id),
                ChatEvent::Disconnected(_) => disconnected = true,
                other => panic!("unexpected event: {other:?}"),
            }
        }

        assert!(disconnected, "the control event stayed");
        assert_eq!(ids.len(), super::EVENT_BACKLOG - 1, "one row made room");
        assert_eq!(
            ids.first().map(String::as_str),
            Some("1"),
            "the oldest row went"
        );
        assert_eq!(mailbox.dropped(), 1);
    }
}
