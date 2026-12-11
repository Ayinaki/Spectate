use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub id: String,
    pub author: Author,
    pub text: String,
    pub emotes: Vec<NativeEmote>,
    /// Twitch's `tmi-sent-ts`, in Unix epoch milliseconds. A replay comment
    /// takes the comment's `createdAt` in the same milliseconds, and a local
    /// echo carries no server time, so it leaves this empty.
    pub sent_at: Option<u64>,
    /// The message this one answers, when Twitch sent the reply tags. A replay
    /// comment and a local echo carry no parent. Boxed so one reply does not
    /// grow every `ParsedLine`.
    pub reply: Option<Box<ReplyContext>>,
}

/// The parent of a reply, from Twitch's `reply-parent-*` tags. The body is the
/// plain text Twitch sent, so an emote in it is its name, not an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyContext {
    pub login: String,
    pub display_name: String,
    pub message_id: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    pub name: String,
    /// The Twitch login handle. The row shows `name`, but a copy, a mention,
    /// or a command needs this one.
    pub login: String,
    pub color: Option<String>,
    pub badges: Vec<Badge>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeEmote {
    pub id: String,
    pub name: String,
    pub start: usize,
    pub end: usize,
}

/// The room modes carried by `ROOMSTATE`. Twitch sends every mode on join and
/// only the changed keys afterwards, so an update keeps the absent tags
/// instead of guessing their values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomModes {
    pub emote_only: bool,
    pub slow_seconds: u32,
    pub followers_only: bool,
    pub subs_only: bool,
}

impl RoomModes {
    /// Apply the modes one `ROOMSTATE` carried and leave the rest alone.
    pub fn apply(&mut self, update: &RoomStateUpdate) {
        if let Some(value) = update.emote_only {
            self.emote_only = value;
        }
        if let Some(value) = update.slow_seconds {
            self.slow_seconds = value;
        }
        if let Some(value) = update.followers_only {
            self.followers_only = value;
        }
        if let Some(value) = update.subs_only {
            self.subs_only = value;
        }
    }
}

/// The subset of room modes one `ROOMSTATE` line reported.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomStateUpdate {
    pub room_id: Option<String>,
    pub emote_only: Option<bool>,
    pub slow_seconds: Option<u32>,
    /// `-1` is off, `0` is any follower, and a positive value is a minimum
    /// follow age in minutes.
    pub followers_only: Option<bool>,
    pub subs_only: Option<bool>,
}

/// A raid announced by `USERNOTICE` with `msg-id=raid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaidNotice {
    pub display_name: String,
    pub login: String,
    /// Absent when Twitch left the tag out or it is not a number.
    pub viewers: Option<u32>,
    pub color: Option<String>,
}

impl RaidNotice {
    /// The sentence that follows the raider's name in a chat row.
    pub fn text(&self) -> String {
        match self.viewers {
            Some(1) => "is raiding with 1 viewer".to_string(),
            Some(count) => format!("is raiding with {count} viewers"),
            None => "is raiding".to_string(),
        }
    }
}

/// A sub, resub, gift, or announcement from `USERNOTICE`, shown as one system
/// row. Raids take `RaidNotice` instead, because their row can open the
/// raider's channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserNotice {
    /// Twitch's `id` tag, or an id derived from the line when it carries none.
    pub message_id: String,
    /// The user's login, for a mention or a channel open. Empty when the line
    /// carried neither `login` nor `display-name`.
    pub login: String,
    /// The sentence Twitch wrote in `system-msg`, or the trailing text when the
    /// line had no `system-msg`.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedLine {
    Message {
        room_id: Option<String>,
        message: ChatMessage,
    },
    RoomState(RoomStateUpdate),
    Notice {
        message_id: Option<String>,
        channel: Option<String>,
        text: String,
    },
    /// A moderator deleted one message. Twitch sometimes omits the id.
    ClearMessage {
        message_id: Option<String>,
    },
    /// A `/clear` (no target) or a timeout (the trailing login).
    ClearChat {
        target: Option<String>,
    },
    /// A raid, which keeps its own row so it can open the raider's channel.
    Raid(RaidNotice),
    /// A sub, resub, gift, or announcement.
    UserNotice(UserNotice),
    Ping(String),
    Reconnect,
    Ignore,
}

