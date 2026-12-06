//! 7TV's EventAPI: one websocket per viewed channel's emote set, so an emote
//! added or removed mid-stream lands without a channel switch.
//!
//! A dispatch only says the set changed. The watcher refetches the set through
//! the same client, retry, and backoff as the join fetch and hands the whole
//! set to the app, so a rename or a flag change cannot leave a delta half
//! applied.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tungstenite::Message;

use crate::Error;
use crate::client::{is_timeout, reconnect_delay, set_read_timeout, sleep_unless_stopped};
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
const OP_END_OF_STREAM: u64 = 7;
const OP_SUBSCRIBE: u32 = 35;

/// One watched emote set. The socket thread owns the subscription and the
/// refetch, and the app takes the newest set on its next poll.
pub struct SevenTvEvents {
    latest: Arc<Mutex<Option<EmoteSet>>>,
    stop: Arc<AtomicBool>,
}

impl SevenTvEvents {
    /// Watch `set_id`. An id that is not a 7TV object id returns `None` rather
    /// than opening a socket that cannot subscribe.
    pub fn watch(set_id: &str) -> Option<Self> {
        if !valid_set_id(set_id) {
            return None;
        }

        let set_id = set_id.to_string();
        let latest = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_latest = latest.clone();
        let thread_stop = stop.clone();
        std::thread::spawn(move || run(&set_id, &thread_latest, &thread_stop));

        Some(Self { latest, stop })
    }

    /// The newest set since the last call, when 7TV reported a change.
    pub fn take_update(&self) -> Option<EmoteSet> {
        self.latest.lock().ok().and_then(|mut latest| latest.take())
    }
}

impl Drop for SevenTvEvents {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn run(set_id: &str, latest: &Mutex<Option<EmoteSet>>, stop: &Arc<AtomicBool>) {
    let mut attempt = 0u32;

    while !stop.load(Ordering::Relaxed) {
        // A failed socket is retried rather than reported: the set fetched at
        // join stays in place, and the next dispatch arrives after a reconnect.
        let heard = watch_once(set_id, latest, stop).unwrap_or(false);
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
    set_id: &str,
    latest: &Mutex<Option<EmoteSet>>,
    stop: &Arc<AtomicBool>,
) -> Result<bool, Error> {
    let (mut socket, _) = tungstenite::connect(EVENTS_URL)?;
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
    use std::time::Duration;

    use super::{SetEvent, close_delay, parse_event, subscribe_frame};
    use crate::seven_tv::valid_set_id;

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
            SetEvent::Ignore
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
}
