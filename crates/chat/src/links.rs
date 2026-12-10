//! Http and https runs in message text, split out so a chat row can paint and
//! open them.

/// The punctuation a sentence leaves after a link. It stays text, so a link at
/// the end of a sentence keeps the full stop out of the URL.
const TRAILING: [char; 6] = ['.', ',', '!', ')', ']', '}'];

/// One piece of a message: plain text, or a link to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkRun<'a> {
    Text(&'a str),
    Link(&'a str),
}

/// Split `text` into alternating plain and link runs that cover it in order.
///
/// Only `http://` and `https://` become links, matched without case. A link
/// runs to the next whitespace and drops the sentence punctuation after it. The
/// host has to hold a dot, so a URL that is incomplete or cut in half stays
/// text.
///
/// shortcut: a local host stays text, widen when chat links to one.
pub fn split_links(text: &str) -> Vec<LinkRun<'_>> {
    let mut runs = Vec::new();
    let mut plain = 0;
    let mut from = 0;
    for (start, _) in text.char_indices() {
        if start < from {
            continue;
        }
        if scheme_len(&text[start..]).is_none() {
            continue;
        }
        // A scheme inside a word or after a slash is not a link of its own.
        let before = text[..start].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '/') {
            continue;
        }
        let end = text[start..]
            .find(char::is_whitespace)
            .map_or(text.len(), |offset| start + offset);
        let end = trim_end(text, start, end);
        if !has_host(&text[start..end]) {
            continue;
        }
        if plain < start {
            runs.push(LinkRun::Text(&text[plain..start]));
        }
        runs.push(LinkRun::Link(&text[start..end]));
        plain = end;
        from = end;
    }
    if plain < text.len() {
        runs.push(LinkRun::Text(&text[plain..]));
    }
    runs
}

/// The length of an accepted scheme at the start of `text`, or None.
fn scheme_len(text: &str) -> Option<usize> {
    if text
        .get(..7)
        .is_some_and(|head| head.eq_ignore_ascii_case("http://"))
    {
        Some(7)
    } else if text
        .get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case("https://"))
    {
        Some(8)
    } else {
        None
    }
}

/// The end of the run at `end`, without the sentence punctuation after it.
fn trim_end(text: &str, start: usize, end: usize) -> usize {
    let mut end = end;
    while let Some((offset, last)) = text[start..end].char_indices().next_back() {
        if !TRAILING.contains(&last) {
            break;
        }
        end = start + offset;
    }
    end
}

/// Whether a host with a dot follows the scheme, so the link can reach a
/// server.
fn has_host(url: &str) -> bool {
    url.split_once("://")
        .map(|(_, rest)| rest)
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .and_then(|host| host.split_once('.'))
        .is_some_and(|(name, domain)| !name.is_empty() && !domain.is_empty())
}
