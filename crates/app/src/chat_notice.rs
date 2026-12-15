//! Which chat statuses open the notice panel, and how that panel reads.
//!
//! The header label is 70 px wide, so a refused send or a refused connect is
//! cut to a fragment there. The notice panel over the video is where the cause
//! is read in full, and it gives the chat rows their space back after a few
//! seconds. The status strings and the choice live here, away from the shell,
//! so the writer and the classifier read the same text, and a test can cover
//! both without a window.

use std::time::{Duration, Instant};

/// How long a fault notice rests before it gives the chat rows their space
/// back. The same cause does not return on its own; a new one starts this
/// again.
pub const LINGER: Duration = Duration::from_secs(12);

// Every chat status the shell writes. The shell builds each one from these, so
// a cause cannot end up in the header's short label by a wording change.

/// The socket is up and the room is joined.
pub const CONNECTED: &str = "Connected";
/// The socket is opening for a channel or a retry.
pub const CONNECTING: &str = "Connecting...";
/// No chat is running: a channel switch, a stopped chat, or an ended stream.
pub const OFFLINE: &str = "Chat offline";
/// A VOD is open and its replay is still loading.
pub const LOADING_VOD: &str = "Loading VOD...";
/// A VOD is open with chat replay switched off.
pub const VOD_REPLAY_OFF: &str = "VOD chat replay is off.";
/// A VOD replay is running.
pub const REPLAY: &str = "Replay";
/// The two copy confirmations and the name copy on the person card.
pub const COPIED_MESSAGE: &str = "Message copied";
pub const COPIED_USERNAME: &str = "Username copied";
pub const COPIED_NAME: &str = "Name copied";
/// A send that has to wait for slow mode or the local send budget.
pub const WAIT: &str = "Wait {}s before sending again.";

/// A connect that failed, with the delay before the next try.
pub const CONNECT_FAILED: &str = "Chat did not connect. Retrying in {}s.";
/// The socket dropped with nothing queued.
pub const DISCONNECTED: &str = "Chat disconnected. Reconnecting now.";
/// The socket dropped with queued sends, and the count comes first.
pub const DROPPED_SEND: &str = "{} message{} not sent. Reconnecting now.";
/// A send attempted while chat is not connected.
pub const SEND_OFFLINE: &str = "Message not sent. Chat is offline and reconnecting.";
/// A refusal Twitch wrote, with its reason.
pub const TWITCH_REFUSAL: &str = "Twitch: {}";

/// The status for a refused connect at `seconds` before the next try.
pub fn connect_failed(seconds: u64) -> String {
    CONNECT_FAILED.replacen("{}", &seconds.to_string(), 1)
}

/// The status for `count` queued sends the dropped socket never carried.
pub fn dropped_send(count: usize) -> String {
    DROPPED_SEND.replacen("{}", &count.to_string(), 1).replacen(
        "{}",
        if count == 1 { "" } else { "s" },
        1,
    )
}

/// The status for a refusal Twitch wrote.
pub fn twitch_refusal(reason: &str) -> String {
    TWITCH_REFUSAL.replacen("{}", reason, 1)
}

/// The status for a send that has to wait `seconds`.
pub fn wait(seconds: u64) -> String {
    WAIT.replacen("{}", &seconds.to_string(), 1)
}

/// The statuses that open the row, in the shell's own words. `DROPPED_SEND`
/// is found by its phrase instead, because its first words are a count.
const FAULT_TEMPLATES: [&str; 4] = [CONNECT_FAILED, DISCONNECTED, SEND_OFFLINE, TWITCH_REFUSAL];

/// A dropped send names its count first, so it is found by this phrase rather
/// than by a prefix.
const NOT_SENT: &str = "not sent";

/// The head of a status the shell fills in, up to its first slot.
fn head(template: &str) -> &str {
    template.split('{').next().unwrap_or(template)
}

/// The notice's padding on each side, in pixels.
const ROW_PADDING: f32 = 12.0;

/// About the average advance of the notice's 10 px text.
const CHAR_WIDTH: f32 = 5.5;

/// The narrowest and widest line the row asks for, so a tiny or huge column
/// still reads as a sentence.
const MIN_CHARS: usize = 24;
const MAX_CHARS: usize = 80;

/// True when the status names a cause the viewer has to read: a refused or
/// dropped connect, a refused or dropped send, or a Twitch refusal. The
/// ordinary states (connected, loading, offline) stay in the header's short
/// label.
pub fn is_fault(status: &str) -> bool {
    FAULT_TEMPLATES
        .iter()
        .any(|template| status.starts_with(head(template)))
        || status.contains(NOT_SENT)
}

