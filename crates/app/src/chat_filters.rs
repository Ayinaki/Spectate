//! The rules that keep a chat list readable. A message is checked once, where
//! its row is added, and a filtered row never reaches the list or its history.
//!
//! Three lines stay even with every filter on. Each is a deliberate exception:
//! the viewer's own message is the only proof a send worked, a mention is
//! addressed to the viewer, and a moderator's line is room guidance rather than
//! noise. Hiding any of them would cost more than the filter saves.

use spectate_chat::ChatMessage;
use spectate_store::Settings;

/// The character that starts a chat command.
pub(super) const COMMAND_PREFIX: char = '!';

/// Bots that Twitch does not badge, or badges only in some channels. The list
/// is short on purpose: a login is added only when the bot is common enough
/// that a viewer would want it gone.
pub(super) const KNOWN_BOTS: &[&str] = &[
    "nightbot",
    "streamelements",
    "streamlabs",
    "moobot",
    "fossabot",
    "sery_bot",
    "wizebot",
    "botrix",
    "commanderroot",
    "soundalerts",
    "own3d",
    "creatisbot",
    "kofistreambot",
    "dropgenie",
    "marblesbot",
    "pokemoncommunitygame",
];

/// The filter that would hide this message, or `None` when the row stays.
pub(super) fn hide_reason(
    message: &ChatMessage,
    settings: &Settings,
    viewer: Option<&str>,
) -> Option<&'static str> {
    let author = &message.author;

    if viewer.is_some_and(|login| author.login.eq_ignore_ascii_case(login)) {
        return None;
    }
    if is_moderator(message) {
        return None;
    }
    if viewer.is_some_and(|login| mentions(&message.text, login)) {
        return None;
    }

    let filters = &settings.chat_filters;
    if filters.hide_commands && message.text.trim_start().starts_with(COMMAND_PREFIX) {
        return Some("command");
    }
    if filters.hide_bots && is_bot(message) {
        return Some("bot");
    }
    if filters.hide_logins && is_listed_login(&filters.logins, &author.login) {
        return Some("login");
    }
    None
}

/// The broadcaster counts as a moderator here: the room owner's lines carry
/// the same authority as a mod's.
fn is_moderator(message: &ChatMessage) -> bool {
    message.author.badges.iter().any(|badge| {
        badge.name.eq_ignore_ascii_case("moderator")
            || badge.name.eq_ignore_ascii_case("broadcaster")
    })
}

/// Twitch's Chat Bot badge has the set id `bot-badge`. The older names are
/// kept because some badge feeds still use them.
fn is_bot(message: &ChatMessage) -> bool {
    message.author.badges.iter().any(|badge| {
        badge.name.eq_ignore_ascii_case("bot-badge")
            || badge.name.eq_ignore_ascii_case("bot")
            || badge.name.eq_ignore_ascii_case("verified-bot")
    }) || KNOWN_BOTS
        .iter()
        .any(|bot| bot.eq_ignore_ascii_case(&message.author.login))
}

/// A mention is `@login`, followed by the end of the text or a character that
/// cannot be part of a login. Matching the bare login would keep far more lines
/// than the viewer meant.
fn mentions(text: &str, login: &str) -> bool {
    let login = login.trim_start_matches('@').to_ascii_lowercase();
    if login.is_empty() {
        return false;
    }
    let text = text.to_ascii_lowercase();
    let needle = format!("@{login}");
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let end = from + at + needle.len();
        let boundary = text[end..]
            .chars()
            .next()
            .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
        if boundary {
            return true;
        }
        from = end;
    }
    false
}

/// The viewer's list accepts commas, spaces, and a leading `@`, so a pasted
/// list works as typed.
fn is_listed_login(list: &str, login: &str) -> bool {
    list.split(|ch: char| ch == ',' || ch.is_whitespace())
        .map(|entry| entry.trim().trim_start_matches('@'))
        .any(|entry| !entry.is_empty() && entry.eq_ignore_ascii_case(login))
}

#[cfg(test)]
mod tests {
    use super::{hide_reason, is_bot};
    use spectate_chat::{Author, Badge, ChatMessage};
    use spectate_store::Settings;

