//! The command line. One parser, no dependency, and no settings field: every
//! option here changes this run only, so the next normal launch is untouched.

use std::ffi::OsString;

pub const HELP: &str = "\
Usage: spectate [options]

Spectate is a Twitch viewer for Windows.

Options:
  --channel <login>              Start on this channel for this run only
  --window-size <width>x<height>  Set the window size for this run only
  --stats                        Open the Stats panel at launch
  -h, --help                     Show this text and exit
  -V, --version                  Show the build version and exit

Without options Spectate opens its window. Playback, quality, chat, and update
choices live in the app itself.
";

/// What this run was asked to do differently.
#[derive(Debug, Default, PartialEq)]
pub struct Launch {
    /// Open this channel instead of the remembered one. The saved channel is
    /// never written, so a later normal launch opens what it opened before.
    pub channel: Option<String>,
    /// The outer window size in logical pixels, for this run only.
    pub window_size: Option<(f32, f32)>,
    /// Open with the Stats panel showing.
    pub stats: bool,
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Run(Launch),
    Help,
    Version,
    /// One line for stderr. The caller exits non-zero, so a script fails
    /// loudly on a typo instead of starting with the wrong channel.
    Error(String),
}

/// Read the arguments after the program name. Help and version answer as soon
/// as they are seen, so they win over anything after them.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Parsed {
    let mut launch = Launch::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else {
            return Parsed::Error(format!(
                "spectate: a command line argument is not text: {arg:?}"
            ));
        };
        match text {
            "-h" | "--help" => return Parsed::Help,
            "-V" | "--version" => return Parsed::Version,
            "--stats" => launch.stats = true,
            "--channel" => {
                let Some(value) = args.next().and_then(|next| next.into_string().ok()) else {
                    return Parsed::Error(
                        "spectate: --channel needs a login, like --channel xqc.".to_string(),
                    );
                };
                match spectate_twitch::normalize_channel(&value) {
                    Ok(channel) => launch.channel = Some(channel),
                    Err(_) => {
                        return Parsed::Error(format!(
                            "spectate: --channel needs a Twitch login, not {value:?}."
                        ));
                    }
                }
            }
            "--window-size" => {
                let Some(value) = args.next().and_then(|next| next.into_string().ok()) else {
                    return Parsed::Error(
                        "spectate: --window-size needs <width>x<height>, like 1280x720."
                            .to_string(),
                    );
                };
                match window_size(&value) {
                    Some(size) => launch.window_size = Some(size),
                    None => {
                        return Parsed::Error(format!(
                            "spectate: --window-size needs <width>x<height>, like 1280x720, not {value:?}."
                        ));
                    }
                }
            }
            other => {
                return Parsed::Error(format!(
                    "spectate: unknown argument {other:?}. Try 'spectate --help'."
                ));
            }
        }
    }
    Parsed::Run(launch)
}

/// `width x height`, each in the range the saved size accepts. Anything else
/// is a typo, and the caller says so rather than guessing.
fn window_size(text: &str) -> Option<(f32, f32)> {
    let (width, height) = text.split_once(['x', 'X'])?;
    let width: u32 = width.parse().ok()?;
    let height: u32 = height.parse().ok()?;
    if !(320..=16384).contains(&width) || !(240..=16384).contains(&height) {
        return None;
    }
    Some((width as f32, height as f32))
}

#[cfg(test)]
mod tests {
    use super::{Parsed, parse};
    use std::ffi::OsString;

    fn parsed(args: &[&str]) -> Parsed {
        parse(args.iter().map(OsString::from))
    }

    fn launch(args: &[&str]) -> super::Launch {
        match parsed(args) {
            Parsed::Run(launch) => launch,
            other => panic!("expected a launch, got {other:?}"),
        }
    }

    #[test]
    fn no_arguments_changes_nothing() {
        assert_eq!(launch(&[]), super::Launch::default());
    }

    #[test]
    fn a_channel_alone_is_kept() {
        let launch = launch(&["--channel", "xqc"]);
        assert_eq!(launch.channel.as_deref(), Some("xqc"));
        assert_eq!(launch.window_size, None);
        assert!(!launch.stats);
    }

    #[test]
    fn a_channel_is_read_as_a_login() {
        assert_eq!(
            launch(&["--channel", "#XQC"]).channel.as_deref(),
            Some("xqc")
        );
        assert_eq!(
            launch(&["--channel", " Xqc "]).channel.as_deref(),
            Some("xqc")
        );
    }

    #[test]
    fn a_window_size_alone_is_kept() {
        assert_eq!(
            launch(&["--window-size", "1280x720"]).window_size,
            Some((1280.0, 720.0))
        );
    }

    #[test]
    fn the_arguments_work_together() {
        let launch = launch(&["--channel", "xqc", "--window-size", "1280x720", "--stats"]);
        assert_eq!(launch.channel.as_deref(), Some("xqc"));
        assert_eq!(launch.window_size, Some((1280.0, 720.0)));
        assert!(launch.stats);
    }

    #[test]
    fn stats_can_stand_alone_or_come_first() {
        assert!(launch(&["--stats"]).stats);
        assert!(launch(&["--stats", "--channel", "xqc"]).stats);
    }

    #[test]
    fn an_unknown_argument_is_one_line_and_names_itself() {
        match parsed(&["--channle", "xqc"]) {
            Parsed::Error(line) => {
                assert!(line.contains("unknown argument"), "{line}");
                assert!(line.contains("--channle"), "{line}");
                assert!(!line.contains('\n'), "{line}");
                assert!(line.contains("--help"), "{line}");
            }
            other => panic!("expected an error, got {other:?}"),
        }
    }

    #[test]
    fn a_malformed_size_is_refused_with_an_example() {
        for text in ["1280by720", "1280x", "x720", "0x720", "1280 x 720", "big"] {
            match parsed(&["--window-size", text]) {
                Parsed::Error(line) => {
                    assert!(line.contains("--window-size"), "{text}: {line}");
                    assert!(line.contains("1280x720"), "{text}: {line}");
                    assert!(!line.contains('\n'), "{text}: {line}");
                }
                other => panic!("{text} should be refused, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_missing_value_is_refused() {
        assert!(matches!(parsed(&["--channel"]), Parsed::Error(_)));
        assert!(matches!(parsed(&["--window-size"]), Parsed::Error(_)));
    }

    #[test]
    fn an_invalid_login_is_refused_before_the_window_opens() {
        assert!(matches!(
            parsed(&["--channel", "not a login!"]),
            Parsed::Error(_)
        ));
    }

    #[test]
    fn version_still_short_circuits_everything_after_it() {
        assert_eq!(parsed(&["--version"]), Parsed::Version);
        assert_eq!(parsed(&["-V"]), Parsed::Version);
        assert_eq!(
            parsed(&["--channel", "xqc", "--version", "--bogus"]),
            Parsed::Version
        );
    }

    #[test]
    fn help_short_circuits_too() {
        assert_eq!(parsed(&["--help"]), Parsed::Help);
        assert_eq!(parsed(&["-h"]), Parsed::Help);
        assert_eq!(parsed(&["--help", "--bogus"]), Parsed::Help);
        // A typo before help is still a typo, so the script hears about it.
        assert!(matches!(parsed(&["--bogus", "--help"]), Parsed::Error(_)));
    }
}