/// Characters per notice line for a chat column `width` pixels wide. A
/// non-finite width falls back to a mid range line.
pub fn chars_per_line(width: f32) -> usize {
    if !width.is_finite() {
        return (MIN_CHARS + MAX_CHARS) / 2;
    }
    let chars = (width - 2.0 * ROW_PADDING) / CHAR_WIDTH;
    if chars.is_finite() {
        (chars.floor() as usize).clamp(MIN_CHARS, MAX_CHARS)
    } else {
        (MIN_CHARS + MAX_CHARS) / 2
    }
}

/// The notice's lines, one or two, word-wrapped to `chars` per line. Text
/// past the second line is cut at a word and ends in "...", so a long cause
/// cannot grow the panel without bound or stay half shown.
pub fn lines(text: &str, chars: usize) -> Vec<String> {
    let width = chars.max(1);
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let mut rest = word;
        while !rest.is_empty() {
            let used = current.chars().count() + usize::from(!current.is_empty());
            let room = width.saturating_sub(used);
            if rest.chars().count() <= room {
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(rest);
                break;
            }
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
                continue;
            }
            // A word wider than a whole line is cut, so no row is left blank.
            let head = take_chars(rest, width);
            out.push(head.to_string());
            rest = &rest[head.len()..];
        }
    }
    if !current.is_empty() {
        out.push(current);
    }

    if out.len() <= 2 {
        return out;
    }
    out.truncate(2);
    if let Some(second) = out.last_mut() {
        *second = truncated(second, width);
    }
    out
}

/// The second line of a notice that does not fit, cut at a word and marked
/// with the cut so it cannot read as the whole cause.
fn truncated(line: &str, width: usize) -> String {
    if width <= 3 {
        return take_chars(line, width).to_string();
    }
    let room = width - 3;
    let head = take_chars(line, room);
    // A cut inside a word backs up to its start, so the line never ends in
    // half a word. A line that already fits keeps its last word.
    let cut = if line.chars().count() > room {
        head.rfind(' ').map_or(head, |at| &head[..at])
    } else {
        head
    };
    format!("{}...", cut.trim_end())
}

