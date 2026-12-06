use std::io;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::time::Duration;

use rand::Rng;
use tungstenite::Message;
use tungstenite::stream::MaybeTlsStream;

use crate::{ChatMessage, Error, ParsedLine, RoomModes, parse_line};

const IRC_URL: &str = "wss://irc-ws.chat.twitch.tv:443";
const READ_TIMEOUT: Duration = Duration::from_millis(500);
const RETRY_DELAY: Duration = Duration::from_secs(3);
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
    Notice {
        message_id: Option<String>,
        text: String,
    },
}

pub struct ChatConnection {
    events: Receiver<ChatEvent>,
    commands: SyncSender<String>,
    channel: String,
    send_enabled: bool,
    joined: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl ChatConnection {
    pub fn connect(channel: &str, credentials: Option<ChatCredentials>) -> Result<Self, Error> {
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

        let (tx, events) = mpsc::sync_channel(EVENT_BACKLOG);
        let (commands, command_rx) = mpsc::sync_channel(COMMAND_BACKLOG);
        let stop = Arc::new(AtomicBool::new(false));
        let joined = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread_joined = joined.clone();
        let thread_channel = channel.clone();

        std::thread::spawn(move || {
            run(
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
        })
    }

    pub fn try_recv(&self) -> Option<ChatEvent> {
        self.events.try_recv().ok()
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
    }
}

fn discard_commands(commands: &Receiver<String>) {
    while commands.try_recv().is_ok() {}
}

fn send_event(tx: &SyncSender<ChatEvent>, event: ChatEvent) -> bool {
    match event {
        // Dropping a chat line under overload is better than building a
        // backlog or blocking the socket reader. A full queue is not a
        // disconnect; only a dropped receiver ends the connection.
        ChatEvent::Message(_) => match tx.try_send(event) {
            Ok(()) | Err(TrySendError::Full(_)) => true,
            Err(TrySendError::Disconnected(_)) => false,
        },
        _ => tx.send(event).is_ok(),
    }
}

fn run(
    channel: String,
    credentials: Option<ChatCredentials>,
    tx: SyncSender<ChatEvent>,
    commands: Receiver<String>,
    joined: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Relaxed) {
        match connect_once(
            &channel,
            credentials.as_ref(),
            &tx,
            &commands,
            &joined,
            &stop,
        ) {
            Ok(()) => {
                joined.store(false, Ordering::Relaxed);
                discard_commands(&commands);
                if !send_event(&tx, ChatEvent::Disconnected("chat closed".to_string())) {
                    return;
                }
            }
            Err(err) => {
                joined.store(false, Ordering::Relaxed);
                discard_commands(&commands);
                if !send_event(&tx, ChatEvent::Disconnected(err.to_string())) {
                    return;
                }
            }
        }

        if sleep_unless_stopped(RETRY_DELAY, &stop) {
            return;
        }
    }
}

fn connect_once(
    channel: &str,
    credentials: Option<&ChatCredentials>,
    tx: &SyncSender<ChatEvent>,
    commands: &Receiver<String>,
    joined: &AtomicBool,
    stop: &AtomicBool,
) -> Result<(), Error> {
    joined.store(false, Ordering::Relaxed);
    let (mut socket, _) = tungstenite::connect(IRC_URL)?;
    set_read_timeout(socket.get_mut())?;

    let guest = rand::rng().random_range(10_000..99_999);
    for line in registration_lines(channel, credentials, guest) {
        socket.send(Message::text(line.to_string()))?;
    }
    joined.store(true, Ordering::Relaxed);

    if !send_event(tx, ChatEvent::Connected) {
        return Ok(());
    }

    let mut sent_room = false;
    let mut modes = RoomModes::default();

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }

        while let Ok(line) = commands.try_recv() {
            socket.send(Message::text(line))?;
        }

        let message = match socket.read() {
            Ok(message) => message,
            Err(err) if is_timeout(&err) => continue,
            Err(err) => return Err(err.into()),
        };

        match message {
            Message::Text(text) => {
                for line in text.as_str().lines() {
                    match parse_line(line) {
                        ParsedLine::Ping(token) => {
                            socket.send(Message::text(format!("PONG :{token}")))?;
                        }
                        ParsedLine::Reconnect => return Ok(()),
                        ParsedLine::RoomState(update) => {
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

pub(crate) fn set_read_timeout(stream: &mut MaybeTlsStream<TcpStream>) -> io::Result<()> {
    match stream {
        MaybeTlsStream::Plain(stream) => stream.set_read_timeout(Some(READ_TIMEOUT)),
        MaybeTlsStream::Rustls(stream) => stream.sock.set_read_timeout(Some(READ_TIMEOUT)),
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
}
