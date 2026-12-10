//! 7TV's EventAPI: one websocket per viewed channel's emote set, so an emote
//! added or removed mid-stream lands without a channel switch.
//!
//! A dispatch only says the set changed. The watcher refetches the set through
//! the same client, retry, and backoff as the join fetch and hands the whole
//! set to the app, so a rename or a flag change cannot leave a delta half
//! applied.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;
use tungstenite::Message;

use crate::Error;
use crate::client::{
    connect_websocket, is_timeout, reconnect_delay, set_read_timeout, sleep_unless_stopped,
};
use crate::emotes::EmoteSet;
use crate::seven_tv::{SevenTv, valid_set_id};

const EVENTS_URL: &str = "wss://events.7tv.io/v3";
/// 7TV asks a rate-limited client to wait five minutes after close code 4007.
const RATE_LIMIT_PAUSE: Duration = Duration::from_secs(300);
/// A dispatch marks the set stale and the refetch runs once the burst of
/// changes stops. A refetch that fails waits this long before trying again, so
/// a 7TV outage is retried without a request per read.
const REFRESH_RETRY: Duration = Duration::from_secs(5);

const OP_DISPATCH: u64 = 0;
const OP_HELLO: u64 = 1;
const OP_RECONNECT: u64 = 4;
/// The server rejected the subscription. The socket stays open but sends no
/// more dispatches, so a watcher that ignores this looks subscribed forever.
const OP_ERROR: u64 = 6;
const OP_END_OF_STREAM: u64 = 7;
const OP_SUBSCRIBE: u32 = 35;

/// Watcher threads that are still running. Test-only, so a switch test can
/// prove the old one left.
#[cfg(test)]
static LIVE_THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One watched emote set. The socket thread owns the subscription and the
/// refetch, and the app takes the newest set on its next poll.
pub struct SevenTvEvents {
    latest: Arc<Mutex<Option<EmoteSet>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl SevenTvEvents {
    /// Watch `set_id`. An id that is not a 7TV object id returns `None` rather
    /// than opening a socket that cannot subscribe.
    pub fn watch(set_id: &str) -> Option<Self> {
        Self::watch_url(EVENTS_URL, set_id)
    }

    /// Watch `set_id` on `url`. Every connect is bounded, so a channel switch
    /// never waits on a dead network to replace the watcher.
    fn watch_url(url: &str, set_id: &str) -> Option<Self> {
        if !valid_set_id(set_id) {
            return None;
        }

        let url = url.to_string();
        let set_id = set_id.to_string();
        let latest = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_latest = Arc::clone(&latest);
        let thread_stop = Arc::clone(&stop);
        let worker = std::thread::Builder::new()
            .name("spectate-7tv-events".to_string())
            .spawn(move || {
                #[cfg(test)]
                LIVE_THREADS.fetch_add(1, Ordering::SeqCst);
                run(&url, &set_id, &thread_latest, &thread_stop);
                #[cfg(test)]
                LIVE_THREADS.fetch_sub(1, Ordering::SeqCst);
            })
            .ok()?;

        Some(Self {
            latest,
            stop,
            worker: Some(worker),
        })
    }

    /// The newest set since the last call, when 7TV reported a change.
    pub fn take_update(&self) -> Option<EmoteSet> {
        self.latest.lock().ok().and_then(|mut latest| latest.take())
    }
}

impl Drop for SevenTvEvents {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);

        // A channel switch drops the old watcher while its thread may be in a
        // connect or a backoff sleep. Join it on a reaper, like the chat
        // reader, so the old socket cannot outlive the channel.
        if let Some(worker) = self.worker.take() {
            let _ = std::thread::Builder::new()
                .name("spectate-7tv-reaper".to_string())
                .spawn(move || {
                    let _ = worker.join();
                });
        }
    }
}

fn run(url: &str, set_id: &str, latest: &Mutex<Option<EmoteSet>>, stop: &Arc<AtomicBool>) {
    let mut attempt = 0u32;

    while !stop.load(Ordering::Relaxed) {
        // A failed socket is retried rather than reported: the set fetched at
        // join stays in place, and the next dispatch arrives after a reconnect.
        let heard = watch_once(url, set_id, latest, stop).unwrap_or(false);
        if heard {
            attempt = 0;
        }
        let delay = reconnect_delay(attempt);
        attempt = attempt.saturating_add(1);
        if sleep_unless_stopped(delay, stop) {
            return;
        }
    }
}

