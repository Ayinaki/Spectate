use std::collections::HashMap;

use crate::NativeEmote;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emote {
    pub id: String,
    pub name: String,
    pub url: String,
    /// The animated image for the hover card, preferring the 2x GIF so it fits
    /// the decoded-byte cap at 7TV's largest frame count. Native Twitch emotes
    /// leave this empty because they have no card.
    pub preview_url: Option<String>,
    /// Smaller and then static images to retry with, in order, if the animated
    /// card download or decode exceeds the app's limits. Empty when
    /// `preview_url` is already static.
    pub preview_fallbacks: Vec<String>,
    pub zero_width: bool,
    pub width: u32,
    pub height: u32,
    /// The 7TV uploader, when the emote carries one.
    pub owner: Option<String>,
    /// True for 7TV emotes, false for native Twitch emotes.
    pub seven_tv: bool,
    /// True for the 7TV global set, false for a channel set.
    pub global: bool,
}

impl Emote {
    pub fn twitch(id: &str, name: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            url: format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/2.0"),
            preview_url: None,
            preview_fallbacks: Vec::new(),
            zero_width: false,
            width: 28,
            height: 28,
            owner: None,
            seven_tv: false,
            global: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmoteSet {
    emotes: HashMap<String, Emote>,
}

impl EmoteSet {
    pub fn insert(&mut self, emote: Emote) {
        self.emotes.insert(emote.name.clone(), emote);
    }

    pub fn get(&self, name: &str) -> Option<&Emote> {
        self.emotes.get(name)
    }

    pub fn len(&self) -> usize {
        self.emotes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.emotes.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Emote> {
        self.emotes.values()
    }
}

/// Merge the three emote sources into one set. Later sets win on a name
/// collision, so the order is FFZ, BTTV, then 7TV. The app reuses this on a
/// live 7TV change with the stored FFZ and BTTV sets, so a set edit cannot
/// drop the other sources.
pub fn merge_sets(first: &EmoteSet, second: &EmoteSet, third: &EmoteSet) -> EmoteSet {
    let mut merged = EmoteSet::default();
    for set in [first, second, third] {
        for emote in set.iter() {
            merged.insert(emote.clone());
        }
    }
    merged
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fragment {
    Text(String),
    Emote(Emote),
}

/// Resolve native Twitch ranges first, then 7TV words. The channel set wins
/// over the global set. Missing images are a rendering problem, not a reason
/// to drop the text.
pub fn resolve(
    text: &str,
    native: &[NativeEmote],
    channel: &EmoteSet,
    global: &EmoteSet,
) -> Vec<Fragment> {
    let chars: Vec<char> = text.chars().collect();
    let mut natives: Vec<&NativeEmote> = native
        .iter()
        .filter(|emote| emote.start <= emote.end && emote.end < chars.len())
        .collect();
    natives.sort_by_key(|emote| emote.start);

    let mut fragments = Vec::new();
    let mut cursor = 0;
    let mut plain = String::new();

    for emote in natives {
        if emote.start < cursor {
            continue;
        }
        plain.extend(chars[cursor..emote.start].iter());
        flush_text(&mut fragments, &plain, channel, global);
        plain.clear();
        fragments.push(Fragment::Emote(Emote::twitch(&emote.id, &emote.name)));
        cursor = emote.end + 1;
    }

    plain.extend(chars[cursor..].iter());
    flush_text(&mut fragments, &plain, channel, global);
    fragments
}

/// Whether every word in `text` is a channel or global emote. An emote-only
/// room accepts nothing else, so the composer can refuse the send locally.
///
/// shortcut: the loaded 7TV, BTTV, and FFZ sets do not carry Twitch's native
/// emote codes, so one of those sent alone reads as text and is refused;
/// upgrade when the client has a native emote list.
pub fn emotes_only(text: &str, channel: &EmoteSet, global: &EmoteSet) -> bool {
    let mut words = text.split_whitespace().peekable();
    words.peek().is_some()
        && words.all(|word| channel.get(word).or_else(|| global.get(word)).is_some())
}

fn flush_text(out: &mut Vec<Fragment>, text: &str, channel: &EmoteSet, global: &EmoteSet) {
    let mut word = String::new();

    for ch in text.chars() {
        if ch.is_whitespace() {
            push_word(out, &word, channel, global);
            word.clear();
            push_text(out, &ch.to_string());
        } else {
            word.push(ch);
        }
    }

    push_word(out, &word, channel, global);
}

fn push_word(out: &mut Vec<Fragment>, word: &str, channel: &EmoteSet, global: &EmoteSet) {
    if word.is_empty() {
        return;
    }

    if let Some(emote) = channel.get(word).or_else(|| global.get(word)) {
        out.push(Fragment::Emote(emote.clone()));
    } else {
        push_text(out, word);
    }
}

fn push_text(out: &mut Vec<Fragment>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Fragment::Text(last)) = out.last_mut() {
        last.push_str(text);
    } else {
        out.push(Fragment::Text(text.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::{Emote, EmoteSet, Fragment, emotes_only, merge_sets, resolve};
    use crate::NativeEmote;

    fn set(emotes: &[(&str, &str)]) -> EmoteSet {
        let mut set = EmoteSet::default();
        for (id, name) in emotes {
            let mut emote = Emote::twitch(id, name);
            emote.id = (*id).to_string();
            emote.url = format!("https://cdn.example/{id}.webp");
            set.insert(emote);
        }
        set
    }

    #[test]
    fn resolves_native_ranges_before_words() {
        let native = NativeEmote {
            id: "25".to_string(),
            name: "Kappa".to_string(),
            start: 0,
            end: 4,
        };
        let fragments = resolve(
            "Kappa hello",
            &[native],
            &EmoteSet::default(),
            &EmoteSet::default(),
        );

        assert!(matches!(&fragments[0], Fragment::Emote(emote) if emote.id == "25"));
        assert!(matches!(&fragments[1], Fragment::Text(text) if text == " hello"));
    }

    #[test]
    fn channel_set_wins_and_spaces_survive() {
        let channel = set(&[("one", "Wave")]);
        let global = set(&[("two", "Wave"), ("three", "Global")]);
        let fragments = resolve("Hi  Wave Global", &[], &channel, &global);

        assert!(matches!(&fragments[0], Fragment::Text(text) if text == "Hi  "));
        assert!(matches!(&fragments[1], Fragment::Emote(emote) if emote.id == "one"));
        assert!(matches!(&fragments[2], Fragment::Text(text) if text == " "));
        assert!(matches!(&fragments[3], Fragment::Emote(emote) if emote.id == "three"));
    }

    #[test]
    fn unknown_words_stay_text() {
        let fragments = resolve(
            "hello unknown",
            &[],
            &EmoteSet::default(),
            &EmoteSet::default(),
        );
        assert_eq!(fragments, vec![Fragment::Text("hello unknown".to_string())]);
    }

    #[test]
    fn native_emotes_are_not_seven_tv() {
        let emote = Emote::twitch("25", "Kappa");
        assert!(!emote.seven_tv);
        assert_eq!(emote.owner, None);
    }

    #[test]
    fn only_emote_words_pass_an_emote_only_room() {
        let channel = set(&[("one", "Wave")]);
        let global = set(&[("three", "Global")]);

        assert!(emotes_only("Wave", &channel, &global));
        assert!(emotes_only("  Wave   Global  ", &channel, &global));
        assert!(!emotes_only("Wave hello", &channel, &global));
        assert!(!emotes_only("wave", &channel, &global));
        assert!(!emotes_only("", &channel, &global));
        assert!(!emotes_only("   ", &channel, &global));
        assert!(!emotes_only(
            "Wave",
            &EmoteSet::default(),
            &EmoteSet::default()
        ));
    }

    #[test]
    fn a_live_seven_tv_update_keeps_ffz_and_bttv_emotes() {
        let ffz = set(&[("ffz-shared", "Shared"), ("ffz-only", "FfzOnly")]);
        let bttv = set(&[("bttv-shared", "Shared"), ("bttv-only", "BttvOnly")]);
        let seven = set(&[("seven-shared", "Shared"), ("seven-only", "SevenOnly")]);

        let merged = merge_sets(&ffz, &bttv, &seven);
        assert_eq!(merged.get("Shared").unwrap().id, "seven-shared");
        assert!(merged.get("FfzOnly").is_some());
        assert!(merged.get("BttvOnly").is_some());
        assert!(merged.get("SevenOnly").is_some());

        // The live update only carries the new 7TV set. The app merges it over
        // the stored FFZ and BTTV sets, so neither source disappears.
        let update = set(&[("seven-new", "NewSeven")]);
        let after = merge_sets(&ffz, &bttv, &update);
        assert!(after.get("FfzOnly").is_some());
        assert!(after.get("BttvOnly").is_some());
        assert!(after.get("NewSeven").is_some());
        assert_eq!(after.get("Shared").unwrap().id, "bttv-shared");
    }

    #[test]
    fn zero_width_flag_is_kept() {
        let mut emote = Emote::twitch("1", "Stack");
        emote.zero_width = true;
        let mut set = EmoteSet::default();
        set.insert(emote);

        let fragments = resolve("Stack", &[], &set, &EmoteSet::default());
        assert!(matches!(&fragments[0], Fragment::Emote(emote) if emote.zero_width));
    }
}
