//! Windows toasts for a followed channel that goes live while the app is out
//! of sight.
//!
//! The follow refresh decides what crossed offline to live, so this module only
//! carries one login to the shell and reports the click back. A toast is shown
//! once per transition by the caller; a channel that stays live cannot stack
//! notifications.
//!
//! The installer writes the same app id on the Start menu and desktop
//! shortcuts. Windows accepts `Show` and draws nothing without that
//! registration, so a missing notifier is logged and never blocks playback.

/// The AppUserModelID the installer puts on the shortcuts. A debug run can
/// name another registered shortcut with `SPECTATE_TOAST_APP_ID`.
pub const APP_ID: &str = "Ayinaki.Spectate";

/// How many toast objects stay alive. The click handler lives on the object, so
/// a dropped toast loses its click. Older entries fall off; their copy in
/// Action Center still shows the channel, but its click opens the app without
/// the login.
const KEEP: usize = 16;

fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// The toast body: channel name, game, and viewer count. The login is the
/// launch argument, so a click can play the channel it named.
fn payload(login: &str, name: &str, game: Option<&str>, viewers: u64) -> String {
    format!(
        concat!(
            "<toast launch=\"{login}\">",
            "<visual><binding template=\"ToastGeneric\">",
            "<text>{title}</text><text>{game}</text><text>{viewers}</text>",
            "</binding></visual></toast>"
        ),
        login = escape(login),
        title = escape(&format!("{name} is live")),
        game = escape(game.unwrap_or("No game listed")),
        viewers = escape(&format!("{viewers} viewers")),
    )
}

#[cfg(windows)]
mod platform {
    use super::{KEEP, payload};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{
        ToastActivatedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier,
    };
    use windows::core::{HSTRING, IInspectable, Interface};

    pub struct LiveNotifications {
        notifier: Option<ToastNotifier>,
        activated: Arc<Mutex<Vec<String>>>,
        shown: VecDeque<ToastNotification>,
    }

    impl LiveNotifications {
        pub fn new() -> Self {
            let app_id = std::env::var("SPECTATE_TOAST_APP_ID")
                .unwrap_or_else(|_| super::APP_ID.to_string());
            crate::win32::init_winrt();
            let notifier = match ToastNotificationManager::CreateToastNotifierWithId(
                &HSTRING::from(app_id.as_str()),
            ) {
                Ok(notifier) => Some(notifier),
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        app_id = %app_id,
                        "live notifications unavailable; Windows needs a shortcut with this app id"
                    );
                    None
                }
            };
            tracing::debug!(
                app_id = %app_id,
                ready = notifier.is_some(),
                "live notifications"
            );
            Self {
                notifier,
                activated: Arc::new(Mutex::new(Vec::new())),
                shown: VecDeque::new(),
            }
        }

        /// Show one toast. The caller has already decided that this channel
        /// crossed offline to live and that the window is out of sight.
        pub fn show(&mut self, login: &str, name: &str, game: Option<&str>, viewers: u64) {
            let Some(notifier) = self.notifier.as_ref() else {
                return;
            };
            let document = match XmlDocument::new() {
                Ok(document) => document,
                Err(err) => {
                    tracing::warn!(error = %err, login = %login, "could not build the live toast");
                    return;
                }
            };
            if let Err(err) = document.LoadXml(&HSTRING::from(payload(login, name, game, viewers)))
            {
                tracing::warn!(error = %err, login = %login, "could not parse the live toast");
                return;
            }
            let toast = match ToastNotification::CreateToastNotification(&document) {
                Ok(toast) => toast,
                Err(err) => {
                    tracing::warn!(error = %err, login = %login, "could not create the live toast");
                    return;
                }
            };
            // One tag per channel, so a later live session replaces the older
            // notification instead of leaving two copies in Action Center.
            let _ = toast.SetTag(&HSTRING::from(login));
            let _ = toast.SetGroup(&HSTRING::from("followed-live"));

            let clicked = Arc::clone(&self.activated);
            if let Err(err) = toast.Activated(
                &TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, args| {
                    if let Some(args) = args.as_ref()
                        && let Ok(args) = args.cast::<ToastActivatedEventArgs>()
                        && let Ok(arguments) = args.Arguments()
                    {
                        let argument = arguments.to_string_lossy();
                        let login = argument
                            .strip_prefix("spectate:")
                            .unwrap_or(argument.as_ref());
                        if !login.is_empty() {
                            clicked
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .push(login.to_string());
                        }
                    }
                    Ok(())
                }),
            ) {
                tracing::warn!(error = %err, login = %login, "could not watch the live toast");
                return;
            }
            if let Err(err) = notifier.Show(&toast) {
                tracing::warn!(error = %err, login = %login, "could not show the live toast");
                return;
            }
            tracing::info!(login = %login, "live toast shown");
            self.shown.push_back(toast);
            while self.shown.len() > KEEP {
                self.shown.pop_front();
            }
        }

        /// Debug-only: queue a login the way a click does, so the rest of the
        /// path can be checked on a machine that drops toasts.
        #[cfg(debug_assertions)]
        pub fn simulate_click(&mut self, login: &str) {
            if !login.is_empty() {
                self.activated
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(login.to_string());
            }
        }

        /// The logins whose toast the viewer clicked, in click order.
        pub fn take_activated(&mut self) -> Vec<String> {
            let mut queue = self
                .activated
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *queue)
        }
    }
}

#[cfg(not(windows))]
pub struct LiveNotifications;

#[cfg(not(windows))]
impl LiveNotifications {
    pub fn new() -> Self {
        Self
    }

    pub fn show(&mut self, _: &str, _: &str, _: Option<&str>, _: u64) {}

    #[cfg(debug_assertions)]
    pub fn simulate_click(&mut self, _: &str) {}

    pub fn take_activated(&mut self) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(windows)]
pub use platform::LiveNotifications;

#[cfg(test)]
mod tests {
    use super::payload;

    #[test]
    fn the_payload_carries_the_channel_game_and_viewers() {
        let xml = payload("pge4", "pge4", Some("Just Chatting"), 1234);
        assert!(xml.contains("<text>pge4 is live</text>"));
        assert!(xml.contains("<text>Just Chatting</text>"));
        assert!(xml.contains("<text>1234 viewers</text>"));
        assert!(xml.contains("launch=\"pge4\""));
    }

    #[test]
    fn a_missing_game_still_has_a_line() {
        assert!(payload("alpha", "Alpha", None, 0).contains("<text>No game listed</text>"));
    }

    #[test]
    fn markup_in_a_name_cannot_break_the_toast() {
        let xml = payload("alpha", "A & <B>", Some("\"quoted\""), 1);
        assert!(xml.contains("A &amp; &lt;B&gt; is live"));
        assert!(xml.contains("&quot;quoted&quot;"));
    }
}
