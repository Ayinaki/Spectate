//! The rows a channel had when it was last open, kept in memory so a return
//! to that channel shows them again.
//!
//! Nothing here reaches the disk. A channel leaves when newer channels crowd
//! it out, and a channel with no rows keeps no slot at all.

use std::collections::VecDeque;

/// How many channels the buffer holds. The oldest leaves when one more
/// arrives.
pub(super) const CHANNELS: usize = 10;

/// How many rows the buffer keeps per channel. The oldest leave first.
pub(super) const ROWS: usize = 200;

/// The rows of the channels watched most recently, newest channel first.
pub(super) struct ChatHistory<T> {
    channels: VecDeque<Stored<T>>,
}

struct Stored<T> {
    channel: String,
    rows: VecDeque<T>,
}

impl<T> ChatHistory<T> {
    pub(super) fn new() -> Self {
        Self {
            channels: VecDeque::new(),
        }
    }

    /// The number of channels currently held in the buffer.
    pub(super) fn channels(&self) -> usize {
        self.channels.len()
    }

    /// Keep the rows a channel ended with. This replaces what the buffer held
    /// for it, and storing no rows forgets the channel, so the clear action
    /// leaves nothing behind.
    pub(super) fn store(&mut self, channel: &str, rows: Vec<T>) {
        self.channels.retain(|stored| stored.channel != channel);
        if rows.is_empty() {
            return;
        }
        let mut rows = VecDeque::from(rows);
        while rows.len() > ROWS {
            rows.pop_front();
        }
        self.channels.push_front(Stored {
            channel: channel.to_string(),
            rows,
        });
        self.channels.truncate(CHANNELS);
    }

    /// The rows a channel had, oldest first, or nothing when it is not in the
    /// buffer. The channel leaves the buffer and takes its place back when it
    /// is stored again.
    pub(super) fn take(&mut self, channel: &str) -> Vec<T> {
        let Some(index) = self
            .channels
            .iter()
            .position(|stored| stored.channel == channel)
        else {
            return Vec::new();
        };
        self.channels
            .remove(index)
            .map(|stored| Vec::from(stored.rows))
            .unwrap_or_default()
    }

    /// The row count the buffer holds for a channel, for tests.
    #[cfg(test)]
    fn rows_of(&self, channel: &str) -> Option<usize> {
        self.channels
            .iter()
            .find(|stored| stored.channel == channel)
            .map(|stored| stored.rows.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spectate_chat::{Author, ChatMessage};

    fn message(id: &str, text: &str) -> ChatMessage {
        ChatMessage {
            id: id.to_string(),
            author: Author {
                name: "Crayon".to_string(),
                login: "crayon_fps".to_string(),
                color: None,
                badges: Vec::new(),
            },
            text: text.to_string(),
            emotes: Vec::new(),
            sent_at: None,
            reply: None,
        }
    }

    #[test]
    fn a_channel_keeps_its_newest_two_hundred_rows() {
        let mut history = ChatHistory::new();
        let rows = (0..250)
            .map(|index| message(&format!("m{index}"), "hi"))
            .collect();
        history.store("crayon_fps", rows);

        assert_eq!(history.rows_of("crayon_fps"), Some(ROWS));
        let rows = history.take("crayon_fps");
        assert_eq!(rows.len(), ROWS);
        assert_eq!(rows.first().map(|row| row.id.as_str()), Some("m50"));
        assert_eq!(rows.last().map(|row| row.id.as_str()), Some("m249"));
    }

    #[test]
    fn ten_channels_stay_and_the_oldest_leaves() {
        let mut history = ChatHistory::new();
        for index in 0..11 {
            history.store(&format!("channel_{index}"), vec![message("m", "hi")]);
        }

        assert_eq!(history.channels(), CHANNELS);
        assert_eq!(history.rows_of("channel_0"), None);
        assert_eq!(history.rows_of("channel_1"), Some(1));
        assert_eq!(history.rows_of("channel_10"), Some(1));
    }

    #[test]
    fn storing_a_channel_again_replaces_its_rows() {
        let mut history = ChatHistory::new();
        history.store(
            "crayon_fps",
            vec![message("m1", "one"), message("m2", "two")],
        );
        history.store("crayon_fps", vec![message("m3", "three")]);

        let rows = history.take("crayon_fps");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "m3");
    }

    #[test]
    fn an_empty_store_forgets_the_channel() {
        let mut history = ChatHistory::new();
        history.store("crayon_fps", vec![message("m1", "hi")]);
        history.store("crayon_fps", Vec::new());

        assert_eq!(history.rows_of("crayon_fps"), None);
        assert!(history.take("crayon_fps").is_empty());
    }

    #[test]
    fn a_channel_that_was_never_stored_returns_nothing() {
        let mut history: ChatHistory<ChatMessage> = ChatHistory::new();
        assert!(history.take("crayon_fps").is_empty());
    }

    /// The mention tint is worked out from the text and the viewer's login at
    /// paint time, so a restored row keeps it as long as the row's text and
    /// author survive the buffer.
    #[test]
    fn a_restored_message_keeps_its_mention() {
        let mut history = ChatHistory::new();
        history.store(
            "crayon_fps",
            vec![message("m1", "hello @crayon_fps, look at this")],
        );

        let rows = history.take("crayon_fps");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].author.login, "crayon_fps");
        assert!(spectate_chat::mentions(
            &rows[0].text,
            &rows[0].author.login
        ));
        assert!(!spectate_chat::mentions(&rows[0].text, "someone_else"));
    }
}