    fn message(login: &str, text: &str) -> ChatMessage {
        ChatMessage {
            id: format!("{login}:{text}"),
            author: Author {
                name: login.to_string(),
                login: login.to_string(),
                color: None,
                badges: Vec::new(),
            },
            text: text.to_string(),
            emotes: Vec::new(),
            sent_at: None,
            reply: None,
        }
    }

    fn with_badge(mut message: ChatMessage, badge: &str) -> ChatMessage {
        message.author.badges.push(Badge {
            name: badge.to_string(),
            version: "1".to_string(),
        });
        message
    }

    #[test]
    fn a_command_is_hidden_only_with_the_switch_on() {
        let mut settings = Settings::default();
        let command = message("viewer", "!drops");

        assert_eq!(hide_reason(&command, &settings, None), Some("command"));
        settings.chat_filters.hide_commands = false;
        assert_eq!(hide_reason(&command, &settings, None), None);

        let plain = message("viewer", "hello chat");
        settings.chat_filters.hide_commands = true;
        assert_eq!(hide_reason(&plain, &settings, None), None);
    }

    #[test]
    fn a_twitch_bot_badge_hides_the_row() {
        let mut settings = Settings::default();
        settings.chat_filters.hide_bots = true;

        let bot = with_badge(message("somebot", "Welcome!"), "bot-badge");
        assert_eq!(hide_reason(&bot, &settings, None), Some("bot"));
        assert!(is_bot(&bot));

        settings.chat_filters.hide_bots = false;
        assert_eq!(hide_reason(&bot, &settings, None), None);
    }

    #[test]
    fn a_common_bot_login_needs_no_badge() {
        let mut settings = Settings::default();
        settings.chat_filters.hide_bots = true;

        let bot = message("Nightbot", "The command is on cooldown.");
        assert_eq!(hide_reason(&bot, &settings, None), Some("bot"));
    }

    #[test]
    fn the_viewers_login_list_is_case_and_punctuation_tolerant() {
        let mut settings = Settings::default();
        settings.chat_filters.hide_logins = true;
        settings.chat_filters.logins = " @SomeViewer, nightbot  another_one ".to_string();

        assert_eq!(
            hide_reason(&message("someviewer", "hi"), &settings, None),
            Some("login")
        );
        assert_eq!(
            hide_reason(&message("another_one", "hi"), &settings, None),
            Some("login")
        );
        assert_eq!(
            hide_reason(&message("not_listed", "hi"), &settings, None),
            None
        );

        settings.chat_filters.hide_logins = false;
        assert_eq!(
            hide_reason(&message("someviewer", "hi"), &settings, None),
            None
        );
    }

    #[test]
    fn own_moderator_and_mention_lines_stay() {
        let mut settings = Settings::default();
        settings.chat_filters.hide_commands = true;
        settings.chat_filters.hide_bots = true;
        settings.chat_filters.hide_logins = true;
        settings.chat_filters.logins = "viewer".to_string();

        let own = message("viewer", "!my own command");
        assert_eq!(hide_reason(&own, &settings, Some("viewer")), None);

        let mentioned = message("other", "!hey @viewer look");
        assert_eq!(hide_reason(&mentioned, &settings, Some("viewer")), None);

        let moderator = with_badge(message("modperson", "!rules"), "moderator");
        assert_eq!(hide_reason(&moderator, &settings, Some("viewer")), None);

        let broadcaster = with_badge(message("channel", "!raid"), "broadcaster");
        assert_eq!(hide_reason(&broadcaster, &settings, Some("viewer")), None);
    }

    #[test]
    fn a_mention_must_end_at_a_login_boundary() {
        let settings = Settings::default();
        let prefix = message("other", "!hey @viewer_two look");
        assert_eq!(
            hide_reason(&prefix, &settings, Some("viewer")),
            Some("command")
        );

        let bare = message("other", "!hey viewer look");
        assert_eq!(
            hide_reason(&bare, &settings, Some("viewer")),
            Some("command")
        );
    }
}