fn watch_once(
    url: &str,
    set_id: &str,
    latest: &Mutex<Option<EmoteSet>>,
    stop: &Arc<AtomicBool>,
) -> Result<bool, Error> {
    let mut socket = connect_websocket(url)?;
    set_read_timeout(socket.get_mut())?;
    let mut stale = false;
    let mut last_refresh: Option<Instant> = None;
    let mut last_message = Instant::now();
    let mut heartbeat: Option<Duration> = None;

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(true);
        }

        if heartbeat.is_some_and(|interval| last_message.elapsed() >= interval * 3) {
            return Err(Error::Twitch("7TV heartbeat missed".to_string()));
        }

        let message = match socket.read() {
            Ok(message) => message,
            // An idle read ends a burst of dispatches, so one refetch covers
            // every change in it.
            Err(err) if is_timeout(&err) => {
                if stale && last_refresh.is_none_or(|at| at.elapsed() >= REFRESH_RETRY) {
                    last_refresh = Some(Instant::now());
                    if refresh(set_id, latest, stop).is_ok() {
                        stale = false;
                    }
                }
                continue;
            }
            Err(err) => return Err(err.into()),
        };

        last_message = Instant::now();

        match message {
            Message::Text(text) => match parse_event(text.as_str()) {
                SetEvent::Hello(interval) => {
                    heartbeat = interval;
                    socket.send(Message::text(subscribe_frame(set_id)))?;
                }
                SetEvent::Changed(changed) if changed == set_id => stale = true,
                SetEvent::Changed(_) | SetEvent::Ignore => {}
                // A rejected subscription sends nothing more, so the socket is
                // dead to this watcher even though it stayed open.
                SetEvent::Error(message) => {
                    tracing::warn!(error = %message, "7TV rejected the subscription");
                    return Err(Error::Twitch(message));
                }
                // A server-requested reconnect or a clean close is not a
                // healthy session; let the reconnect ladder back off.
                SetEvent::Reconnect => return Ok(false),
            },
            Message::Ping(payload) => socket.send(Message::Pong(payload))?,
            Message::Close(frame) => {
                if let Some(pause) = frame
                    .map(|frame| u16::from(frame.code))
                    .and_then(close_delay)
                {
                    let _ = sleep_unless_stopped(pause, stop);
                }
                return Ok(false);
            }
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}

fn close_delay(code: u16) -> Option<Duration> {
    (code == 4007).then_some(RATE_LIMIT_PAUSE)
}