pub fn parse_line(line: &str) -> ParsedLine {
    let line = line.trim_end_matches(['\r', '\n']);
    let mut rest = line;

    let tags = if let Some(after) = rest.strip_prefix('@') {
        let Some((tag_text, tail)) = after.split_once(' ') else {
            return ParsedLine::Ignore;
        };
        rest = tail;
        parse_tags(tag_text)
    } else {
        HashMap::new()
    };

    let mut prefix_login = "";
    if let Some(after) = rest.strip_prefix(':') {
        let Some((prefix, tail)) = after.split_once(' ') else {
            return ParsedLine::Ignore;
        };
        prefix_login = prefix.split_once('!').map(|(login, _)| login).unwrap_or("");
        rest = tail;
    }

    let (command, tail) = rest.split_once(' ').unwrap_or((rest, ""));
    let command = command.to_ascii_uppercase();

    match command.as_str() {
        "PING" => ParsedLine::Ping(tail.trim_start_matches(':').to_string()),
        "RECONNECT" => ParsedLine::Reconnect,
        "ROOMSTATE" => ParsedLine::RoomState(room_state_from_tags(&tags)),
        "NOTICE" => {
            let (middle, trailing) = split_trailing(tail);
            let Some(text) = trailing else {
                return ParsedLine::Ignore;
            };
            let target = middle.split_whitespace().last().unwrap_or("");
            ParsedLine::Notice {
                message_id: tags.get("msg-id").filter(|id| !id.is_empty()).cloned(),
                channel: target
                    .strip_prefix('#')
                    .filter(|channel| !channel.is_empty())
                    .map(str::to_string),
                text,
            }
        }
        "CLEARMSG" => ParsedLine::ClearMessage {
            message_id: tags
                .get("target-msg-id")
                .filter(|id| !id.is_empty())
                .cloned(),
        },
        "CLEARCHAT" => {
            let (_, trailing) = split_trailing(tail);
            ParsedLine::ClearChat {
                target: trailing.filter(|target| !target.is_empty()),
            }
        }
        "USERNOTICE" => match raid_from_tags(&tags) {
            Some(raid) => ParsedLine::Raid(raid),
            None => {
                let (_, trailing) = split_trailing(tail);
                user_notice_from_tags(&tags, trailing)
                    .map_or(ParsedLine::Ignore, ParsedLine::UserNotice)
            }
        },
        "PRIVMSG" => {
            if tags.is_empty() {
                return ParsedLine::Ignore;
            }
            let (middle, trailing) = split_trailing(tail);
            let Some(text) = trailing else {
                return ParsedLine::Ignore;
            };
            if !middle
                .split_whitespace()
                .any(|param| param.starts_with('#'))
            {
                return ParsedLine::Ignore;
            }

            let room_id = tags.get("room-id").filter(|id| !id.is_empty()).cloned();
            ParsedLine::Message {
                room_id,
                message: message_from_tags(&tags, &text, prefix_login),
            }
        }
        _ => ParsedLine::Ignore,
    }
}

/// The `USERNOTICE` ids that become one system row. A raid is parsed before
/// this, and every other id is ignored, so a new kind of notice cannot appear
/// as an unexplained line.
const SYSTEM_MSG_IDS: [&str; 5] = [
    "subscription",
    "resub",
    "subgift",
    "submysterygift",
    "announcement",
];

fn user_notice_from_tags(
    tags: &HashMap<String, String>,
    trailing: Option<String>,
) -> Option<UserNotice> {
    let msg_id = tags.get("msg-id").filter(|id| !id.is_empty())?;
    if !SYSTEM_MSG_IDS.contains(&msg_id.as_str()) {
        return None;
    }
    // `system-msg` carries the sentence with the tier and the month count. The
    // trailing text is the user's own message, which some notices omit.
    let text = tags
        .get("system-msg")
        .filter(|text| !text.is_empty())
        .cloned()
        .or(trailing)
        .filter(|text| !text.is_empty())?;
    let login = tags
        .get("login")
        .filter(|login| !login.is_empty())
        .or_else(|| tags.get("display-name").filter(|name| !name.is_empty()))
        .cloned()
        .unwrap_or_default();

    Some(UserNotice {
        message_id: message_id(tags, &login, &text),
        login,
        text,
    })
}

fn raid_from_tags(tags: &HashMap<String, String>) -> Option<RaidNotice> {
    if tags.get("msg-id").map(String::as_str) != Some("raid") {
        return None;
    }
    // Without the login the row has no channel to open, so the line is no use.
    let login = tags
        .get("msg-param-login")
        .filter(|login| !login.is_empty())?
        .clone();
    let display_name = tags
        .get("msg-param-displayName")
        .filter(|name| !name.is_empty())
        .cloned()
        .unwrap_or_else(|| login.clone());

    Some(RaidNotice {
        display_name,
        login,
        viewers: tags
            .get("msg-param-viewerCount")
            .and_then(|count| count.trim().parse::<u32>().ok()),
        color: tags.get("color").filter(|color| !color.is_empty()).cloned(),
    })
}

