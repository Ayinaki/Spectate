//! The queue between the socket thread and the UI, on a real websocket.
//!
//! A unit test can push events into the mailbox by hand. This one sends them
//! the way Twitch does, over a socket, through the worker thread and the IRC
//! parser, so the drop path is proved on the real connection. No window, no
//! Twitch account, no network beyond loopback.

use std::io::Write;
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use spectate_chat::{ChatConnection, ChatEvent};
use tungstenite::Message;

/// `EVENT_BACKLOG` in `crates/chat/src/client.rs`.
const BOUND: usize = 512;

/// One IRC line as Twitch sends it, numbered so the order is readable.
fn message(index: usize) -> String {
    format!(
        "@badge-info=;badges=;color=#1E90FF;display-name=Viewer{index};emotes=;id=m{index};\
         mod=0;room-id=12345;tmi-sent-ts=1765360000000;user-id={index};user-type= \
         :viewer{index}!viewer{index}@viewer{index}.tmi.twitch.tv PRIVMSG #fixture :row {index}"
    )
}

/// A local IRC socket. It answers the join, sends `before` rows in one frame,
/// then a notice, then `after` rows, then holds the socket open so the client
/// can drain it. Returns the port.
fn serve(before: usize, after: usize) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let port = listener.local_addr().expect("the port").port();
    thread::spawn(move || {
        let (stream, _) = listener.accept().expect("one client");
        let mut socket = tungstenite::accept(stream).expect("a socket");

        loop {
            match socket.read() {
                Ok(Message::Text(text)) => {
                    if text.lines().any(|line| line.contains("JOIN")) {
                        break;
                    }
                }
                Ok(_) => continue,
                Err(_) => return,
            }
        }

        let _ = socket.send(Message::text(
            ":justinfan12345!justinfan12345@justinfan12345.tmi.twitch.tv JOIN #fixture",
        ));
        let _ = socket.send(Message::text(
            ":tmi.twitch.tv ROOMSTATE #fixture :room-id=12345",
        ));

        let mut burst = String::new();
        for index in 0..before {
            burst.push_str(&message(index));
            burst.push('\n');
        }
        if socket.send(Message::text(burst)).is_err() {
            return;
        }
        let _ = socket.send(Message::text(
            "@msg-id=resub :tmi.twitch.tv NOTICE #fixture :a notice after the burst",
        ));

        let mut tail = String::new();
        for index in before..before + after {
            tail.push_str(&message(index));
            tail.push('\n');
        }
        if socket.send(Message::text(tail)).is_err() {
            return;
        }

        thread::sleep(Duration::from_secs(3));
        let _ = socket.close(None);
    });
    port
}

#[test]
fn a_burst_on_the_socket_keeps_the_newest_rows_in_order() {
    const BEFORE: usize = 2000;
    const AFTER: usize = 200;
    let port = serve(BEFORE, AFTER);
    let chat = ChatConnection::connect_at(&format!("ws://127.0.0.1:{port}/"), "fixture", None)
        .expect("a connection");

    // Let the worker parse the whole burst before the first drain. That is
    // what one stalled frame does.
    thread::sleep(Duration::from_millis(1500));

    let mut ids = Vec::new();
    let mut notices = 0usize;
    let mut controls = 0usize;
    while let Some(event) = chat.try_recv() {
        match event {
            ChatEvent::Message(message) => ids.push(message.id),
            ChatEvent::Notice { .. } => notices += 1,
            ChatEvent::Connected | ChatEvent::RoomId(_) | ChatEvent::RoomModes(_) => controls += 1,
            other => panic!("unexpected event: {other:?}"),
        }
    }

    let total = BEFORE + AFTER;
    assert_eq!(
        ids.len() + notices + controls,
        BOUND,
        "the queue stops at its bound"
    );
    assert_eq!(
        ids.first().cloned(),
        Some(format!("m{}", total - ids.len())),
        "the oldest rows went first"
    );
    assert_eq!(ids.last().cloned(), Some(format!("m{}", total - 1)));
    assert!(
        ids.windows(2).all(|pair| pair[0] < pair[1]),
        "the kept rows stay in server order"
    );
    assert_eq!(notices, 1, "the notice was not dropped");
    assert_eq!(
        chat.dropped_rows() as usize,
        total - ids.len(),
        "every dropped row is counted"
    );
}

#[test]
fn a_normal_rate_is_quiet() {
    let port = serve(20, 0);
    let chat = ChatConnection::connect_at(&format!("ws://127.0.0.1:{port}/"), "fixture", None)
        .expect("a connection");

    let mut messages = 0usize;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        while let Some(event) = chat.try_recv() {
            if matches!(event, ChatEvent::Message(_)) {
                messages += 1;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(messages > 0, "some rows arrived");
    assert_eq!(chat.dropped_rows(), 0, "nothing is dropped at this rate");
}

/// A write of the audit line to an append-only file, the shape the log writer
/// uses: one lock and one write per line. Then the same lines through a buffered
/// writer, which is what batching them would cost instead. Ignored: it is a
/// measurement. Run:
/// cargo test --release -p spectate-chat --test mailbox_burst -- --ignored --nocapture
#[test]
#[ignore = "a measurement, not a check"]
fn the_audit_line_write_cost() {
    let path = std::env::temp_dir().join(format!("spectate-log-write-{}.log", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut file = std::fs::File::create(&path).expect("a file");
    let line = message(1234);
    let record = format!("2026-12-14T12:00:00.000000Z  INFO spectate::ui: chat row {line}\n");

    const LINES: usize = 2000;
    let started = Instant::now();
    for _ in 0..LINES {
        file.write_all(record.as_bytes()).expect("a write");
    }
    let elapsed = started.elapsed();
    let per_line = elapsed.as_secs_f64() * 1_000_000.0 / LINES as f64;
    println!(
        "audit line append: {per_line:.2} us/line, {:.0} lines/s",
        1.0 / (elapsed.as_secs_f64() / LINES as f64)
    );

    // The shape the log writer takes: a format string handed to the writer, so
    // the line leaves in several write calls.
    let mut file = std::fs::File::create(&path).expect("a file");
    let started = Instant::now();
    for _ in 0..LINES {
        writeln!(
            file,
            "2026-12-14T12:00:00.000000Z  INFO spectate::ui: chat row {line}"
        )
        .expect("a write");
    }
    let elapsed = started.elapsed();
    let per_line = elapsed.as_secs_f64() * 1_000_000.0 / LINES as f64;
    println!("audit line formatted: {per_line:.2} us/line");

    let mut buffered =
        std::io::BufWriter::with_capacity(8 * 1024, std::fs::File::create(&path).expect("a file"));
    let started = Instant::now();
    for _ in 0..LINES {
        buffered.write_all(record.as_bytes()).expect("a write");
    }
    buffered.flush().expect("a flush");
    let elapsed = started.elapsed();
    let per_line = elapsed.as_secs_f64() * 1_000_000.0 / LINES as f64;
    println!(
        "audit line buffered: {per_line:.2} us/line, {:.0} lines/s",
        1.0 / (elapsed.as_secs_f64() / LINES as f64)
    );

    let _ = std::fs::remove_file(&path);
}