/// The first `count` characters of `text`, on a character boundary.
fn take_chars(text: &str, count: usize) -> &str {
    match text.char_indices().nth(count) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

/// The fault notice on screen: the status it follows and when the row goes
/// away. The shell passes the moment in, so the linger is testable.
#[derive(Debug, Default)]
pub struct Notice {
    /// The status the row follows.
    followed: Option<String>,
    /// When the row goes away. None means the row is down, which is also the
    /// resting state after the linger and after a plain status.
    until: Option<Instant>,
}

impl Notice {
    /// The row's text at `now`, or None when the row is down.
    pub fn text(&self, now: Instant) -> Option<&str> {
        let followed = self.followed.as_deref()?;
        self.until.filter(|until| now < *until).map(|_| followed)
    }

    /// Follow the chat status. A new fault text starts the linger again, a
    /// plain status clears the row, and a cause that outlives its linger stays
    /// down while it is still the status. True when the row went on or off
    /// screen, or showed a different cause, so the caller repaints only then.
    pub fn follow(&mut self, status: &str, now: Instant) -> bool {
        // A set deadline means the row was on screen at the last poll, which is
        // the state this call changes.
        let before = self.until.is_some();
        let new_text = self.followed.as_deref() != Some(status);
        if new_text {
            self.followed = Some(status.to_string());
            self.until = is_fault(status).then(|| now + LINGER);
        } else if self.until.is_some_and(|until| now >= until) {
            self.until = None;
        }
        let shown = self.until.is_some();
        shown != before || (shown && new_text)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CONNECTED, CONNECTING, COPIED_MESSAGE, COPIED_NAME, COPIED_USERNAME, DISCONNECTED, LINGER,
        LOADING_VOD, Notice, OFFLINE, REPLAY, SEND_OFFLINE, VOD_REPLAY_OFF, chars_per_line,
        connect_failed, dropped_send, is_fault, lines, twitch_refusal, wait,
    };
    use std::time::{Duration, Instant};

    fn at(seconds: u64) -> Instant {
        Instant::now() + Duration::from_secs(seconds)
    }

    const REFUSAL: &str = "Twitch: You are sending messages too quickly. Take a break, then try again in a few seconds.";

    /// Every fault status the shell can write, built the way the shell builds
    /// it.
    fn shell_faults() -> Vec<String> {
        vec![
            connect_failed(5),
            DISCONNECTED.to_string(),
            dropped_send(1),
            dropped_send(3),
            SEND_OFFLINE.to_string(),
            twitch_refusal("Login authentication failed"),
        ]
    }

    #[test]
    fn every_status_the_shell_writes_is_classified() {
        for fault in shell_faults() {
            assert!(is_fault(&fault), "a cause: {fault}");
        }
        let mut plain = vec![
            CONNECTED.to_string(),
            CONNECTING.to_string(),
            OFFLINE.to_string(),
            LOADING_VOD.to_string(),
            VOD_REPLAY_OFF.to_string(),
            REPLAY.to_string(),
            COPIED_MESSAGE.to_string(),
            COPIED_USERNAME.to_string(),
            COPIED_NAME.to_string(),
        ];
        plain.push(wait(12));
        for plain in plain {
            assert!(!is_fault(&plain), "a plain state: {plain}");
        }
    }

    #[test]
    fn every_fault_lands_in_the_row_with_its_whole_text() {
        for status in shell_faults() {
            let mut notice = Notice::default();
            assert!(notice.follow(&status, at(0)), "the row came on: {status}");
            assert_eq!(notice.text(at(0)), Some(status.as_str()));
            // A wide column shows the whole cause, not a fragment of it.
            assert_eq!(lines(&status, chars_per_line(420.0)).join(" "), status);
            assert!(
                notice.follow(&status, at(LINGER.as_secs())),
                "the row went off: {status}"
            );
            assert_eq!(notice.text(at(LINGER.as_secs())), None);
        }
    }

    #[test]
    fn a_short_refusal_is_one_line() {
        let wrapped = lines("Twitch: Login authentication failed", 40);
        assert_eq!(wrapped, ["Twitch: Login authentication failed"]);
    }

    #[test]
    fn a_long_refusal_takes_two_lines_and_names_the_cut() {
        let wrapped = lines(REFUSAL, 40);
        assert_eq!(wrapped.len(), 2);
        assert!(wrapped[1].ends_with("..."), "{:?}", wrapped);
        assert!(
            wrapped.iter().all(|line| line.chars().count() <= 40),
            "{wrapped:?}"
        );
    }

    #[test]
    fn a_word_that_fits_is_not_split() {
        let wrapped = lines("Chat unavailable: connection refused", 20);
        assert_eq!(wrapped, ["Chat unavailable:", "connection refused"]);
    }

    #[test]
    fn an_overlong_word_is_hard_split() {
        let wrapped = lines("abcdefghijkl", 6);
        assert_eq!(wrapped, ["abcdef", "ghijkl"]);
    }

    #[test]
    fn no_line_is_wider_than_the_budget() {
        for chars in [24, 40, 80] {
            for text in ["", "Connected", REFUSAL] {
                for line in lines(text, chars) {
                    assert!(line.chars().count() <= chars, "{line:?} at {chars}");
                    assert!(!line.is_empty());
                }
            }
        }
    }

    #[test]
    fn the_line_budget_follows_the_column_width() {
        assert_eq!(chars_per_line(220.0), 35);
        assert_eq!(chars_per_line(420.0), 72);
        assert_eq!(chars_per_line(10.0), 24);
        assert_eq!(chars_per_line(4000.0), 80);
        assert_eq!(chars_per_line(f32::NAN), 52);
        assert_eq!(chars_per_line(f32::INFINITY), 52);
    }

    #[test]
    fn the_notice_rests_for_its_linger() {
        let mut notice = Notice::default();
        assert_eq!(notice.text(at(0)), None);

        assert!(notice.follow(REFUSAL, at(0)), "the row came on");
        assert_eq!(notice.text(at(0)), Some(REFUSAL));
        assert!(!notice.follow(REFUSAL, at(11)), "still resting, no change");

        // The poll loop passes the deadline once, which takes the row down.
        assert!(notice.follow(REFUSAL, at(12)), "the row went off");
        assert_eq!(notice.text(at(12)), None);
        assert_eq!(LINGER, Duration::from_secs(12));
    }

    #[test]
    fn the_same_cause_does_not_return_after_its_linger() {
        let mut notice = Notice::default();
        notice.follow(REFUSAL, at(0));
        notice.follow(REFUSAL, at(12));

        assert!(!notice.follow(REFUSAL, at(13)));
        assert_eq!(notice.text(at(13)), None);
    }

    #[test]
    fn a_new_cause_starts_the_linger_again() {
        let mut notice = Notice::default();
        notice.follow(REFUSAL, at(0));

        let other = dropped_send(2);
        assert!(notice.follow(&other, at(8)), "the row stays on");
        assert_eq!(notice.text(at(8)), Some(other.as_str()));
        assert_eq!(notice.text(at(19)), Some(other.as_str()));
        assert!(notice.follow(&other, at(20)));
        assert_eq!(notice.text(at(20)), None);
    }

    #[test]
    fn a_plain_status_shows_nothing() {
        let mut notice = Notice::default();
        notice.follow(REFUSAL, at(0));

        assert!(notice.follow("Connected", at(1)), "the row went off");
        assert_eq!(notice.text(at(1)), None);
        assert!(!notice.follow("Chat offline", at(2)));

        // A copy confirmation is not a cause either.
        assert!(!notice.follow("Message copied", at(2)));
        assert_eq!(notice.text(at(2)), None);
    }
}
