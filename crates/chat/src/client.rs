use std::io;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use rand::Rng;
use tungstenite::Message;
use tungstenite::stream::MaybeTlsStream;

use crate::{ChatMessage, Error, ParsedLine, parse_line};

const IRC_URL: &str = "wss://irc-ws.chat.twitch.tv:443";
const READ_TIMEOUT: Duration = Duration::from_millis(500);
const RETRY_DELAY: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub enum ChatEvent {
    Connected,
    Disconnected(String),
    RoomId(String),
    Message(ChatMessage),
}

pub struct ChatConnection {
    events: Receiver<ChatEvent>,
    stop: Arc<AtomicBool>,
}

impl ChatConnection {
    pub fn connect(channel: &str) -> Result<Self, Error> {
        let channel = channel.trim().trim_start_matches('#').to_ascii_lowercase();
        if channel.is_empty()
            || channel.len() > 25
            || !channel
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            return Err(Error::InvalidChannel);
        }

        let (tx, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();

        std::thread::spawn(move || run(channel, tx, thread_stop));

        Ok(Self { events, stop })
    }

    pub fn try_recv(&self) -> Option<ChatEvent> {
        self.events.try_recv().ok()
    }
}

impl Drop for ChatConnection {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run(channel: String, tx: mpsc::Sender<ChatEvent>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        match connect_once(&channel, &tx, &stop) {
            Ok(()) => {
                if tx
                    .send(ChatEvent::Disconnected("chat closed".to_string()))
                    .is_err()
                {
                    return;
                }
            }
            Err(err) => {
                if tx.send(ChatEvent::Disconnected(err.to_string())).is_err() {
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
    tx: &mpsc::Sender<ChatEvent>,
    stop: &AtomicBool,
) -> Result<(), Error> {
    let (mut socket, _) = tungstenite::connect(IRC_URL)?;
    set_read_timeout(socket.get_mut())?;

    let nick = format!("justinfan{}", rand::rng().random_range(10_000..99_999));
    for line in [
        "CAP REQ :twitch.tv/tags twitch.tv/commands",
        &format!("NICK {nick}"),
        &format!("JOIN #{channel}"),
    ] {
        socket.send(Message::text(line.to_string()))?;
    }

    if tx.send(ChatEvent::Connected).is_err() {
        return Ok(());
    }

    let mut sent_room = false;

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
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
                        ParsedLine::RoomId(id) => {
                            if !sent_room {
                                sent_room = true;
                                if tx.send(ChatEvent::RoomId(id)).is_err() {
                                    return Ok(());
                                }
                            }
                        }
                        ParsedLine::Message { room_id, message } => {
                            if let Some(id) = room_id
                                && !sent_room
                            {
                                sent_room = true;
                                if tx.send(ChatEvent::RoomId(id)).is_err() {
                                    return Ok(());
                                }
                            }
                            if tx.send(ChatEvent::Message(message)).is_err() {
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

fn set_read_timeout(stream: &mut MaybeTlsStream<TcpStream>) -> io::Result<()> {
    match stream {
        MaybeTlsStream::Plain(stream) => stream.set_read_timeout(Some(READ_TIMEOUT)),
        MaybeTlsStream::Rustls(stream) => stream.sock.set_read_timeout(Some(READ_TIMEOUT)),
        _ => Ok(()),
    }
}

fn is_timeout(err: &tungstenite::Error) -> bool {
    matches!(
        err,
        tungstenite::Error::Io(err)
            if matches!(
                err.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
    )
}

fn sleep_unless_stopped(duration: Duration, stop: &AtomicBool) -> bool {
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
