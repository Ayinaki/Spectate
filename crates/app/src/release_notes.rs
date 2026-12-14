//! The release notes panel, shown once after the build changes.
//!
//! The notes are the changelog the build ships. `include_str!` puts the file in
//! the binary, so the panel reads the same text the release did, with no
//! network call and no extra file beside the exe.

/// The running build, compared with the version whose notes were last shown.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The changelog from the repo root, compiled into the binary.
const SOURCE: &str = include_str!("../../../CHANGELOG.md");

/// One line of a section: a `### ` group heading or a `- ` change.
#[derive(Debug, PartialEq)]
pub enum Line {
    Heading(String),
    Change(String),
}

/// One version's notes. `sections` lists them newest first.
#[derive(Debug, PartialEq)]
pub struct Section {
    pub version: String,
    pub lines: Vec<Line>,
}

/// Every version in the shipped changelog, newest first. A section with no
/// change lines is a title only, so it is left out.
pub fn sections() -> Vec<Section> {
    parse(SOURCE)
}

/// Whether the debug hook was asked for: `SPECTATE_NOTES_PROBE=1` reports the
/// card's scroll numbers. Only the exact value `1` counts.
#[cfg(debug_assertions)]
pub fn probe_requested() -> bool {
    probe_requested_value(std::env::var("SPECTATE_NOTES_PROBE").ok().as_deref())
}

#[cfg(debug_assertions)]
fn probe_requested_value(value: Option<&str>) -> bool {
    value == Some("1")
}

fn parse(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(rest) = line.strip_prefix("## ") {
            let version = rest
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string();
            sections.push(Section {
                version,
                lines: Vec::new(),
            });
        } else if let Some(rest) = line.strip_prefix("### ")
            && let Some(section) = sections.last_mut()
        {
            section.lines.push(Line::Heading(rest.trim().to_string()));
        } else if let Some(rest) = line.strip_prefix("- ")
            && let Some(section) = sections.last_mut()
        {
            section.lines.push(Line::Change(rest.trim().to_string()));
        }
    }
    sections.retain(|section| !section.lines.is_empty());
    sections
}

/// The sections a jump from `from` to `to` adds: every shipped section newer
/// than the running build and no newer than the offered one, newest first. An
/// offered version with no section of its own adds nothing, and the caller says
/// so.
pub fn between(from: &str, to: &str) -> Vec<Section> {
    let from = version_key(from);
    let to = version_key(to);
    sections()
        .into_iter()
        .filter(|section| {
            let key = version_key(&section.version);
            key > from && key <= to
        })
        .collect()
}

/// A version as three numbers, so 0.1.9 sorts before 0.1.41. A part that does
/// not parse counts as zero, which keeps a hand-written tag from panicking.
fn version_key(version: &str) -> (u64, u64, u64) {
    let mut parts = version.split('.').map(|part| part.parse().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// Whether the notes open on this start: a build the viewer has not seen, and
/// a note to show for it.
pub fn should_show(current: &str, seen: &str) -> bool {
    current != seen && !sections().is_empty()
}

/// What a key does while the panel is up.
#[derive(Debug, PartialEq)]
pub enum Key {
    Close,
    Tab,
}

/// Escape and Enter close the panel and Tab stays on its one button. Every
/// other key is swallowed, so nothing behind the panel acts while it is up.
pub fn on_key(key: &str) -> Option<Key> {
    match key {
        "escape" | "enter" => Some(Key::Close),
        "tab" => Some(Key::Tab),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(debug_assertions)]
    #[test]
    fn only_the_value_one_asks_for_the_notes_probe() {
        assert!(probe_requested_value(Some("1")));
        for value in [None, Some(""), Some("0"), Some("true"), Some(" 1")] {
            assert!(!probe_requested_value(value), "{value:?}");
        }
    }

    #[test]
    fn the_newest_section_is_this_build() {
        assert_eq!(
            sections().first().map(|s| s.version.as_str()),
            Some(VERSION)
        );
    }

    #[test]
    fn a_section_keeps_its_headings_and_changes_and_drops_the_docs_line() {
        let parsed = parse(
            "# Changelog\n\n## 0.2.0 - 2026-12-14\n\nDocs: [a page](docs/a.md) says more.\n\n\
             ### Chat\n\n- One change\n- Another change\n\n## 0.1.9 - 2026-12-13\n\n- Older\n",
        );

        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].version, "0.2.0");
        assert_eq!(
            parsed[0].lines,
            vec![
                Line::Heading("Chat".to_string()),
                Line::Change("One change".to_string()),
                Line::Change("Another change".to_string()),
            ]
        );
        assert_eq!(parsed[1].lines, vec![Line::Change("Older".to_string())]);
    }

    #[test]
    fn a_version_with_no_changes_is_not_a_section() {
        let parsed = parse("## 0.2.0 - 2026-12-14\n\nDocs: nothing yet.\n");
        assert!(parsed.is_empty());
    }

    #[test]
    fn the_notes_open_once_per_build() {
        assert!(should_show("0.1.41", "0.1.40"));
        assert!(should_show("0.1.41", ""), "a fresh install shows them once");
        assert!(!should_show("0.1.41", "0.1.41"));
    }

    #[test]
    fn a_jump_across_two_versions_takes_both_sections() {
        let versions: Vec<String> = between("0.1.39", "0.1.41")
            .into_iter()
            .map(|section| section.version)
            .collect();

        assert_eq!(versions, vec!["0.1.41".to_string(), "0.1.40".to_string()]);
    }

    #[test]
    fn a_version_with_no_section_adds_nothing() {
        assert!(
            between(VERSION, "99.0.0").is_empty(),
            "the offered build has no section"
        );
        assert!(between("0.1.41", "0.1.41").is_empty());
        assert!(
            between("0.1.41", "0.1.40").is_empty(),
            "a jump backwards adds nothing"
        );
    }

    #[test]
    fn escape_and_enter_close_and_tab_stays() {
        assert_eq!(on_key("escape"), Some(Key::Close));
        assert_eq!(on_key("enter"), Some(Key::Close));
        assert_eq!(on_key("tab"), Some(Key::Tab));
        assert_eq!(on_key("space"), None);
        assert_eq!(on_key("x"), None);
    }
}