fn refresh(
    set_id: &str,
    latest: &Mutex<Option<EmoteSet>>,
    stop: &Arc<AtomicBool>,
) -> Result<(), Error> {
    let set = SevenTv::new().with_cancel(stop.clone()).emote_set(set_id)?;
    if let Ok(mut slot) = latest.lock() {
        *slot = Some(set);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum SetEvent {
    /// The session is ready and the subscription can be sent, with the
    /// server's heartbeat interval when it named one.
    Hello(Option<Duration>),
    /// A change to the set with this id.
    Changed(String),
    /// The server rejected the subscription, with its message.
    Error(String),
    /// The server asked for a reconnect.
    Reconnect,
    /// Anything this client does not act on.
    Ignore,
}

fn parse_event(text: &str) -> SetEvent {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return SetEvent::Ignore;
    };

    match value.get("op").and_then(Value::as_u64) {
        Some(OP_HELLO) => SetEvent::Hello(
            value
                .get("d")
                .and_then(|data| data.get("heartbeat_interval"))
                .and_then(Value::as_u64)
                .filter(|millis| *millis > 0)
                .map(Duration::from_millis),
        ),
        Some(OP_RECONNECT) | Some(OP_END_OF_STREAM) => SetEvent::Reconnect,
        Some(OP_ERROR) => SetEvent::Error(
            value
                .get("d")
                .and_then(|data| data.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("the server rejected the subscription")
                .to_string(),
        ),
        Some(OP_DISPATCH) => {
            let Some(payload) = value.get("d") else {
                return SetEvent::Ignore;
            };
            if payload.get("type").and_then(Value::as_str) != Some("emote_set.update") {
                return SetEvent::Ignore;
            }
            match payload
                .get("body")
                .and_then(|body| body.get("id"))
                .and_then(Value::as_str)
            {
                Some(id) => SetEvent::Changed(id.to_string()),
                None => SetEvent::Ignore,
            }
        }
        _ => SetEvent::Ignore,
    }
}

fn subscribe_frame(set_id: &str) -> String {
    format!(
        r#"{{"op":{OP_SUBSCRIBE},"d":{{"type":"emote_set.update","condition":{{"object_id":"{set_id}"}}}}}}"#
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use super::{SetEvent, close_delay, parse_event, subscribe_frame};
    use crate::seven_tv::valid_set_id;

    /// The two watcher tests share a loopback listener and the live-thread
    /// counter, so they run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    const SET_ID: &str = "01HKFR1QNG000DQX3MV0V8XFFP";

    #[test]
    fn the_subscription_names_the_set() {
        assert_eq!(
            subscribe_frame(SET_ID),
            r#"{"op":35,"d":{"type":"emote_set.update","condition":{"object_id":"01HKFR1QNG000DQX3MV0V8XFFP"}}}"#
        );
    }

    #[test]
    fn hello_asks_for_the_subscription_and_keeps_the_heartbeat() {
        assert_eq!(
            parse_event(r#"{"op":1,"d":{"heartbeat_interval":17500},"t":null}"#),
            SetEvent::Hello(Some(Duration::from_millis(17_500)))
        );
        assert_eq!(
            parse_event(r#"{"op":1,"d":{},"t":null}"#),
            SetEvent::Hello(None)
        );
    }

    #[test]
    fn only_the_rate_limit_close_asks_for_a_long_pause() {
        assert_eq!(close_delay(4007), Some(Duration::from_secs(300)));
        assert_eq!(close_delay(4006), None);
        assert_eq!(close_delay(1000), None);
    }

    #[test]
    fn a_dispatch_for_the_watched_set_is_a_change() {
        let text = format!(
            r#"{{"op":0,"d":{{"type":"emote_set.update","body":{{"id":"{SET_ID}","pushed":[{{"key":"emotes"}}]}}}}}}"#
        );
        assert_eq!(parse_event(&text), SetEvent::Changed(SET_ID.to_string()));
    }

    #[test]
    fn other_events_and_sets_are_ignored() {
        assert_eq!(
            parse_event(
                r#"{"op":0,"d":{"type":"emote_set.update","body":{"id":"01OTHER000000000000000000"}}}"#
            ),
            SetEvent::Changed("01OTHER000000000000000000".to_string())
        );
        assert_eq!(
            parse_event(r#"{"op":0,"d":{"type":"emote.create","body":{"id":"01A"}}}"#),
            SetEvent::Ignore
        );
        assert_eq!(
            parse_event(r#"{"op":0,"d":{"type":"emote_set.update","body":{}}}"#),
            SetEvent::Ignore
        );
        assert_eq!(parse_event(r#"{"op":5,"d":{}}"#), SetEvent::Ignore);
        assert_eq!(
            parse_event(r#"{"op":6,"d":{"message":"bad"}}"#),
            SetEvent::Error("bad".to_string())
        );
        assert_eq!(
            parse_event(r#"{"op":6,"d":{}}"#),
            SetEvent::Error("the server rejected the subscription".to_string())
        );
        assert_eq!(parse_event("not json"), SetEvent::Ignore);
    }

    #[test]
    fn a_close_or_reconnect_request_reopens_the_socket() {
        assert_eq!(parse_event(r#"{"op":4,"d":{}}"#), SetEvent::Reconnect);
        assert_eq!(
            parse_event(r#"{"op":7,"d":{"code":4006,"message":"restart"}}"#),
            SetEvent::Reconnect
        );
    }

    #[test]
    fn only_object_ids_open_a_socket() {
        assert!(valid_set_id(SET_ID));
        assert!(!valid_set_id(""));
        assert!(!valid_set_id("01HKF\""));
        assert!(!valid_set_id(&"A".repeat(41)));
    }

    /// A subscription error frame leaves the socket open but silent, so the
    /// watcher must treat it as a failed session and connect again.
    #[test]
    fn an_error_frame_reopens_the_socket() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (served, served_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            for attempt in 0..2u32 {
                let (stream, _) = listener.accept().unwrap();
                let mut socket = tungstenite::accept(stream).unwrap();
                socket
                    .send(tungstenite::Message::text(r#"{"op":1,"d":{}}"#))
                    .unwrap();
                socket
                    .send(tungstenite::Message::text(
                        r#"{"op":6,"d":{"message":"bad subscription"}}"#,
                    ))
                    .unwrap();
                // Report only after both frames are written. The test drops the
                // watcher on this signal, and a client close with the frames
                // still unread resets the link on Windows, which would fail the
                // send above at random.
                served.send(attempt).unwrap();
                let _ = socket.read();
            }
        });

        let watcher = super::SevenTvEvents::watch_url(&format!("ws://127.0.0.1:{port}"), SET_ID)
            .expect("a valid set opens a watcher");

        assert_eq!(served_rx.recv_timeout(Duration::from_secs(5)).ok(), Some(0));
        assert_eq!(
            served_rx.recv_timeout(Duration::from_secs(5)).ok(),
            Some(1),
            "the client did not reconnect after the error frame"
        );

        drop(watcher);
        server.join().unwrap();
    }

    /// A channel switch drops the old watcher while its thread is between
    /// connects. The thread must be gone once the switch is done.
    #[test]
    fn a_switch_during_a_refused_connect_leaves_no_thread() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // A bound then closed port refuses every connect at once.
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("ws://127.0.0.1:{port}");

        let watcher = super::SevenTvEvents::watch_url(&url, SET_ID).expect("a watcher");
        let deadline = Instant::now() + Duration::from_secs(2);
        while super::LIVE_THREADS.load(Ordering::SeqCst) != 1 {
            assert!(
                Instant::now() < deadline,
                "the watcher thread never started"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        drop(watcher);

        // A connect that is refused at the TCP layer can wait out its own
        // bound before the loop sees the stop flag, so allow that and the
        // backoff tick on top.
        let switched = Instant::now();
        let deadline = switched + crate::client::CONNECT_TIMEOUT + Duration::from_secs(3);
        while super::LIVE_THREADS.load(Ordering::SeqCst) != 0 {
            assert!(
                Instant::now() < deadline,
                "the old watcher thread outlived the switch by {:?}",
                switched.elapsed()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
