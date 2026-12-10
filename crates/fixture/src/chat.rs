//! A local Twitch IRC chat, in the same frames the real socket sends.
//!
//! The app joins as usual, then gets a fixed script: a plain message, a
//! message with the 7TV emote the app seeds, a mention, a moderator, and a
//! link. A client PRIVMSG is printed as `chat send`, which is the proof a
//! composer send reached the wire.

use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use tungstenite::Message;

static SENT_SCRIPT: AtomicBool = AtomicBool::new(false);

const SCRIPT: [&str; 5] = [
    "@badge-info=;badges=;color=#1E90FF;display-name=Alice;emotes=;id=chat-1;mod=0;room-id=12345;tmi-sent-ts=1765360000000;user-id=1;user-type= :alice!alice@alice.tmi.twitch.tv PRIVMSG #fixture :hello from a plain viewer",
    "@badge-info=;badges=;color=#FF7F50;display-name=Bob;emotes=;id=chat-2;mod=0;room-id=12345;tmi-sent-ts=1765360001000;user-id=2;user-type= :bob!bob@bob.tmi.twitch.tv PRIVMSG #fixture :catJAM looks good",
    "@badge-info=;badges=;color=#00FF7F;display-name=Carol;emotes=;id=chat-3;mod=0;room-id=12345;tmi-sent-ts=1765360002000;user-id=3;user-type= :carol!carol@carol.tmi.twitch.tv PRIVMSG #fixture :@fixture hello you",
    "@badge-info=;badges=moderator/1;color=#2E8B57;display-name=Mod;emotes=;id=chat-4;mod=1;room-id=12345;tmi-sent-ts=1765360003000;user-id=4;user-type=mod :mod!mod@mod.tmi.twitch.tv PRIVMSG #fixture :moderator here",
    "@badge-info=;badges=;color=#9370DB;display-name=Dave;emotes=;id=chat-5;mod=0;room-id=12345;tmi-sent-ts=1765360004000;user-id=5;user-type= :dave!dave@dave.tmi.twitch.tv PRIVMSG #fixture :docs at https://example.com/chat",
];

pub fn serve(stream: TcpStream) {
    let Ok(mut socket) = tungstenite::accept(stream) else {
        println!("chat handshake failed");
        let _ = std::io::stdout().flush();
        return;
    };
    println!("chat open");
    let _ = std::io::stdout().flush();
    let _ = socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(2)));

    loop {
        let message = match socket.read() {
            Ok(message) => message,
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => return,
        };
        let text = match message {
            Message::Text(text) => text.to_string(),
            Message::Close(_) => return,
            _ => continue,
        };
        for line in text.lines() {
            println!("chat recv {line}");
            let _ = std::io::stdout().flush();
            handle(line, &mut socket);
        }
    }
}

fn handle(line: &str, socket: &mut tungstenite::WebSocket<TcpStream>) {
    if line.starts_with("PING") {
        let token = line
            .split_once(':')
            .map(|(_, rest)| rest)
            .unwrap_or("tmi.twitch.tv");
        let _ = socket.send(Message::text(format!("PONG :{token}")));
    } else if line.starts_with("CAP REQ") {
        let _ = socket.send(Message::text(
            ":tmi.twitch.tv CAP * ACK :twitch.tv/tags twitch.tv/commands",
        ));
    } else if line.starts_with("NICK") || line.starts_with("PASS") {
        // The welcome is harmless more than once; the client ignores 001.
        let _ = socket.send(Message::text(
            ":tmi.twitch.tv 001 justinfan12345 :Welcome, GLHF!",
        ));
        let _ = socket.send(Message::text(
            ":tmi.twitch.tv 376 justinfan12345 :> You are now connected.",
        ));
    } else if line.contains(" JOIN ") {
        let channel = line.split_whitespace().last().unwrap_or("#fixture");
        let _ = socket.send(Message::text(format!(
            ":justinfan12345!justinfan12345@justinfan12345.tmi.twitch.tv JOIN {channel}"
        )));
        // ROOMSTATE is what marks the room joined and starts the 7TV load.
        let _ = socket.send(Message::text(format!(
            ":tmi.twitch.tv ROOMSTATE {channel} :room-id=12345"
        )));
        if !SENT_SCRIPT.swap(true, Ordering::Relaxed) {
            // The script is short; sending it here keeps it in order and needs
            // no second writer on the socket.
            for line in SCRIPT {
                thread::sleep(Duration::from_millis(250));
                if socket.send(Message::text(line)).is_err() {
                    return;
                }
            }
        }
    } else if let Some(rest) = line.strip_prefix("PRIVMSG ") {
        let body = rest.split_once(':').map(|(_, body)| body).unwrap_or("");
        println!("chat send {body}");
        let _ = std::io::stdout().flush();
    }
}
