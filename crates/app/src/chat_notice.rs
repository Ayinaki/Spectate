//! Which chat statuses take the composer's notice row, and how that row reads.
//!
//! The header label is 70 px wide, so a refused send or a refused connect is
//! cut to a fragment there. The row above the composer is where the cause is
//! read in full, and it gives the chat rows their space back after a few
//! seconds. The choice and the wrap live here, away from the shell, so a test
//! can cover both without a window.

use std::time::{Duration, Instant};

/// How long a fault notice rests before it gives the chat rows their space
/// back. The same cause does not return on its own; a new one starts this
/// again.
pub const LINGER: Duration = Duration::from_secs(12);

/// The statuses that begin with a cause, built in the shell from a socket
/// error or a Twitch notice.
const FAULT_PREFIXES: [&str; 3] = ["Chat unavailable: ", "Twitch: ", "Reconnecting: "];

/// A dropped send names its count first, so it is found by this phrase rather
/// than by a prefix.
const DROPPED_SEND: &str = "not sent";

/// The notice's padding on each side, in pixels.
const ROW_PADDING: f32 = 12.0;

/// About the average advance of the notice's 10 px text.
const CHAR_WIDTH: f32 = 5.5;

/// The narrowest and widest line the row asks for, so a tiny or huge column
/// still reads as a sentence.
const MIN_CHARS: usize = 24;
const MAX_CHARS: usize = 80;

/// True when the status names a cause the viewer has to read: a refused
/// connect, a refused or dropped send, or a Twitch refusal. The ordinary
/// states (connected, connecting, offline) stay in the header's short label.
pub fn is_fault(status: &str) -> bool {
    FAULT_PREFIXES
        .iter()
        .any(|prefix| status.starts_with(prefix))
        || status.contains(DROPPED_SEND)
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
/// cannot push the composer down or stay half shown.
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
    use super::{LINGER, Notice, chars_per_line, is_fault, lines};
    use std::time::{Duration, Instant};

    fn at(seconds: u64) -> Instant {
        Instant::now() + Duration::from_secs(seconds)
    }

    const REFUSAL: &str = "Twitch: You are sending messages too quickly. Take a break, then try again in a few seconds.";

    #[test]
    fn every_real_status_is_classified() {
        for fault in [
            "Chat unavailable: connection refused. Retrying in 5s.",
            "Twitch: Login authentication failed",
            "Reconnecting: the socket closed",
            "3 messages not sent. Reconnecting now.",
            "1 message not sent. Reconnecting: the socket closed",
            "Message not sent. Chat is offline and reconnecting.",
        ] {
            assert!(is_fault(fault), "a cause: {fault}");
        }
        for plain in [
            "Connected",
            "Connecting...",
            "Chat offline",
            "Loading VOD...",
            "VOD chat replay is off.",
            "Message copied",
            "Username copied",
            "Wait 12s before sending again.",
        ] {
            assert!(!is_fault(plain), "a plain state: {plain}");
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

        let other = "Chat unavailable: host timed out. Retrying in 5s.";
        assert!(notice.follow(other, at(8)), "the row stays on");
        assert_eq!(notice.text(at(8)), Some(other));
        assert_eq!(notice.text(at(19)), Some(other));
        assert!(notice.follow(other, at(20)));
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