fn room_state_from_tags(tags: &HashMap<String, String>) -> RoomStateUpdate {
    RoomStateUpdate {
        room_id: tags.get("room-id").filter(|id| !id.is_empty()).cloned(),
        emote_only: tags.get("emote-only").map(|value| value != "0"),
        slow_seconds: tags.get("slow").and_then(|value| value.parse().ok()),
        followers_only: tags
            .get("followers-only")
            .and_then(|value| value.parse::<i32>().ok())
            .map(|minutes| minutes >= 0),
        subs_only: tags.get("subs-only").map(|value| value != "0"),
    }
}

fn split_trailing(input: &str) -> (&str, Option<String>) {
    match input.find(" :") {
        Some(index) => (&input[..index], Some(input[index + 2..].to_string())),
        None => (input, None),
    }
}

fn message_from_tags(
    tags: &HashMap<String, String>,
    raw_text: &str,
    prefix_login: &str,
) -> ChatMessage {
    let text = strip_action(raw_text);
    let name = tags
        .get("display-name")
        .filter(|name| !name.is_empty())
        .cloned()
        .or_else(|| tags.get("login").cloned())
        .unwrap_or_else(|| "anonymous".to_string());
    // Twitch sends the login as a tag. The prefix covers a line without it,
    // and the shown name is the last resort.
    let login = tags
        .get("login")
        .filter(|login| !login.is_empty())
        .cloned()
        .unwrap_or_else(|| prefix_login.to_string());
    let login = if login.is_empty() {
        name.clone()
    } else {
        login
    };

    let mut badges: Vec<Badge> = tags
        .get("badges")
        .map(|value| {
            value
                .split(',')
                .filter_map(|badge| {
                    let (name, version) = badge.split_once('/').unwrap_or((badge, ""));
                    (!name.is_empty()).then(|| Badge {
                        name: name.to_string(),
                        version: version.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    if tags.get("mod").is_some_and(|value| value == "1")
        && !badges.iter().any(|badge| badge.name == "moderator")
    {
        badges.push(Badge {
            name: "moderator".to_string(),
            version: "1".to_string(),
        });
    }

    ChatMessage {
        id: message_id(tags, &name, &text),
        author: Author {
            name,
            login,
            color: tags.get("color").filter(|color| !color.is_empty()).cloned(),
            badges,
        },
        emotes: parse_emotes(tags.get("emotes").map(String::as_str).unwrap_or(""), &text),
        text,
        sent_at: tags.get("tmi-sent-ts").and_then(|value| value.parse().ok()),
        reply: reply_context(tags),
    }
}

/// A reply is defined by its parent id. The other parent tags can be missing,
/// so they fall back to empty strings instead of dropping the whole context.
fn reply_context(tags: &HashMap<String, String>) -> Option<Box<ReplyContext>> {
    let message_id = tags
        .get("reply-parent-msg-id")
        .filter(|id| !id.is_empty())?
        .clone();

    Some(Box::new(ReplyContext {
        login: tags
            .get("reply-parent-user-login")
            .cloned()
            .unwrap_or_default(),
        display_name: tags
            .get("reply-parent-display-name")
            .cloned()
            .unwrap_or_default(),
        message_id,
        body: tags
            .get("reply-parent-msg-body")
            .cloned()
            .unwrap_or_default(),
    }))
}

/// Twitch normally sends an `id` tag. A line without one still needs a key:
/// the chat list drops any message whose id it has already shown, so an empty
/// id would hide every later id-less line. Derive one from the message itself
/// so the parser stays deterministic and needs no shared counter.
fn message_id(tags: &HashMap<String, String>, name: &str, text: &str) -> String {
    if let Some(id) = tags.get("id").filter(|id| !id.is_empty()) {
        return id.clone();
    }

    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    tags.get("tmi-sent-ts").hash(&mut hasher);
    text.hash(&mut hasher);
    format!("local-{:016x}", hasher.finish())
}

fn strip_action(text: &str) -> String {
    text.strip_prefix('\u{1}')
        .and_then(|text| text.strip_prefix("ACTION "))
        .and_then(|text| text.strip_suffix('\u{1}'))
        .map(str::to_string)
        .unwrap_or_else(|| text.to_string())
}

fn parse_emotes(value: &str, text: &str) -> Vec<NativeEmote> {
    let chars: Vec<char> = text.chars().collect();
    let mut emotes = Vec::new();

    for entry in value.split('/') {
        let Some((id, ranges)) = entry.split_once(':') else {
            continue;
        };
        for range in ranges.split(',') {
            let Some((start, end)) = range.split_once('-') else {
                continue;
            };
            let (Ok(start), Ok(end)) = (start.parse::<usize>(), end.parse::<usize>()) else {
                continue;
            };
            if start > end || end >= chars.len() {
                continue;
            }
            emotes.push(NativeEmote {
                id: id.to_string(),
                name: chars[start..=end].iter().collect(),
                start,
                end,
            });
        }
    }

    emotes.sort_by_key(|emote| emote.start);
    emotes
}

fn parse_tags(input: &str) -> HashMap<String, String> {
    input
        .split(';')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            Some((key.to_string(), unescape_tag(value)))
        })
        .collect()
}

fn unescape_tag(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();

    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some(':') => out.push(';'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::{ParsedLine, RaidNotice, RoomModes, parse_line};

    const PRIVMSG: &str = "@badge-info=subscriber/12;badges=moderator/1,subscriber/12;color=#FF0000;\
display-name=TheUser;emotes=25:0-4,12-16/1902:6-10;id=abc;mod=1;room-id=12345;\
tmi-sent-ts=1760000000000 :theuser!theuser@theuser.tmi.twitch.tv PRIVMSG #monstercat :Kappa Hello Keepo";

    #[test]
    fn parses_a_tagged_privmsg() {
        let ParsedLine::Message { room_id, message } = parse_line(PRIVMSG) else {
            panic!("expected a message");
        };

        assert_eq!(room_id.as_deref(), Some("12345"));
        assert_eq!(message.id, "abc");
        assert_eq!(message.author.name, "TheUser");
        assert_eq!(message.author.login, "theuser");
        assert_eq!(message.author.color.as_deref(), Some("#FF0000"));
        assert_eq!(message.author.badges.len(), 2);
        assert_eq!(message.author.badges[0].name, "moderator");
        assert_eq!(message.text, "Kappa Hello Keepo");
        assert_eq!(message.sent_at, Some(1_760_000_000_000));
        assert_eq!(message.emotes.len(), 3);
        assert_eq!(message.emotes[0].id, "25");
        assert_eq!(message.emotes[0].name, "Kappa");
        assert_eq!(message.emotes[1].name, "Hello");
        assert_eq!(message.emotes[2].name, "Keepo");
        assert!(message.reply.is_none());
    }

    #[test]
    fn keeps_every_parent_field_of_a_reply() {
        let line = "@display-name=ReplyGuy;id=reply-1;login=replyguy;room-id=12345;\
reply-parent-display-name=ParentName;reply-parent-msg-body=Hello\\sKappa;\
reply-parent-msg-id=parent-1;reply-parent-user-login=parentlogin;tmi-sent-ts=1 \
:replyguy!replyguy@replyguy.tmi.twitch.tv PRIVMSG #monstercat :@ParentName yes";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };

        let reply = message.reply.expect("a reply keeps its parent");
        assert_eq!(reply.login, "parentlogin");
        assert_eq!(reply.display_name, "ParentName");
        assert_eq!(reply.message_id, "parent-1");
        assert_eq!(reply.body, "Hello Kappa");
    }

    #[test]
    fn a_message_without_parent_tags_stays_a_plain_message() {
        let line = "@display-name=TheUser;id=x;room-id=1;tmi-sent-ts=1 \
:theuser!theuser@theuser.tmi.twitch.tv PRIVMSG #c :hello";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };
        assert_eq!(message.reply, None);
    }

    #[test]
    fn the_login_comes_from_the_tag_then_the_prefix() {
        let line = "@display-name=TheUser;id=x;room-id=1;tmi-sent-ts=1 \
:theuser!theuser@theuser.tmi.twitch.tv PRIVMSG #c :hi";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };
        assert_eq!(message.author.name, "TheUser");
        assert_eq!(message.author.login, "theuser");

        let line = "@display-name=TheUser;id=y;login=taghandle;room-id=1;tmi-sent-ts=1 \
:theuser!theuser@theuser.tmi.twitch.tv PRIVMSG #c :hi";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };
        assert_eq!(message.author.login, "taghandle");
    }

    #[test]
    fn unescapes_tag_values() {
        let line = "@display-name=two\\sthings;color=;id=x;room-id=1;emotes=;tmi-sent-ts=1 \
:two!two@two.tmi.twitch.tv PRIVMSG #c :hello";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };

        assert_eq!(message.author.name, "two things");
        assert_eq!(message.author.color, None);
        assert_eq!(message.sent_at, Some(1));
        assert!(message.emotes.is_empty());
    }

    #[test]
    fn parses_roomstate_and_ping() {
        let ParsedLine::RoomState(state) = parse_line(
            "@emote-only=1;followers-only=10;room-id=999;slow=30;subs-only=0 \
:tmi.twitch.tv ROOMSTATE #monstercat",
        ) else {
            panic!("expected a room state");
        };
        assert_eq!(state.room_id.as_deref(), Some("999"));
        assert_eq!(state.emote_only, Some(true));
        assert_eq!(state.slow_seconds, Some(30));
        assert_eq!(state.followers_only, Some(true));
        assert_eq!(state.subs_only, Some(false));

        assert_eq!(
            parse_line("PING :tmi.twitch.tv"),
            ParsedLine::Ping("tmi.twitch.tv".to_string())
        );
        assert_eq!(
            parse_line(":tmi.twitch.tv RECONNECT"),
            ParsedLine::Reconnect
        );
    }

    #[test]
    fn roomstate_followers_off_and_missing_tags() {
        let ParsedLine::RoomState(state) =
            parse_line("@followers-only=-1;slow=0 :tmi.twitch.tv ROOMSTATE #monstercat")
        else {
            panic!("expected a room state");
        };
        assert_eq!(state.room_id, None);
        assert_eq!(state.followers_only, Some(false));
        assert_eq!(state.slow_seconds, Some(0));
        assert_eq!(state.emote_only, None);
        assert_eq!(state.subs_only, None);
    }

    #[test]
    fn a_later_roomstate_only_changes_the_tags_it_carries() {
        let mut modes = RoomModes {
            emote_only: true,
            slow_seconds: 30,
            followers_only: true,
            subs_only: true,
        };
        let ParsedLine::RoomState(update) = parse_line("@slow=0 :tmi.twitch.tv ROOMSTATE #c")
        else {
            panic!("expected a room state");
        };
        modes.apply(&update);

        assert!(modes.emote_only);
        assert_eq!(modes.slow_seconds, 0);
        assert!(modes.followers_only);
        assert!(modes.subs_only);

        let ParsedLine::RoomState(update) =
            parse_line("@emote-only=0;subs-only=0 :tmi.twitch.tv ROOMSTATE #c")
        else {
            panic!("expected a room state");
        };
        modes.apply(&update);

        assert!(!modes.emote_only);
        assert_eq!(modes.slow_seconds, 0);
        assert!(modes.followers_only);
        assert!(!modes.subs_only);
    }

    #[test]
    fn parses_a_chat_rejection_notice() {
        assert_eq!(
            parse_line(
                "@msg-id=msg_slowmode :tmi.twitch.tv NOTICE #monstercat :This room is in slow mode."
            ),
            ParsedLine::Notice {
                message_id: Some("msg_slowmode".to_string()),
                channel: Some("monstercat".to_string()),
                text: "This room is in slow mode.".to_string(),
            }
        );
    }

    #[test]
    fn an_emote_only_refusal_arrives_as_a_notice() {
        assert_eq!(
            parse_line(
                "@msg-id=msg_emoteonly;room-id=1 :tmi.twitch.tv NOTICE #monstercat :This room is in emote only mode."
            ),
            ParsedLine::Notice {
                message_id: Some("msg_emoteonly".to_string()),
                channel: Some("monstercat".to_string()),
                text: "This room is in emote only mode.".to_string(),
            }
        );
    }

    #[test]
    fn parses_clear_message_and_clear_chat() {
        assert_eq!(
            parse_line(
                "@login=mod;room-id=1;target-msg-id=abc-123 :tmi.twitch.tv CLEARMSG #c :a deleted line"
            ),
            ParsedLine::ClearMessage {
                message_id: Some("abc-123".to_string()),
            }
        );
        assert_eq!(
            parse_line("@login=mod;room-id=1;target-msg-id= :tmi.twitch.tv CLEARMSG #c :no id"),
            ParsedLine::ClearMessage { message_id: None }
        );
        assert_eq!(
            parse_line("@room-id=1 :tmi.twitch.tv CLEARCHAT #c :baduser"),
            ParsedLine::ClearChat {
                target: Some("baduser".to_string()),
            }
        );
        assert_eq!(
            parse_line("@room-id=1 :tmi.twitch.tv CLEARCHAT #c"),
            ParsedLine::ClearChat { target: None }
        );
    }

    /// Captured from `#kaicenat`: risccyy raided with two viewers. The badge,
    /// flags, profile image, subscriber, and user type tags come along and none
    /// of them is needed.
    const RAID: &str = "@badge-info=;badges=glhf-pledge/1;color=#DAA520;\
display-name=risccyy;emotes=;flags=;id=6969740f-369d-4141-83ba-90c767bfa68a;\
login=risccyy;mod=0;msg-id=raid;msg-param-displayName=risccyy;\
msg-param-login=risccyy;\
msg-param-profileImageURL=https://static-cdn.jtvnw.net/jtv_user_pictures/e2de4b7f-93c5-416d-a790-fedfac2a3854-profile_image-%s.png;\
msg-param-viewerCount=2;room-id=641972806;subscriber=0;\
system-msg=2\\sraiders\\sfrom\\srisccyy\\shave\\sjoined!;tmi-sent-ts=1796881609064;\
user-id=117778944;user-type=;vip=0 :tmi.twitch.tv USERNOTICE #kaicenat";

    #[test]
    fn parses_a_raid_notice() {
        assert_eq!(
            parse_line(RAID),
            ParsedLine::Raid(RaidNotice {
                display_name: "risccyy".to_string(),
                login: "risccyy".to_string(),
                viewers: Some(2),
                color: Some("#DAA520".to_string()),
            })
        );
    }

    #[test]
    fn a_raid_without_a_viewer_count_still_parses() {
        let ParsedLine::Raid(raid) = parse_line(
            "@msg-id=raid;msg-param-displayName=SomeRaid;msg-param-login=somerraid \
:tmi.twitch.tv USERNOTICE #c :SomeRaid is raiding with a party!",
        ) else {
            panic!("expected a raid");
        };
        assert_eq!(raid.display_name, "SomeRaid");
        assert_eq!(raid.viewers, None);
        assert_eq!(raid.text(), "is raiding");
    }

    #[test]
    fn a_malformed_raid_line_is_not_a_row() {
        let ParsedLine::Raid(raid) = parse_line(
            "@msg-id=raid;msg-param-displayName=SomeRaid;msg-param-login=somerraid;\
msg-param-viewerCount=many :tmi.twitch.tv USERNOTICE #c :",
        ) else {
            panic!("expected a raid");
        };
        assert_eq!(raid.viewers, None);

        // The tag block is what marks the line as a raid, so its absence
        // leaves nothing to show.
        assert_eq!(
            parse_line(":tmi.twitch.tv USERNOTICE #c :SomeRaid is raiding with 12 viewers!"),
            ParsedLine::Ignore
        );
        // A raid without a login has no channel the row could open.
        assert_eq!(
            parse_line(
                "@msg-id=raid;msg-param-displayName=SomeRaid :tmi.twitch.tv USERNOTICE #c :"
            ),
            ParsedLine::Ignore
        );
    }

    /// Captured from a resub: the tier, the month count, and the user's own
    /// message all ride on one line.
    const RESUB: &str = "@badge-info=subscriber/9;badges=subscriber/9;color=#1E90FF;\
display-name=NightOwl;emotes=;flags=;id=1f0f7a52-2a0e-4b6b-9a2c-5a48b1d0c9e3;\
login=nightowl;mod=0;msg-id=resub;msg-param-cumulative-months=9;\
msg-param-months=0;msg-param-should-share-streak=0;msg-param-streak-months=0;\
msg-param-sub-plan=1000;msg-param-sub-plan-name=Channel\\sSubscription;\
room-id=641972806;subscriber=1;\
system-msg=NightOwl\\ssubscribed\\sat\\sTier\\s1.\\sThey've\\ssubscribed\\sfor\\s9\\smonths!;\
tmi-sent-ts=1796881610000;user-id=117778944;user-type= :tmi.twitch.tv USERNOTICE #kaicenat :night owl hours";

    #[test]
    fn parses_a_resub_notice() {
        let ParsedLine::UserNotice(notice) = parse_line(RESUB) else {
            panic!("expected a resub");
        };
        assert_eq!(notice.message_id, "1f0f7a52-2a0e-4b6b-9a2c-5a48b1d0c9e3");
        assert_eq!(notice.login, "nightowl");
        assert_eq!(
            notice.text,
            "NightOwl subscribed at Tier 1. They've subscribed for 9 months!"
        );
    }

    /// An announcement carries no trailing text: the whole row is the tag.
    #[test]
    fn parses_an_announcement_with_no_trailing_text() {
        let line = "@badge-info=;badges=broadcaster/1;color=#00FF7F;\
display-name=SomeChannel;emotes=;flags=;id=ann-1;login=somechannel;mod=1;\
msg-id=announcement;room-id=641972806;subscriber=0;\
system-msg=SomeChannel\\sannounces:\\sGlad\\syou\\sare\\shere!;\
tmi-sent-ts=1796881620000;user-id=1;user-type= :tmi.twitch.tv USERNOTICE #somechannel";
        let ParsedLine::UserNotice(notice) = parse_line(line) else {
            panic!("expected an announcement");
        };
        assert_eq!(notice.login, "somechannel");
        assert_eq!(notice.text, "SomeChannel announces: Glad you are here!");
    }

    #[test]
    fn parses_gift_subscription_notices() {
        for msg_id in ["subgift", "submysterygift"] {
            let line = format!(
                "@login=gifter;msg-id={msg_id};msg-param-recipient-user-name=lucky;\
system-msg=gifter\\sgifted\\sa\\ssub\\sto\\slucky;id={msg_id}-1 \
:tmi.twitch.tv USERNOTICE #c :"
            );
            let ParsedLine::UserNotice(notice) = parse_line(&line) else {
                panic!("expected a gift for msg-id={msg_id}");
            };
            assert_eq!(notice.login, "gifter");
            assert_eq!(notice.text, "gifter gifted a sub to lucky");
        }
    }

    /// A new sub with no `system-msg` still shows the user's own words.
    #[test]
    fn a_notice_without_a_system_msg_uses_the_trailing_text() {
        let ParsedLine::UserNotice(notice) = parse_line(
            "@login=viewer;msg-id=subscription;id=sub-1 \
:tmi.twitch.tv USERNOTICE #c :first month!",
        ) else {
            panic!("expected a sub");
        };
        assert_eq!(notice.text, "first month!");
        assert_eq!(notice.login, "viewer");

        // Neither a tag nor a body leaves nothing to draw.
        assert_eq!(
            parse_line("@login=viewer;msg-id=subscription;id=sub-2 :tmi.twitch.tv USERNOTICE #c :"),
            ParsedLine::Ignore
        );
    }

    #[test]
    fn a_usernotice_without_an_id_gets_a_local_id() {
        let ParsedLine::UserNotice(notice) = parse_line(
            "@login=viewer;msg-id=resub;system-msg=two\\smonths \
:tmi.twitch.tv USERNOTICE #c :",
        ) else {
            panic!("expected a resub");
        };
        assert!(notice.message_id.starts_with("local-"));
    }

    #[test]
    fn other_usernotices_are_ignored() {
        for msg_id in [
            "raid_cancel",
            "subgift_upgrade",
            "charity_donation",
            "viewermilestone",
        ] {
            let line = format!(
                "@login=viewer;msg-id={msg_id};system-msg=something\\shappened \
:tmi.twitch.tv USERNOTICE #c :"
            );
            assert_eq!(parse_line(&line), ParsedLine::Ignore, "msg-id={msg_id}");
        }
        // A line with no tag block has no id to read.
        assert_eq!(
            parse_line(":tmi.twitch.tv USERNOTICE #c :a sub happened"),
            ParsedLine::Ignore
        );
    }

    #[test]
    fn raid_text_names_the_viewer_count() {
        let raid = |viewers| RaidNotice {
            display_name: "SomeRaid".to_string(),
            login: "somerraid".to_string(),
            viewers,
            color: None,
        };
        assert_eq!(raid(Some(412)).text(), "is raiding with 412 viewers");
        assert_eq!(raid(Some(1)).text(), "is raiding with 1 viewer");
        assert_eq!(raid(Some(0)).text(), "is raiding with 0 viewers");
        assert_eq!(raid(None).text(), "is raiding");
    }

    #[test]
    fn parses_a_login_rejection_notice() {
        assert_eq!(
            parse_line(":tmi.twitch.tv NOTICE * :Login authentication failed"),
            ParsedLine::Notice {
                message_id: None,
                channel: None,
                text: "Login authentication failed".to_string(),
            }
        );
    }

    #[test]
    fn ignores_unrelated_lines() {
        assert_eq!(
            parse_line(":tmi.twitch.tv 001 justinfan123 :Welcome"),
            ParsedLine::Ignore
        );
        assert_eq!(
            parse_line(":x!x@x PRIVMSG #chan :missing tags"),
            ParsedLine::Ignore
        );
    }

    #[test]
    fn id_less_messages_get_distinct_local_ids() {
        let first = "@display-name=A;room-id=1;tmi-sent-ts=1 :a!a@a PRIVMSG #c :first";
        let second = "@display-name=A;room-id=1;tmi-sent-ts=1 :a!a@a PRIVMSG #c :second";
        let ParsedLine::Message { message: first, .. } = parse_line(first) else {
            panic!("expected a message");
        };
        let ParsedLine::Message {
            message: second, ..
        } = parse_line(second)
        else {
            panic!("expected a message");
        };

        assert!(first.id.starts_with("local-"));
        assert!(second.id.starts_with("local-"));
        assert_ne!(first.id, second.id);
    }

    #[test]
    fn strips_action_markers() {
        let line = "@display-name=A;id=x;room-id=1;emotes=;tmi-sent-ts=1 \
:a!a@a PRIVMSG #c :\u{1}ACTION waves\u{1}";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };
        assert_eq!(message.text, "waves");
    }

    #[test]
    fn emote_ranges_use_characters_not_bytes() {
        let line = "@display-name=A;id=x;room-id=1;emotes=25:2-6;tmi-sent-ts=1 \
:a!a@a PRIVMSG #c :é Kappa";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };
        assert_eq!(message.emotes[0].name, "Kappa");
    }

    /// A range that runs past the message or ends before it starts must not
    /// panic the reader or paint part of the text as an emote.
    #[test]
    fn an_impossible_emote_range_is_dropped_not_painted() {
        let line = "@display-name=A;id=x;room-id=1;emotes=25:50-60/26:4-2/27:0-99;tmi-sent-ts=1 \
:a!a@a PRIVMSG #c :Kappa";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };

        assert!(message.emotes.is_empty());
        assert_eq!(message.text, "Kappa");
    }

    /// Ranges listed out of order are painted left to right, because the
    /// resolver turns each range into a fragment in sequence.
    #[test]
    fn emote_ranges_are_painted_in_text_order() {
        let line = "@display-name=A;id=x;room-id=1;emotes=2:6-10/1:0-4;tmi-sent-ts=1 \
:a!a@a PRIVMSG #c :Kappa Hello";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };

        let names: Vec<&str> = message
            .emotes
            .iter()
            .map(|emote| emote.name.as_str())
            .collect();
        assert_eq!(names, ["Kappa", "Hello"]);
    }

    /// A long copypasta keeps its whole text and its last emote; a cap here
    /// would silently cut a message Twitch did deliver.
    #[test]
    fn a_ten_thousand_character_message_keeps_its_text_and_last_emote() {
        let text = "a".repeat(9_995) + "Kappa";
        let line = format!(
            "@display-name=A;id=x;room-id=1;emotes=25:9995-9999;tmi-sent-ts=1 :a!a@a PRIVMSG #c :{text}"
        );
        let ParsedLine::Message { message, .. } = parse_line(&line) else {
            panic!("expected a message");
        };

        assert_eq!(message.text.chars().count(), 10_000);
        assert_eq!(message.emotes[0].name, "Kappa");
    }

    /// A PRIVMSG with no body is not a message; showing one would add a blank
    /// row that no chat line produced.
    #[test]
    fn a_message_with_no_body_is_ignored() {
        assert_eq!(
            parse_line("@display-name=A;id=x;room-id=1 :a!a@a PRIVMSG #c"),
            ParsedLine::Ignore
        );
    }

    /// A tag value that ends in a lone backslash stays a backslash instead of
    /// swallowing the next tag or the rest of the line.
    #[test]
    fn a_trailing_escape_in_a_tag_does_not_eat_the_next_tag() {
        let line = "@display-name=bad\\;id=x;room-id=1;emotes=;tmi-sent-ts=1 \
:a!a@a PRIVMSG #c :hi";
        let ParsedLine::Message { message, .. } = parse_line(line) else {
            panic!("expected a message");
        };

        assert_eq!(message.author.name, "bad\\");
        assert_eq!(message.id, "x");
        assert_eq!(message.text, "hi");
    }
}
