use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Application, Bounds, ClickEvent, ClipboardItem, Context, Corners, Div,
    ElementId, Entity, FocusHandle, FontWeight, ImageSource, KeyDownEvent, ListAlignment,
    ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    Pixels, Point, Render, RenderImage, Rgba, ScrollHandle, ScrollStrategy, SharedString, Stateful,
    StatefulInteractiveElement, Subscription, Svg, TitlebarOptions, UniformListScrollHandle,
    Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations,
    WindowHandle, WindowKind, WindowOptions, canvas, div, img, list, point, px, rgb, rgba, size,
    svg, uniform_list,
};
use spectate_chat::{
    Bttv, ChatConnection, ChatCredentials, ChatEvent, ChatMessage, ChatReplay, Composer, Emote,
    EmoteSet, Ffz, Fragment, LinkRun, LocalHighlight, RaidNotice, ReplayMessage, RoomModes,
    SendBudget, SevenTv, SevenTvEvents, emotes_only, next_page_offset, probe_page_offset, resolve,
    split_links,
};
use spectate_player::{
    BackendStats, Event, Mpv, MpvOptions, Url, VideoBackend, compact_label, next_speed,
};
use spectate_proxy::{Proxy, ProxyConfig, ProxyMetrics};
use spectate_store::{
    DEFAULT_CHAT_SCALE, DEFAULT_CHAT_TIMESTAMPS, DEFAULT_CHAT_WIDTH, DEFAULT_HARDWARE_DECODE,
    LastIdentity, MAX_CHAT_SCALE, MAX_CHAT_WIDTH, MAX_VOLUME, MIN_CHAT_SCALE, MIN_CHAT_WIDTH,
    Settings, VodHistoryEntry,
};
use spectate_twitch::{
    AccessToken, ChannelHit, ChannelProfile, Client, Credentials, DevicePoll, FollowedChannel,
    MasterPlaylist, MediaPlaylist, MutedSegment, NormalFailure, Resolved, Storyboard,
    StoryboardTile, StreamMetadata, TokenValidation, Variant, Vod, merge_muted, normal_failure,
};

use crate::adaptive;
use crate::auth::{AuthFile, StoredAuth};
use crate::channel_audio::resolve_audio;
use crate::chat_history::ChatHistory;
use crate::chat_style::{AuthorColors, ChatDensity, is_own_author, mention_ranges};
use crate::failure;
use crate::icons;
use crate::image_cache::{FrameTiming, ImageCache};
use crate::layout::{SIDEBAR_COLLAPSED_WIDTH, SIDEBAR_WIDTH, TOP_BAR_HEIGHT, shell_layout};
use crate::live_edge;
use crate::live_notice::newly_live;
use crate::login_warning::{self, TokenConsent};
use crate::placement::{self, PlacementMode};
use crate::resume::{self, LaunchCheck};
use crate::shortcuts::{
    PanelAction, TransportAction, channel_step, live_neighbour, panel_action, toggled_pause,
    transport_action_for,
};
use crate::sleep_timer;
use crate::time_display::{TimeDisplay, format_time_label};
use crate::toast::Toasts;
use crate::update::{self, UpdateInfo};
use crate::wake;
use crate::win32;

mod channel_field;
mod channel_search_keys;
mod focus;
mod follow_card_keys;
mod follow_menu_keys;
mod modals;
mod player_bar_keys;
mod quality_drawer;
mod quick_switch;
mod shortcuts_panel;

use player_bar_keys::PlayerBarControl;

#[cfg(debug_assertions)]
mod proxy_check;

const CHANNEL_MAX_LEN: usize = 25;
const TOKEN_MAX_LEN: usize = 200;
const CLIENT_ID_MAX_LEN: usize = 64;
const PLAYER_BAR_HEIGHT: f32 = 76.0;
/// One live toast card, the gap between cards, and the inset from the video
/// pane's right edge and the player bar.
const TOAST_WIDTH: f32 = 300.0;
const TOAST_HEIGHT: f32 = 58.0;
const TOAST_GAP: f32 = 8.0;
const TOAST_MARGIN: f32 = 12.0;
/// How often the expiry clock checks the stack. The pause on hover and the
/// eight second linger both read the clock, so this only sets the worst case
/// for how late a card leaves.
const TOAST_TICK: Duration = Duration::from_millis(250);
const PLAYER_BAR_PADDING: f32 = 12.0;
/// The control row keeps every labelled action above this width.
const PLAYER_BAR_FULL_WIDTH: f32 = 980.0;
/// Below the full width, labels shorten before any action is hidden.
const PLAYER_BAR_SHORT_WIDTH: f32 = 760.0;
/// Below this width, the VOD options are dropped and labels shorten again.
const PLAYER_BAR_COMPACT_WIDTH: f32 = 620.0;
/// The channel search dropdown. It lives in its own non-activating window so
/// it can sit above the native video instead of reserving a full-width band.
const SEARCH_ROW_HEIGHT: f32 = 34.0;
const SEARCH_ROWS: usize = 6;
const SEARCH_POPUP_WIDTH: f32 = 420.0;
const SEARCH_POPUP_PADDING: f32 = 6.0;
const SEARCH_POPUP_GAP: f32 = 1.0;
const SEARCH_POPUP_BORDER: f32 = 1.0;
const CHANNEL_FIELD_HEIGHT: f32 = 34.0;

fn channel_search_popup_height(rows: usize) -> f32 {
    let rows = rows.clamp(1, SEARCH_ROWS);
    SEARCH_POPUP_PADDING * 2.0
        + rows as f32 * SEARCH_ROW_HEIGHT
        + rows.saturating_sub(1) as f32 * SEARCH_POPUP_GAP
        + SEARCH_POPUP_BORDER * 2.0
}

/// The field bottom plus a small gap, measured inside the top bar.
fn channel_search_top(fill: f32) -> f32 {
    let bar = (TOP_BAR_HEIGHT * (1.0 - fill)).round();
    ((bar - CHANNEL_FIELD_HEIGHT) / 2.0).max(0.0) + CHANNEL_FIELD_HEIGHT + 4.0
}

/// Left edge of the top-bar channel field, which is also the dropdown's left
/// edge. Keep this in step with the brand spacing in the top bar.
fn channel_search_left(compact: bool) -> f32 {
    const BRAND_GAP: f32 = 9.0;
    let padding = if compact { 10.0 } else { 16.0 };
    let brand = BRAND_MARK_HEIGHT * (851.0 / 691.0)
        + if compact {
            0.0
        } else {
            BRAND_GAP + BRAND_WORDMARK_HEIGHT * (1787.0 / 238.0)
        };
    padding + brand + if compact { 8.0 } else { 12.0 }
}

/// A clean backup is worth opening only when there is none, or when a preview
/// still needs upgrading. Polling the original list must not restart it.
fn needs_clean_backup(has_clean_backup: bool, low_quality: bool) -> bool {
    !has_clean_backup || low_quality
}

/// A break end returns to the stream the viewer was watching, never to the
/// clean backup's URL or 360p preview URL.
fn break_return_url(normal_url: &Url, had_clean_backup: bool) -> Option<Url> {
    had_clean_backup.then(|| normal_url.clone())
}

fn clean_result_is_current(
    session_generation: u64,
    generation: u64,
    session_attempt: u64,
    attempt: u64,
    in_break: bool,
) -> bool {
    in_break && session_generation == generation && session_attempt == attempt
}
/// The channel bar drops the long VOD action labels once the video pane is
/// narrow, even when the whole window still has room for the full top bar.
const CHANNEL_BAR_COMPACT_WIDTH: f32 = 900.0;
/// The title keeps a readable width when the compact VOD actions need room.
const CHANNEL_BAR_IDENTITY_MIN_WIDTH: f32 = 160.0;
const VOLUME_MAX: f32 = MAX_VOLUME;
const VOLUME_TRACK_WIDTH: f32 = 68.0;
const CHAT_DENSITY_TRACK_WIDTH: f32 = 52.0;
const CHAT_WIDTH_TRACK_WIDTH: f32 = 72.0;
/// The settings sheet's left column and the widest the body text runs, so the
/// rows do not stretch across a large window.
const SETTINGS_NAV_WIDTH: f32 = 150.0;
const SETTINGS_HEADER_HEIGHT: f32 = 52.0;
const SETTINGS_CONTENT_MAX: f32 = 540.0;
const SETTINGS_CONTROL_WIDTH: f32 = 150.0;
/// The reset column at the end of every control row. It is laid out even when
/// a row has nothing to reset, so the control ends at the same edge on every
/// row and a reset never moves the page as a value changes.
const SETTINGS_RESET_SLOT: f32 = 44.0;
/// Two 26px chip rows plus padding. Twitch lists at most a source plus eight
/// transcodes, which fit two rows even at the narrowest window.
const QUALITY_DRAWER_HEIGHT: f32 = 74.0;
/// The note shown when the viewer session cannot unlock 2K.
const QUALITY_HINT_HEIGHT: f32 = 20.0;
/// The furthest back the live bar steps. Staying inside the proxy's window
/// keeps a rewind from walking off its oldest segment.
const MAX_REWIND_SECONDS: f64 = 60.0;
const SCRUB_PREVIEW_WIDTH: f32 = 220.0;
const SCRUB_PREVIEW_IMAGE_HEIGHT: f32 = 124.0;
const SCRUB_PREVIEW_LABEL_HEIGHT: f32 = 32.0;
const SCRUB_PREVIEW_HEIGHT: f32 = SCRUB_PREVIEW_IMAGE_HEIGHT + SCRUB_PREVIEW_LABEL_HEIGHT;
const CHAT_LIMIT: usize = 200;
/// Local echoes waiting for a rejection notice. Older accepted sends do not
/// need an entry, but there is no echo ack to match, so keep a bounded tail.
const CHAT_PENDING_LIMIT: usize = 64;
/// The chat list's row gap, also counted when a trimmed row shifts the offset.
const CHAT_ROW_GAP: f32 = 1.0;
const IMAGE_CACHE_LIMIT: usize = 400;
const IMAGE_CACHE_BYTES: usize = 96 * 1024 * 1024;
/// Decodes allowed at once. Three at the decoder's 32 MiB cap keep the peak
/// decoded memory inside the cache's 96 MiB budget; eight could allocate
/// 256 MiB before the cache saw any of it. The trade is deliberate: fewer
/// concurrent loads than the old eight, so a burst of new emotes arrives more
/// slowly, in exchange for a peak the cache can hold. The test below fails if
/// the cap ever stops fitting the budget.
const IMAGE_LOADS: usize = 3;
const IMAGE_RETRY_AFTER: Duration = Duration::from_secs(300);
/// A busy 7TV channel can reference more emote ids than the decoded cache
/// holds. Keep only the newest missing keys, and reload any that become visible.
const DEFERRED_IMAGES_LIMIT: usize = 128;
/// Extra pixels above and below the viewport that the list lays out, so a short
/// scroll does not need a measurement pass before it paints.
const CHAT_OVERDRAW: f32 = 320.0;
/// The VOD list draws one row above and below the viewport. Its rows are tall,
/// so a small overdraw covers a scroll step without measuring the whole archive.
const VOD_ROW_OVERDRAW: f32 = 120.0;
const SETTINGS_SAVE_DELAY: Duration = Duration::from_millis(500);
const CONTROLS_IDLE: Duration = Duration::from_millis(2500);
const CONTROLS_ANIMATION: Duration = Duration::from_millis(240);
const FILL_ANIMATION: Duration = Duration::from_millis(280);
const QUALITY_ANIMATION: Duration = Duration::from_millis(180);
const CHAT_ANIMATION: Duration = Duration::from_millis(200);
/// The sheet arrives in 180ms and leaves in 140ms: a quick layer over the
/// shell rather than a full panel transition.
const SETTINGS_OPEN_ANIMATION: Duration = Duration::from_millis(180);
const SETTINGS_CLOSE_ANIMATION: Duration = Duration::from_millis(140);
/// The seek preview opens only after the pointer rests on the bar, so a pass
/// across it on the way to the controls does not flash a popup.
const SCRUB_PREVIEW_DELAY: Duration = Duration::from_millis(160);
/// How long the pointer rests on a 7TV emote before its card opens.
const EMOTE_CARD_DELAY: Duration = Duration::from_millis(220);
/// The 7TV card keeps one size so its window shadow sits on the card.
const EMOTE_CARD_WIDTH: f32 = 208.0;
const EMOTE_CARD_IMAGE_HEIGHT: f32 = 156.0;
const EMOTE_CARD_BODY_HEIGHT: f32 = 72.0;
const EMOTE_CARD_HEIGHT: f32 = EMOTE_CARD_IMAGE_HEIGHT + EMOTE_CARD_BODY_HEIGHT;
/// The splash's indeterminate bar: one sweep every cycle.
const SPLASH_BAR_WIDTH: f32 = 168.0;
const SPLASH_BAR_HEIGHT: f32 = 3.0;
const SPLASH_BAR_FILL: f32 = 56.0;
const SPLASH_BAR_CYCLE: Duration = Duration::from_millis(1100);
/// A VOD chat page smaller than this asks for the next page soon.
const REPLAY_QUEUE_MIN: usize = 30;
/// The replay refetches from the new position after a jump this large.
const REPLAY_SEEK_THRESHOLD: f64 = 4.0;
/// Consecutive empty replay pages before a VOD is treated as having no chat.
const REPLAY_EMPTY_PROBES: u8 = 20;
/// The splash holds at full opacity before it fades out.
const BOOT_HOLD: Duration = Duration::from_millis(700);
const BOOT_FADE: Duration = Duration::from_millis(260);
/// The splash waits this long after the first follow refresh and its avatars
/// settle before it fades, so the last image can paint behind it.
const BOOT_SETTLE: Duration = Duration::from_millis(300);
/// A first follow refresh slower than this lets the splash fade anyway.
const BOOT_CEILING: Duration = Duration::from_secs(4);
const SIDEBAR_ANIMATION: Duration = Duration::from_millis(180);
const FOLLOW_CARD_DELAY: Duration = Duration::from_millis(300);
/// The hover card keeps one size so its window shadow always sits on the card,
/// not around a title-dependent window. The title area holds up to two lines
/// regardless of the title's length.
const FOLLOW_CARD_WIDTH: f32 = 240.0;
const FOLLOW_CARD_IMAGE_HEIGHT: f32 = FOLLOW_CARD_WIDTH * 9.0 / 16.0;
const FOLLOW_CARD_BODY_HEIGHT: f32 = 78.0;
const FOLLOW_CARD_HEIGHT: f32 = FOLLOW_CARD_IMAGE_HEIGHT + FOLLOW_CARD_BODY_HEIGHT;
const VOD_HISTORY_LIMIT: usize = 50;
/// A saved playhead this close to either end is not worth resuming: the first
/// ten seconds are the start, and the last thirty count as finished.
const VOD_RESUME_LEADING_SECONDS: f64 = 10.0;
const VOD_RESUME_TRAILING_SECONDS: f64 = 30.0;
const FOLLOW_MENU_WIDTH: f32 = 210.0;
/// The channel line and the two actions. The menu is kept inside the window
/// with this height, so a click near the bottom edge still shows it whole.
const FOLLOW_MENU_HEIGHT: f32 = 84.0;
/// The reset action adds one row when the channel has its own preferences.
const FOLLOW_MENU_RESET_ROW: f32 = 22.0;
/// The chat copy menu: a name line over two actions.
const CHAT_MENU_WIDTH: f32 = 190.0;
const CHAT_MENU_HEIGHT: f32 = 84.0;

// Warm graphite surfaces, a bone text ramp, and one accent. Every accent in the
// shell reads ACCENT or a variant mixed from it, so the chrome moves as one
// piece when the accent changes. Primary actions stay bone with dark ink: the
// accent marks selection, focus, and the brand rather than every control, and
// red keeps its two separate jobs, live state and destruction.
const BG: u32 = 0x0b0b0c;
const PANEL: u32 = 0x121213;
const RAISED: u32 = 0x1a1a1c;
const HOVER: u32 = 0x212124;
const SELECTED: u32 = 0x2a2926;
const CHAT_ALT: u32 = 0x161618;
const BORDER: u32 = 0x27272b;
/// A boundary that carries meaning: the outline of a text field or a secondary
/// control, which nothing else on the panel marks. It clears 3:1 on every
/// surface one of those sits on, so the box stays visible without a fill of its
/// own. Dividers keep BORDER.
const EDGE: u32 = 0x767068;
const TRACK: u32 = 0x2d2c29;
const TEXT: u32 = 0xf4f1ea;
const MUTED: u32 = 0xb5aea4;
/// The third step of the bone ramp, for a timestamp, a hint, a note. It stays
/// under MUTED and clears 4.5:1 on the chrome, hovered and selected rows too.
const DIM: u32 = 0x9c9489;
const INK: u32 = 0x121110;
const ERROR: u32 = 0xf2877a;
const FOCUS: u32 = 0x7f786d;
const SELECTION: u32 = 0x3d3a35;

/// The accent: Twitch purple, the one source for every accent in the shell.
const ACCENT: u32 = 0x9146ff;
/// The accent's washes are three steps of one ramp: the share of ACCENT laid
/// over the panel, rest then hover then pressed, so a brighter step is a larger
/// share and the family stays coherent.
const ACCENT_WASH: u32 = 30;
const ACCENT_HOVER_WASH: u32 = 42;
const ACCENT_PRESSED_WASH: u32 = 20;
const ACCENT_MUTED: u32 = over(ACCENT, PANEL, ACCENT_WASH);
const ACCENT_HOVER: u32 = over(ACCENT, PANEL, ACCENT_HOVER_WASH);
const ACCENT_ACTIVE: u32 = over(ACCENT, PANEL, ACCENT_PRESSED_WASH);
/// A translucent accent wash for a selection, so the surface under it shows
/// through. Painted with `rgba`.
const ACCENT_SELECTION: u32 = (ACCENT << 8) | 0x55;
/// A chat row that names the viewer: the accent laid thinly over the panel, so
/// the tint stays purple on the panel stripe and on the darker alternate one.
const MENTION_TINT: u32 = over(ACCENT, PANEL, 22);
/// The keyboard focus ring: the accent lifted until a 1px border reads on the
/// panel it is drawn on.
const ACCENT_RING: u32 = accent_on(PANEL);
/// The accent as text or an icon on the graphite chrome.
const ACCENT_ON_DARK: u32 = accent_on(BG);
/// A chat link: the accent lifted until it reads as ordinary text on every row
/// stripe, so a link stays in the accent family without sinking into the panel.
const LINK: u32 = mix(ACCENT, 0xffffff, 55);
/// Destructive chrome. A deeper red than anything the accent could mix to, so a
/// control that deletes never wears the accent. Failure text keeps ERROR.
const DANGER: u32 = 0xb3261e;
/// A live stream's mark. Live stays red on purpose: viewers read red as on air,
/// and the accent now means chosen, so a live dot and the favourite star stay
/// apart side by side in the collapsed rail.
const LIVE: u32 = 0xcf1a13;
/// `LIVE` as text on the graphite chrome, lifted until it clears 4.5:1.
const LIVE_TEXT: u32 = mix(LIVE, 0xffffff, 30);

/// One channel of a packed `0xRRGGBB` colour.
const fn channel(color: u32, shift: u32) -> u32 {
    (color >> shift) & 0xff
}

/// `color` moved `percent` of the way toward `toward`, per channel.
const fn mix(color: u32, toward: u32, percent: u32) -> u32 {
    let keep = 100 - percent;
    let r = (channel(color, 16) * keep + channel(toward, 16) * percent) / 100;
    let g = (channel(color, 8) * keep + channel(toward, 8) * percent) / 100;
    let b = (channel(color, 0) * keep + channel(toward, 0) * percent) / 100;
    (r << 16) | (g << 8) | b
}

/// `color` laid over `base` at `part`, which keeps the base's darkness.
const fn over(color: u32, base: u32, part: u32) -> u32 {
    mix(base, color, part)
}

/// The accent as text or an icon on `surface`: lifted toward white on the
/// graphite chrome and dropped toward black on the bone surface, so either
/// clears the 4.5:1 floor. The palette test holds both to it.
const fn accent_on(surface: u32) -> u32 {
    let mean = (channel(surface, 16) + channel(surface, 8) + channel(surface, 0)) / 3;
    if mean < 128 {
        mix(ACCENT, 0xffffff, 18)
    } else {
        mix(ACCENT, 0x000000, 18)
    }
}

pub fn run(settings: Settings, settings_path: PathBuf, launch: crate::cli::Launch) {
    Application::new()
        .with_assets(icons::IconAssets)
        .run(move |cx: &mut App| {
            let mode = placement::mode();
            let placed =
                placement::initial_bounds(cx, mode, settings.window).map(|(bounds, display_id)| {
                    (
                        placement::force_size(bounds, launch.window_size),
                        display_id,
                    )
                });
            let (window_bounds, display_id) = match placed {
                Some((bounds, display_id)) => (Some(bounds), Some(display_id)),
                None => (None, None),
            };

            // A maximized restore fills its monitor already, and a work-area
            // fit would move the size it returns to when unmaximized.
            let restore_maximized = matches!(window_bounds, Some(WindowBounds::Maximized(_)));

            let options = WindowOptions {
                window_bounds,
                display_id,
                // A development run opens on the secondary display without taking
                // focus from whatever the user is doing.
                focus: mode == PlacementMode::Saved,
                // A shipping launch shows the window only once it holds a frame,
                // so the first thing on screen is the app's own background. GPUI
                // shows a window before it has painted anything otherwise, and a
                // window with no frame is a hole onto the desktop.
                show: placement::visible_at_creation(mode),
                window_min_size: Some(size(px(640.0), px(480.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Spectate".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            };

            // Read before the launch value moves into the app.
            let forced_size = launch.window_size;
            let opened = cx.open_window(options, |window, cx| {
                // Closing the shell must end the app even when a helper popup
                // (the channel search or the follow menu) still owns a handle
                // to SpectateApp. GPUI would otherwise wait for the last
                // window, leaving mpv and its audio running with no shell.
                window.on_window_should_close(cx, |_, cx| {
                    cx.quit();
                    true
                });
                cx.new(|cx| SpectateApp::new(settings, settings_path, mode, window, cx, launch))
            });

            match opened {
                Ok(handle) => {
                    tracing::info!(?mode, "window opened");
                    if mode == PlacementMode::Saved
                        && let Err(err) = handle.update(cx, |_, window, _| {
                            // This show is the first thing on screen, and the
                            // window already holds the first painted frame. GPUI
                            // applies the saved placement as it activates, so a
                            // work-area fit here would be overwritten: run it on
                            // the frame after the placement has landed.
                            window.activate_window();
                            if restore_maximized {
                                return;
                            }
                            window.on_next_frame(|window, _| {
                                if let Some(hwnd) = win32::window_handle(window) {
                                    win32::fit_window_to_work_area(hwnd);
                                }
                            });
                        })
                    {
                        tracing::warn!(error = %err, "could not show the window");
                    }
                    // A size on the command line is the outer size. GPUI sized
                    // the client, and the placement above lands on the next
                    // frame, so set the outer rectangle after both.
                    if let Some((width, height)) = forced_size
                        && let Err(err) = handle.update(cx, |_, window, _| {
                            window.on_next_frame(move |window, _| {
                                if let Some(hwnd) = win32::window_handle(window) {
                                    win32::set_outer_size(hwnd, width, height);
                                }
                            });
                        })
                    {
                        tracing::warn!(error = %err, "could not size the window");
                    }
                }
                Err(err) => {
                    tracing::error!(error = %err, "could not open window");
                    cx.quit();
                }
            }
        });
}

#[derive(Clone)]
struct AuthState {
    token: AccessToken,
    refresh_token: Option<AccessToken>,
    client_id: String,
    user_id: String,
    login: String,
    display_name: String,
    avatar_url: String,
    scopes: Vec<String>,
    can_follow: bool,
    can_chat: bool,
}

struct AuthRefresh {
    refresh_token: AccessToken,
    client_id: String,
}

struct AuthSuccess {
    token: AccessToken,
    refresh_token: Option<AccessToken>,
    validation: TokenValidation,
    viewer: ChannelProfile,
    follows: Result<Vec<FollowedChannel>, String>,
}

enum AuthFailure {
    /// Twitch rejected the refresh grant. The saved login is dead.
    Revoked,
    /// The saved token expired and there is no refresh token to renew it.
    /// The file is kept so the identity survives until a new token is pasted.
    ExpiredNoRefresh,
    /// A token the viewer just pasted was refused. No saved session is
    /// involved, so the wording must not say the session expired.
    TokenRefused,
    /// A transport, server, or profile failure. Keep the current login and let
    /// the follow poll retry.
    Other(spectate_twitch::Error),
}

impl std::fmt::Display for AuthFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Revoked => write!(f, "Twitch session expired. Log in again."),
            Self::ExpiredNoRefresh => {
                write!(f, "Twitch session expired. Paste a new session token.")
            }
            Self::TokenRefused => write!(f, "Twitch refused this token. Paste a new one."),
            Self::Other(err) => write!(f, "{err}"),
        }
    }
}

type AuthOutcome = Result<AuthSuccess, AuthFailure>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoginMethod {
    Pairing,
    Token,
}

impl LoginMethod {
    fn label(self) -> &'static str {
        match self {
            Self::Pairing => "Pairing code",
            Self::Token => "Session token",
        }
    }
}

/// Why the login card is opening. A refused, expired, or missing saved token
/// starts on the token field; a first run or an account switch keeps the
/// pairing tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LoginReason {
    FirstRun,
    SwitchAccount,
    RefusedToken,
    ExpiredToken,
    MissingToken,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LoginStart {
    Pairing,
    TokenField,
}

fn login_start(reason: LoginReason) -> LoginStart {
    match reason {
        LoginReason::FirstRun | LoginReason::SwitchAccount => LoginStart::Pairing,
        LoginReason::RefusedToken | LoginReason::ExpiredToken | LoginReason::MissingToken => {
            LoginStart::TokenField
        }
    }
}

struct DeviceLogin {
    user_code: String,
    verification_uri: String,
    expires_in: u64,
}

enum UpdateState {
    Hidden,
    Available(UpdateInfo),
    Downloading(UpdateInfo),
    Failed(UpdateInfo),
}

impl AuthState {
    fn credentials(&self) -> Credentials {
        Credentials {
            token: self.token.clone(),
            client_id: self.client_id.clone(),
            user_id: self.user_id.clone(),
        }
    }

    fn from_stored(stored: StoredAuth) -> Self {
        Self {
            token: stored.token,
            refresh_token: stored.refresh_token,
            client_id: stored.client_id,
            user_id: stored.user_id,
            login: stored.login,
            display_name: stored.display_name,
            can_chat: spectate_twitch::has_chat_scope(&stored.scopes),
            // Derived from the saved scopes, not from the one validation that
            // happens at boot. A boot-time network failure must not hide the
            // followed list for the whole session.
            can_follow: spectate_twitch::has_follow_scope(&stored.scopes),
            scopes: stored.scopes,
            avatar_url: stored.avatar_url,
        }
    }

    fn stored(&self) -> StoredAuth {
        StoredAuth {
            token: self.token.clone(),
            refresh_token: self.refresh_token.clone(),
            client_id: self.client_id.clone(),
            user_id: self.user_id.clone(),
            login: self.login.clone(),
            display_name: self.display_name.clone(),
            avatar_url: self.avatar_url.clone(),
            scopes: self.scopes.clone(),
        }
    }

    /// Pairing logins carry a rotating refresh token and a pasted website
    /// token never does, so the mode survives a restart without a new field.
    fn mode(&self) -> LoginMethod {
        if self.refresh_token.is_some() {
            LoginMethod::Pairing
        } else {
            LoginMethod::Token
        }
    }
}

#[derive(Debug, Clone)]
struct PlaybackSession {
    channel: String,
    master: MasterPlaylist,
    /// Kept for the local proxy's master rewrite on a quality change.
    master_text: String,
    selected: String,
    normal_url: Url,
    /// A clean backup is playing while the normal list is in a break. The
    /// direct poller keeps watching `normal_url`, so it switches once per
    /// break and returns when the normal list is clean again.
    clean_backup: bool,
    /// Bumped for every clean lookup and every break end, so a slow response
    /// from an older break cannot become this break's backup.
    clean_attempt: u64,
    in_break: bool,
    low_quality: bool,
    clean_pending: bool,
    clean_retry_at: Option<Instant>,
    ad_generation: u64,
    ad_errors: u32,
    vod: bool,
    muted: Vec<MutedSegment>,
    /// Whether the current master came from a web viewer session. A saved web
    /// token that Twitch rejects falls back to anonymous and clears this.
    web_session: bool,
    /// The sorted rendition chips for the drawer, built once per session.
    quality_chips: QualityChips,
}

/// The rendition chips in display order. A session's master playlist is fixed,
/// so the list is built on the first paint and lives with the session instead
/// of being cloned, sorted and labelled again on every render.
#[derive(Default, Clone, Debug)]
struct QualityChips {
    built: OnceCell<Arc<Vec<(String, String)>>>,
}

impl PlaybackSession {
    fn quality_chips(&self) -> Arc<Vec<(String, String)>> {
        self.quality_chips.get(&self.master.variants)
    }
}

impl QualityChips {
    fn get(&self, variants: &[Variant]) -> Arc<Vec<(String, String)>> {
        Arc::clone(self.built.get_or_init(|| {
            let mut ordered = variants.to_vec();
            ordered.sort_by_key(|variant| std::cmp::Reverse(quality_rank(variant)));
            Arc::new(
                ordered
                    .iter()
                    .map(|variant| (variant.id.clone(), variant_short_label(variant)))
                    .collect(),
            )
        }))
    }
}

/// The recovery ladder. One failed resolve must not end playback, and a
/// stream that keeps failing must not turn into a resolve loop.
#[derive(Default)]
struct RecoveryBackoff {
    attempt: u32,
}

impl RecoveryBackoff {
    fn next_delay(&mut self) -> Duration {
        const DELAYS: [u64; 5] = [1, 2, 5, 10, 30];
        let index = (self.attempt as usize).min(DELAYS.len() - 1);
        self.attempt = self.attempt.saturating_add(1);
        Duration::from_secs(DELAYS[index])
    }

    fn attempt(&self) -> u32 {
        self.attempt
    }

    fn reset(&mut self) {
        self.attempt = 0;
    }
}

/// What a recovery whose timer expired does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveryStep {
    /// The live session can be retried now.
    Run,
    /// A resolve is already working on the next attempt.
    Wait,
    /// The channel is still known, so the attempt goes back on the ladder.
    Retry,
    /// A VOD or a stopped session: nothing will retry.
    Retire,
}

/// A due recovery must not disappear because it cannot run on this tick. A
/// resolve in flight owns its own retry, a live session runs, and a session
/// whose channel is still known goes back on the ladder. A VOD never joins
/// the ladder, and a stopped session has nothing to play, so both retire the
/// attempt instead of leaving a retry on screen that will not happen.
fn recovery_step(resolving: bool, live: bool, vod: bool, channel_known: bool) -> RecoveryStep {
    if resolving {
        RecoveryStep::Wait
    } else if live && !vod {
        RecoveryStep::Run
    } else if vod || !channel_known {
        RecoveryStep::Retire
    } else {
        RecoveryStep::Retry
    }
}

/// A live stream that never reaches `FileLoaded` is a failed attempt like any
/// other, so it waits on the ladder. A VOD has no ladder; it just reports the
/// failure.
fn load_timeout_recovers(vod: bool) -> bool {
    !vod
}

/// A load proves the stream healthy only once it has played this long. A
/// resolve that opens and drops inside the window is another failed attempt,
/// or a stream that always dies would retry at one second forever.
const HEALTHY_PLAYBACK: Duration = Duration::from_secs(5);

fn playback_is_healthy(played: Duration) -> bool {
    played >= HEALTHY_PLAYBACK
}

/// A hand-picked VOD rendition is a VOD preference, not this channel's live
/// quality.
fn should_remember_quality(remember: bool, vod: bool) -> bool {
    remember && !vod
}

/// The quality a playback starts on, or None for Auto. The memory is read once,
/// when the rendition is resolved, so a session that is already playing is
/// never re-pointed. A channel the viewer has not picked a quality for starts
/// on Auto, and so does every channel while the memory is off.
fn start_quality<'a>(remember: bool, settings: &'a Settings, channel: &str) -> Option<&'a str> {
    if !remember {
        return None;
    }
    settings
        .channel_prefs
        .get(&spectate_store::channel_key(channel))?
        .quality
        .as_deref()
}

/// Whether the app's own pick is the active choice: nothing was picked by hand
/// this session, and the channel has no saved rendition this stream offers. A
/// saved id the stream dropped counts as no pick, because the resolve already
/// plays the nearest rendition it does offer.
fn quality_auto(pinned: bool, saved: Option<&str>, offered: &[String]) -> bool {
    !pinned && saved.is_none_or(|saved| !offered.iter().any(|offered| offered == saved))
}

/// Exactly one chip is marked. While the automatic row is active it is the
/// marked one, so the playing rendition underneath does not read as a second
/// choice; otherwise the rendition that plays is marked.
fn chip_selected(auto: bool, auto_row: bool, current: bool) -> bool {
    if auto_row { auto } else { !auto && current }
}

/// An action that changes state, held until the viewer accepts it.
enum Confirmation {
    /// An imported file, loaded and sanitized, waiting to replace the store.
    /// `replaced` names what the import changes, shown before it is applied.
    Import {
        path: PathBuf,
        settings: Box<Settings>,
        replaced: String,
    },
    /// Remove every watch history entry. Saved playback positions stay.
    ClearHistory,
    /// A pasted session token, waiting for the viewer to accept the access it
    /// gives. Shown once per token.
    SessionToken(AccessToken),
    /// Put every setting back to the built-in default. Saved history and the
    /// login stay.
    ResetSettings,
}

/// The settings a reset answer keeps. Keeping is the cancel path and returns
/// nothing, so the settings file is only reached when the viewer accepts.
fn reset_answered(accepted: bool, current: &Settings) -> Option<Settings> {
    accepted.then(|| {
        let mut next = current.clone();
        next.reset_to_defaults();
        next
    })
}

/// A VOD with a saved playhead, waiting for the viewer to resume it or start
/// it over.
struct VodResumePrompt {
    vod: Vod,
    position: f64,
    /// Keyboard choice: false is Resume, true is Start over.
    start_over: bool,
}

/// The left column of the settings sheet. Every entry here holds at least one
/// control that changes something; read-only facts live in Diagnostics.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsSection {
    Account,
    Playback,
    Chat,
    Diagnostics,
}

impl SettingsSection {
    const ALL: [Self; 4] = [Self::Account, Self::Playback, Self::Chat, Self::Diagnostics];

    fn label(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Playback => "Playback",
            Self::Chat => "Chat",
            Self::Diagnostics => "Diagnostics",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            Self::Account => "Your Twitch login and the settings file.",
            Self::Playback => "Quality, decoding, startup, the local proxy, and taskbar alerts.",
            Self::Chat => "Text size, column width, and send times.",
            Self::Diagnostics => "Build, updates, and log files.",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Account => "settings-nav-account",
            Self::Playback => "settings-nav-playback",
            Self::Chat => "settings-nav-chat",
            Self::Diagnostics => "settings-nav-diagnostics",
        }
    }

    /// Position in the nav column, which is also where the sheet's keyboard
    /// focus order starts for this section.
    fn nav_index(self) -> usize {
        Self::ALL
            .iter()
            .position(|section| *section == self)
            .unwrap_or(0)
    }
}

/// The body controls each section offers to the keyboard, by slot in
/// `SpectateApp::settings_body_focus`, in the order the section paints them. A
/// reset is folded in beside the control it restores, so it is the stop right
/// after its own row.
const DIAGNOSTICS_CONTROLS: [usize; 3] = [0, 1, 2];

/// The account row the sheet paints: signed in, signed out with a remembered
/// name, or signed out with none. The three rows put their actions in different
/// slots, and the last one offers no switch-account action at all, so this
/// decides the Account section's first tab stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AccountRow {
    SignedIn,
    Remembered,
    SignedOut,
}

/// `account` decides only the Account section's first stops; the other sections
/// ignore it.
fn settings_control_slots(
    section: SettingsSection,
    settings: &Settings,
    account: AccountRow,
) -> Vec<usize> {
    match section {
        SettingsSection::Account => match account {
            // The identity line paints Switch account first and Log out last,
            // so the switch is the earlier stop.
            AccountRow::SignedIn => vec![1, 0, 2, 3, 4],
            AccountRow::Remembered => vec![0, 1, 2, 3, 4],
            // With no remembered name there is only the one login button. The
            // switch-account slot is not painted, so it is not a stop.
            AccountRow::SignedOut => vec![0, 2, 3, 4],
        },
        SettingsSection::Playback => {
            // Painted top to bottom: the quality memory row, then hardware
            // decode with its reset, then the proxy, then the startup switch,
            // then the VOD resume switch. A reset that would change nothing is
            // inert and so not a tab stop.
            let mut slots = vec![0, 1];
            if SettingReset::HardwareDecode.changes(settings) {
                slots.push(2);
            }
            slots.push(3);
            slots.push(4);
            slots.push(5);
            slots.push(6);
            slots
        }
        SettingsSection::Chat => {
            let mut slots = vec![0];
            if SettingReset::ChatText.changes(settings) {
                slots.push(3);
            }
            slots.push(1);
            if SettingReset::ChatWidth.changes(settings) {
                slots.push(4);
            }
            slots.push(2);
            if SettingReset::ChatTimestamps.changes(settings) {
                slots.push(5);
            }
            slots
        }
        SettingsSection::Diagnostics => DIAGNOSTICS_CONTROLS.to_vec(),
    }
}

/// The tab stops the sheet puts before a section's body controls: the four
/// section entries, then the close button. `SpectateApp::settings_focus`
/// counts them first, so this is the offset from a body position to its focus
/// index. `the_keyboard_cursor_is_the_only_thing_that_rings_a_row_control`
/// keeps it equal to the list it describes.
const SETTINGS_LEADING_TARGETS: usize = 5;

/// Whether the sheet's keyboard cursor is on the body control in `slot`. Only
/// Tab, Shift+Tab, opening the sheet, and picking a section move the cursor, so
/// a ring drawn from this can never come from a mouse press.
fn settings_slot_keyboard_focus(focus: usize, slots: &[usize], slot: usize) -> bool {
    slots
        .iter()
        .position(|entry| *entry == slot)
        .is_some_and(|position| focus == SETTINGS_LEADING_TARGETS + position)
}

struct SpectateApp {
    settings: Settings,
    settings_path: PathBuf,
    channel_input: String,
    channel_caret: usize,
    channel_anchor: Option<usize>,
    /// Character under the press that started a pointer selection.
    channel_drag: Option<usize>,
    channel_error: Option<SharedString>,
    status: SharedString,
    status_is_error: bool,
    /// The last failure line and the one action that helps. Kept until the
    /// next attempt, so a retry or a channel switch replaces it.
    failure: Option<failure::Notice>,
    resolve_generation: u64,
    focus_handle: FocusHandle,
    screen_focus: FocusHandle,
    /// One keyboard handle per player bar control, so the Tab order and the
    /// focus ring share one source.
    player_focus: Vec<(PlayerBarControl, FocusHandle)>,
    /// One keyboard handle per shell control, so the titlebar, the sidebar, the
    /// composer, and the volume track share the player bar's focus rule.
    shell_focus: Vec<(ShellControl, FocusHandle)>,
    /// Keyboard focus for the player volume slider, so Home and End reach its
    /// ends.
    volume_focus: FocusHandle,
    /// The quality button in the channel bar, which opens the drawer.
    quality_toggle_focus: FocusHandle,
    /// The drawer's chip handles, grown to the rendition count on paint.
    quality_focus: Vec<FocusHandle>,
    /// The rendition the drawer's keyboard cursor is on.
    quality_cursor: usize,
    /// One handle per login card control, so the Tab order, the ring, and the
    /// Enter and arrow keys share one source.
    login_focus: Vec<(LoginControl, FocusHandle)>,
    /// The token field's handle, used when the card opens on a refused or
    /// missing token so typing can start at once.
    token_focus: FocusHandle,
    /// Whether the shortcut panel is up, and the handle that holds its keys
    /// while it is.
    shortcuts_open: bool,
    shortcuts_focus: FocusHandle,
    /// The quick switcher: whether it is up, its filter text, the rows built
    /// from memory, the highlighted row, and the handle that holds its keys.
    switcher_open: bool,
    switcher_query: String,
    switcher_rows: Vec<quick_switch::Row>,
    switcher_highlight: usize,
    switcher_focus: FocusHandle,
    /// The confirm dialog's stops: cancel, then accept.
    confirm_focus: Vec<FocusHandle>,
    /// The stop an open dialog gives the keyboard back to.
    focus_return: FocusStop,
    /// Whether a dialog held the keyboard on the last frame, so the shell
    /// takes focus when it opens and gives it back when it closes.
    confirm_held: bool,
    login_held: bool,
    bounds_subscription: Option<Subscription>,
    mpv: Option<Mpv>,
    /// Increments whenever playback starts or stops, so a late MPV startup
    /// cannot replace a newer request.
    playback_generation: u64,
    /// Set when a pending MPV startup is no longer wanted.
    playback_cancel: Option<Arc<AtomicBool>>,
    mpv_path: PathBuf,
    hwnd: Option<isize>,
    video_hwnd: Option<isize>,
    video_fitted: bool,
    /// The last native video fit. Resizing the mpv child is expensive, so a
    /// render that did not move the clip must not touch it again.
    video_fit: Option<VideoFit>,
    video_ready: bool,
    /// Whether mpv has rendered a frame into the host. `FileLoaded` is too
    /// early: the output window exists then, but it holds nothing.
    video_started: bool,
    video_visible: bool,
    loading: bool,
    /// A load that never produces `FileLoaded` must not leave "Tuning" up
    /// forever. mpv's own network timeout is ten seconds.
    loading_since: Option<Instant>,
    /// When the player last reached `FileLoaded`. The recovery ladder resets
    /// only once this is `HEALTHY_PLAYBACK` old.
    loaded_at: Option<Instant>,
    recovering: bool,
    /// When the next automatic recovery attempt is due.
    recover_at: Option<Instant>,
    /// In-place reloads of the same proxy playlist, with the moment the count
    /// started. Two inside the window then the full recovery takes over.
    reload_window: Option<(Instant, u8)>,
    /// Live ends since the last healthy stretch. A stream that keeps ending
    /// without playing for `HEALTHY_PLAYBACK` stops after `LIVE_END_RETRIES`.
    live_end_retries: u8,
    /// The retry ladder for recovery and mpv restarts.
    recovery_backoff: RecoveryBackoff,
    /// The last scheduled attempt and the delay that led to it.
    recovery_attempt: u32,
    recovery_delay: Duration,
    /// Set when a recovery attempt starts, consumed by the next FileLoaded.
    recovery_resume_pending: bool,
    /// The network side of a wake, so a stopped stream is retried once when
    /// its host answers again.
    wake: wake::Watch,
    /// Whether the resolve in flight is the one wake retry, which gets no
    /// second automatic attempt.
    wake_retry: bool,
    playing_channel: Option<String>,
    /// Set when file-loaded arrived before mpv reported a frame rate.
    fps_log_pending: bool,
    stream_info: Option<StreamMetadata>,
    stream_info_error: Option<SharedString>,
    stream_info_generation: u64,
    metadata_cancel: Option<Arc<AtomicBool>>,
    resolve_cancel: Option<Arc<AtomicBool>>,
    seven_tv_cancel: Option<Arc<AtomicBool>>,
    ad_cancel: Option<Arc<AtomicBool>>,
    vods_cancel: Option<Arc<AtomicBool>>,
    vod_info_cancel: Option<Arc<AtomicBool>>,
    session: Option<PlaybackSession>,
    /// The running local HLS proxy, when live playback uses it.
    proxy: Option<Proxy>,
    /// The last proxy state shown in the status bar.
    proxy_shown: Option<(bool, bool)>,
    /// The proxy window mirrored from its poll, so a paint does not lock it.
    proxy_seekable: bool,
    proxy_window_seconds: f64,
    /// The estimated distance behind live after a relative DVR step.
    live_behind: Option<f64>,
    /// Adaptive quality decisions for the current live playback.
    adaptive: adaptive::AdaptiveQuality,
    /// The clock the adaptive sampler reads. It never resets, so a cooldown
    /// outlives a quality change.
    adaptive_clock: Instant,
    /// The last automatic rendition step, shown in Stats.
    adaptive_note: Option<SharedString>,
    /// The viewer picked a rendition by hand; automatic stepping stays out.
    quality_pinned: bool,
    /// The rendition this playback started on. A step up never passes it.
    quality_ceiling: Option<String>,
    /// A debug-build fault for the next proxy, used by the self check.
    #[cfg(debug_assertions)]
    proxy_fault: Option<Duration>,
    last_volume: f32,
    muted: bool,
    muted_badge: bool,
    vod_speed: f64,
    time_display: TimeDisplay,
    chat_density: ChatDensity,
    /// The settings slider whose track took the press that is still held. A
    /// pointer move only moves that slider, never one the press passed over.
    settings_slider_drag: Option<SettingsSlider>,
    /// The reset button the held press landed on, if any. It only colours that
    /// control: a press that ends anywhere writes nothing.
    settings_reset_press: ResetPress,
    fullscreen: bool,
    /// Show the chat column in fullscreen, toggled from the player bar.
    fullscreen_chat: bool,
    /// Windowed fill: the video takes the current window without changing it.
    fill_window: bool,
    /// 0 is the normal layout, 1 is fill. Every collapsing edge follows this.
    fill_amount: f32,
    /// Start time and starting amount of the running fill transition.
    fill_anim: Option<(Instant, f32)>,
    controls_visible: bool,
    /// 0 hides the fill-mode bottom chrome, 1 shows it.
    controls_amount: f32,
    controls_anim: Option<(Instant, f32)>,
    seek_preview: Option<f64>,
    pending_seek: Option<f64>,
    last_vod_save: Instant,
    /// Rate limit for automatic muted-range skips.
    muted_skip_at: Option<Instant>,
    last_mouse_move: Instant,
    /// Window origin and pointer position during a title bar drag.
    window_drag: Option<(i32, i32, i32, i32)>,
    /// A caption press that Windows has not taken over yet.
    pending_drag: Option<(i32, i32, i32, i32)>,
    /// When the shell move loop was requested for the pending press.
    move_requested_at: Option<Instant>,
    /// The sleep timer pauses playback at a deadline set from the player bar.
    /// It lives in memory only, so a restart clears it.
    sleep_timer: sleep_timer::SleepTimer,
    /// The countdown text the poll painted last, so a tick repaints only when
    /// the label changes.
    sleep_label: Option<String>,
    quality_open: bool,
    /// 0 is closed and 1 is fully open. The drawer height and the video
    /// margins animate on the same value so the player does not jump.
    quality_amount: f32,
    quality_anim: Option<(Instant, f32)>,
    stats_open: bool,
    /// The in-app settings sheet, opened from the sidebar's account button.
    settings_open: bool,
    settings_section: SettingsSection,
    /// 0 is fully closed and 1 is open. The card's opacity, scale, rise, and
    /// the backdrop all read this one eased value.
    settings_amount: f32,
    settings_anim: Option<(Instant, f32)>,
    /// Position in the sheet's keyboard order: the nav entries, the close
    /// button, then the chosen section's controls.
    settings_focus: usize,
    settings_nav_focus: Vec<FocusHandle>,
    settings_body_focus: Vec<FocusHandle>,
    settings_close_focus: FocusHandle,
    /// Local time minus UTC, sampled once for chat send times.
    local_utc_offset: i64,
    /// The settings body's scroll position, so the sheet can draw its own
    /// scrollbar and keep it between section switches.
    settings_scroll: ScrollHandle,
    chat: Option<ChatConnection>,
    chat_channel: Option<String>,
    /// When a failed chat connect may be tried again.
    chat_retry_at: Option<Instant>,
    /// Queued sends lost by the last disconnect, reported by the following
    /// `Disconnected` event.
    chat_dropped: usize,
    chat_status: SharedString,
    /// The room's modes from the last `ROOMSTATE`. Twitch reports only changed
    /// tags after the join, so this is the merged state. Reset with the room.
    chat_modes: RoomModes,
    /// When the last accepted send left, for the room's slow-mode window.
    chat_slow_at: Option<Instant>,
    /// Whole seconds the composer last showed as a cooldown, so the polling
    /// loop repaints on the tick instead of on every poll.
    chat_wait_seconds: u64,
    chat_composer: Composer,
    chat_focus: FocusHandle,
    /// The composer's horizontal scroll, so a message longer than the field
    /// keeps its newest text and caret in view.
    chat_composer_scroll: ScrollHandle,
    /// The message the last click landed on, so Ctrl+C and the copy menu know
    /// which row the user meant. Cleared with the rows.
    chat_focused: Option<String>,
    /// Whether the chat copy menu is open, and the popup window that shows it.
    chat_menu: bool,
    chat_menu_window: Option<WindowHandle<ChatMenuView>>,
    /// The status line text a copy replaced, restored when the confirmation
    /// clears so a copy does not leave the chat state hidden.
    chat_status_flash: Option<SharedString>,
    chat_highlight: LocalHighlight,
    chat_budget: SendBudget,
    chat_pending: VecDeque<String>,
    chat_rows: VecDeque<ChatRow>,
    /// The rows each channel ended with, so a return to it lists them again.
    /// Memory only: nothing here is written to disk.
    chat_history: ChatHistory<ChatRow>,
    /// Resolved fragments per message id. Rendering reads these instead of
    /// resolving all 200 retained messages on every paint.
    chat_fragments: HashMap<String, Vec<ChatPart>>,
    /// How many chat rows still show each emote image, so a trimmed row can
    /// release its decoded frames and the cache stops churning visible emotes.
    chat_image_refs: HashMap<String, usize>,
    /// The cumulative frame starts per chat emote image, cached when it
    /// decodes so a paint binary searches instead of summing every delay.
    chat_frame_timings: HashMap<String, Arc<FrameTiming>>,
    /// Author colours already adjusted against a background, so a busy chat
    /// does not walk the lightness ramp for the same colour every paint.
    author_colors: AuthorColors,
    /// Messages received since the last clear, used for stable row stripes.
    chat_sequence: u64,
    /// Virtualizes chat rows so only the visible rows and their overdraw are
    /// laid out, painted, and animated.
    chat_list: ListState,
    /// Whether chat sticks to the newest message. A wheel scroll up pauses
    /// it, so the older messages stay put while the chat keeps arriving.
    chat_follow: bool,
    /// Messages received while chat is paused, for the return button.
    chat_unread: u64,
    /// One app-wide animation clock, so every copy of an emote paints the
    /// same frame and a slow paint skips frames instead of slowing playback.
    chat_epoch: Instant,
    /// When the chat's animated emotes next change frame. A wake is already
    /// scheduled for it, so a paint does not ask for the display's next frame.
    emote_frame_due: Cell<Option<Instant>>,
    /// Offscreen and non-chat image completions set this instead of notifying
    /// once per completion. Visible chat images notify directly.
    chat_images_dirty: bool,
    /// The 7TV emote under the pointer, before its card opens.
    emote_hover: Option<EmoteHover>,
    /// The open 7TV card, in its own window above the video.
    emote_card: Option<WindowHandle<EmoteCardView>>,
    /// Uploaders fetched from the emote detail endpoint, cached per id.
    emote_owners: HashMap<String, Option<String>>,
    /// Smaller card URLs to try in order if an animated card fails its limits.
    emote_card_fallbacks: HashMap<String, VecDeque<String>>,
    /// The channel id of the VOD session, kept for a replay toggle.
    vod_channel_id: Option<String>,
    /// VOD chat replay while a VOD plays.
    vod_replay: Option<VodReplay>,
    /// One chat replay client, so pages reuse its connection.
    replay_client: Arc<ChatReplay>,
    chat_collapsed: bool,
    /// The chat column's target visibility, and the amount the column and
    /// video margins animate with. The contents keep their full width and are
    /// clipped by the animated column.
    chat_open: bool,
    chat_amount: f32,
    chat_anim: Option<(Instant, f32)>,
    vods_open: bool,
    vods: Vec<Vod>,
    vods_loading: bool,
    vods_error: Option<SharedString>,
    vods_channel: String,
    vods_generation: u64,
    /// The rows the VOD panel has laid out, so it builds only what is on
    /// screen instead of every row in a hundred video archive.
    vods_list: ListState,
    /// The open right panel is the watch history, not the channel's archives.
    vods_history: bool,
    /// How far the right column has slid open. The chat keeps its own amount,
    /// so swapping between the two does not move the column twice.
    vods_amount: f32,
    /// The running slide of the right column, in flight while the time is set.
    vods_anim: Option<(Instant, f32)>,
    /// Whether a followed channel's right-click menu is open. Its window is
    /// separate from the shell so the video's window cannot cut it off.
    follow_menu: bool,
    /// The popup window that shows the menu, closed from the background poll.
    follow_menu_window: Option<WindowHandle<FollowMenuView>>,
    /// The row a keyboard menu was opened for, and the entry it is on. A
    /// pointer menu keeps both empty, so its look does not change.
    follow_menu_login: Option<String>,
    follow_menu_entry: Option<usize>,
    /// When this launch started, so the splash can hold and then fade.
    boot_at: Instant,
    /// When the first follow refresh settled, so the splash can wait for it.
    boot_ready_at: Option<Instant>,
    /// Avatar image keys queued by the first refresh. The splash holds until
    /// they load or fail, so the followed list appears with its pictures.
    boot_avatar_keys: Vec<String>,
    /// Video id whose history row has a context menu open.
    vod_menu: Option<String>,
    current_vod: Option<Vod>,
    /// A VOD with a saved playhead, waiting for the viewer to resume or start
    /// over.
    vod_resume_prompt: Option<VodResumePrompt>,
    /// A VOD the viewer chose to start over, until its session begins.
    vod_start_over: Option<String>,
    /// Newest-first archive order for the playing VOD, so the player bar can
    /// step to the adjacent archive.
    vod_sequence: Vec<Vod>,
    vod_sequence_channel: String,
    vod_sequence_generation: u64,
    chat_room_id: Option<String>,
    seven_tv_channel_id: Option<String>,
    /// When a failed 7TV channel lookup may be tried again on a stable socket.
    seven_tv_retry_at: Option<Instant>,
    /// The FFZ and BTTV channel sets, kept so a live 7TV update can be merged
    /// over them instead of replacing them.
    ffz_channel: EmoteSet,
    bttv_channel: EmoteSet,
    seven_tv_channel: EmoteSet,
    seven_tv_global: EmoteSet,
    seven_tv_generation: u64,
    /// The live 7TV subscription for the current set, so a change mid-stream
    /// lands without a channel switch.
    seven_tv_events: Option<SevenTvEvents>,
    /// Debounced public channel search, hosted by its own dropdown window.
    channel_search: Vec<ChannelHit>,
    /// The row the dropdown's keyboard highlight is on. It stays inactive
    /// while the field is being typed into.
    channel_search_highlight: channel_search_keys::Highlight,
    channel_search_generation: u64,
    /// The dropdown is open while the field holds a searchable query. It sits
    /// above the native video window and does not reserve shell space.
    channel_search_open: bool,
    channel_search_busy: bool,
    channel_search_cancel: Option<Arc<AtomicBool>>,
    /// The dropdown's own window, above the video window.
    channel_search_window: Option<WindowHandle<ChannelSearchView>>,
    /// A channel from the command line. It opens once and is never written to
    /// the settings, so the next normal launch opens the saved channel.
    launch_channel: Option<String>,
    /// A window size from the command line is for this run only, so no move,
    /// resize, or close writes a geometry back.
    window_size_pinned: bool,
    /// The last window title set, so the taskbar updates only on a change.
    window_title: Option<String>,
    images: ImageCache<Arc<RenderImage>>,
    /// Decode tasks that have not reported back yet. Kept here rather than
    /// derived from the cache because clearing a prefix drops cache entries
    /// while their tasks are still running.
    image_loads: crate::image_cache::DecodeSlots,
    /// Visible row requests drained at the end of paint and by the 250ms poll,
    /// so offscreen history never queues downloads and an evicted visible
    /// image reloads.
    image_requests: RefCell<VecDeque<(String, String)>>,
    /// Images that arrived while the decode slots were full.
    deferred_images: VecDeque<(String, String)>,
    /// The shipped titlebar art, decoded once at startup.
    brand_mark: Option<Arc<RenderImage>>,
    brand_wordmark: Option<Arc<RenderImage>>,
    /// Images the cache removed during this update. `App::drop_image` needs
    /// the current window, which is off `App.windows` while an update runs, so
    /// the next paint releases these with the window in hand.
    dropped_images: Vec<Arc<RenderImage>>,
    auth: Option<AuthState>,
    auth_generation: u64,
    /// Serializes auth file writes with sign-out and rejects a stale save.
    auth_file: Arc<AuthFile>,
    /// The last saved-login failure, so the signed-out card can match it.
    login_reason: Option<LoginReason>,
    login_open: bool,
    login_method: LoginMethod,
    device_login: Option<DeviceLogin>,
    login_generation: u64,
    token_input: String,
    /// The session token the viewer already accepted. Stays in memory only.
    token_consent: TokenConsent,
    client_id_input: String,
    login_busy: bool,
    login_error: bool,
    login_status: SharedString,
    /// An import or a history clear waiting for the viewer to accept it.
    confirm: Option<Confirmation>,
    followed: Vec<FollowedChannel>,
    followed_loading: bool,
    followed_error: Option<SharedString>,
    followed_generation: u64,
    /// Logins that were live at the last good refresh. `None` until one lands,
    /// so the first refresh of a session records and flashes nothing.
    live_logins: Option<BTreeSet<String>>,
    /// The scroll position of the followed list, kept across renders.
    follow_scroll: UniformListScrollHandle,
    /// The last followed-list offset, so a scroll closes the hover card.
    follow_scroll_at: Option<Point<Pixels>>,
    /// The followed row the keyboard is on, by login. A login survives the
    /// re-sort a favourite toggle runs, which an index would not.
    follow_cursor: Option<String>,
    /// Keyboard focus for the followed list. Once it has focus its own keys
    /// move the cursor instead of the volume.
    follow_focus: FocusHandle,
    sidebar_collapsed: bool,
    sidebar_forced_open: bool,
    /// The running width transition: start time, starting width, and target.
    /// `None` means the sidebar is already at its target.
    sidebar_anim: Option<(Instant, f32, f32)>,
    chat_forced_open: bool,
    channel_profile: Option<ChannelProfile>,
    follow_hover: Option<FollowHover>,
    follow_card: Option<WindowHandle<FollowCardView>>,
    /// Cards for followed channels that went live while the app runs.
    toasts: Toasts,
    /// True once the debug-only mention row and live card went in, so a busy
    /// chat adds them once. A release build has no such input.
    #[cfg(debug_assertions)]
    fake_input_done: bool,
    /// The card stack's own window. The video window covers the client area,
    /// so nothing painted in the shell would show above the video.
    toast_window: Option<WindowHandle<LiveToastView>>,
    /// How many cards that window was opened for, so a count change reopens it
    /// at the new height instead of leaving empty space over the video.
    toast_window_count: usize,
    /// The fullscreen or fill state the stack was last placed for.
    toast_suppressed: bool,
    /// The expiry clock runs while a card is up.
    toast_clock_running: bool,
    toast_clock_generation: u64,
    /// Invalides an older sync queued by a change made in the card window.
    toast_sync_generation: u64,
    storyboard: Option<Storyboard>,
    scrub_hover: Option<ScrubHover>,
    scrub_preview: Option<WindowHandle<ScrubPreviewView>>,
    scrub_hwnd: Option<isize>,
    /// The pointer's last position on the seek bar while it rests there.
    scrub_intent_at: Option<f32>,
    /// Invalides an older rest timer when the pointer moves or leaves.
    scrub_intent_generation: u64,
    window_bounds: Bounds<Pixels>,
    /// The outer rectangle at the last bounds change, kept so a close that
    /// lands inside the save delay still writes the window's place.
    window_outer: WindowBounds,
    settings_dirty: bool,
    settings_dirty_at: Instant,
    settings_saving: bool,
    /// Serializes the debounced save and the shutdown save, and lets a stale
    /// snapshot decline to write over a newer one.
    settings_save_lock: Arc<Mutex<()>>,
    settings_epoch: Arc<AtomicU64>,
    settings_closing: Arc<AtomicBool>,
    /// A check is in flight, so a second request is ignored.
    update_checking: bool,
    /// The last manual check's result, shown beside the sidebar button. Empty
    /// until the viewer asks for a check.
    update_notice: SharedString,
    update_notice_error: bool,
    /// The line under the diagnostics copy button, set once the text is on the
    /// clipboard. Empty until then.
    diagnostics_notice: SharedString,
    update: UpdateState,
}

#[derive(Clone, Copy, PartialEq)]
struct VideoFit {
    dpi: u32,
    window_x: f32,
    window_y: f32,
    window_width: f32,
    window_height: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

struct FollowHover {
    login: String,
    y: f32,
    since: Instant,
    shown: bool,
}

struct EmoteHover {
    emote: Emote,
    /// Window-relative pointer position when the hover started.
    point: Point<Pixels>,
    since: Instant,
    shown: bool,
}

/// The full stream title, shown on hover when the channel bar has to shorten
/// it. The bar keeps one line, so this is the only place the whole title is
/// readable.
struct TitleTooltip {
    text: SharedString,
}

impl Render for TitleTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(480.0))
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(RAISED))
            .text_size(px(12.0))
            .text_color(rgb(TEXT))
            .child(self.text.clone())
    }
}

struct EmoteCardView {
    id: String,
    name: String,
    owner: Option<String>,
    image: Option<Arc<RenderImage>>,
    total: Option<Duration>,
    started: Instant,
    /// When this window next needs a paint for the GIF's next frame. A wake is
    /// already scheduled for it.
    frame_due: Option<Instant>,
    global: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// A stop the Tab order can visit. A dialog remembers the stop it took focus
/// from instead of a bare handle: a handle can outlive the control it belongs
/// to, and focus would then land on nothing.
enum FocusStop {
    Field,
    Player(PlayerBarControl),
    QualityToggle,
    Chip(usize),
    Followed,
    Shell(ShellControl),
}

/// A control in the window shell, outside the player bar, that the Tab order
/// visits. Each variant is one painted control, and `visible_shell_controls`
/// holds one entry per control on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellControl {
    Watch,
    History,
    Update,
    LoginTitle,
    Account,
    LoginSide,
    SettingsLink,
    SidebarToggle,
    ChatComposer,
    SendChat,
    Volume,
    CheckUpdates,
}

/// A control in the login card. The tab group is one stop: Left and Right
/// change which tab is shown, and Tab moves to the next control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoginControl {
    Method,
    OpenTwitch,
    Paste,
    LogIn,
    ChangeClientId,
    OpenAppConsole,
    SaveClientId,
    UseToken,
    UsePairing,
    CopyCode,
    Activate,
    NewCode,
    GetCode,
    Cancel,
    Close,
}

impl LoginControl {
    const ALL: [LoginControl; 15] = [
        LoginControl::Method,
        LoginControl::OpenTwitch,
        LoginControl::Paste,
        LoginControl::LogIn,
        LoginControl::ChangeClientId,
        LoginControl::OpenAppConsole,
        LoginControl::SaveClientId,
        LoginControl::UseToken,
        LoginControl::UsePairing,
        LoginControl::CopyCode,
        LoginControl::Activate,
        LoginControl::NewCode,
        LoginControl::GetCode,
        LoginControl::Cancel,
        LoginControl::Close,
    ];
}

/// The login card's stops in paint order. The token card, the pairing card with
/// no client id, the pairing card with a code, and the pairing card waiting for
/// one all show different controls, so the stop list follows the branch.
fn login_stops(method: LoginMethod, has_client_id: bool, has_device: bool) -> Vec<LoginControl> {
    let mut stops = vec![LoginControl::Method];
    if method == LoginMethod::Token {
        stops.extend([
            LoginControl::OpenTwitch,
            LoginControl::Paste,
            LoginControl::LogIn,
            LoginControl::UsePairing,
        ]);
    } else if !has_client_id {
        stops.extend([
            LoginControl::OpenAppConsole,
            LoginControl::Paste,
            LoginControl::SaveClientId,
            LoginControl::UseToken,
        ]);
    } else if has_device {
        stops.extend([
            LoginControl::CopyCode,
            LoginControl::Activate,
            LoginControl::NewCode,
            LoginControl::ChangeClientId,
        ]);
    } else {
        stops.extend([
            LoginControl::GetCode,
            LoginControl::UseToken,
            LoginControl::ChangeClientId,
        ]);
    }
    stops.push(LoginControl::Cancel);
    stops.push(LoginControl::Close);
    stops
}

/// Left and Right step the login tab group. With two tabs both directions
/// move to the other one, so the pair wraps. Any other key leaves the choice
/// alone.
fn login_method_step(current: LoginMethod, key: &str) -> Option<LoginMethod> {
    match key {
        "left" | "right" => Some(match current {
            LoginMethod::Pairing => LoginMethod::Token,
            LoginMethod::Token => LoginMethod::Pairing,
        }),
        _ => None,
    }
}

impl ShellControl {
    const ALL: [ShellControl; 12] = [
        ShellControl::Watch,
        ShellControl::History,
        ShellControl::Update,
        ShellControl::LoginTitle,
        ShellControl::Account,
        ShellControl::LoginSide,
        ShellControl::SettingsLink,
        ShellControl::SidebarToggle,
        ShellControl::ChatComposer,
        ShellControl::SendChat,
        ShellControl::Volume,
        ShellControl::CheckUpdates,
    ];
}

/// The whole Tab order as stops, without handles, so a test can hold it to the
/// rules: no repeats, one entry per painted control, chips numbered from zero.
fn focus_order(
    player: &[PlayerBarControl],
    quality: bool,
    chips: usize,
    followed: bool,
    shell: &[ShellControl],
) -> Vec<FocusStop> {
    let mut stops = vec![FocusStop::Field];
    stops.extend(player.iter().map(|control| FocusStop::Player(*control)));
    if quality {
        stops.push(FocusStop::QualityToggle);
    }
    stops.extend((0..chips).map(FocusStop::Chip));
    if followed {
        stops.push(FocusStop::Followed);
    }
    stops.extend(shell.iter().map(|control| FocusStop::Shell(*control)));
    stops
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayerBarLayout {
    Full,
    Short,
    Compact,
    Tiny,
}

impl PlayerBarLayout {
    /// Fill is the one action that never drops. Only its label goes away in
    /// the Tiny tier, where the icon still occupies the button.
    fn fill_label(self, filled: bool) -> Option<&'static str> {
        (self != Self::Tiny).then_some(if filled { "Exit fill" } else { "Fill" })
    }
}

/// One VOD's chat replay. Pages are fetched by offset from the playback
/// position, and a jump discards the old page through the generation.
struct VodReplay {
    video_id: String,
    queue: VecDeque<ReplayMessage>,
    /// Whole playback second of the last page kept, plus the page overlap
    /// dropped by message id.
    last_offset: f64,
    start_offset: f64,
    /// The VOD's length, so an empty page can be probed forward.
    length: f64,
    previous_ids: BTreeSet<String>,
    position: f64,
    started: bool,
    fetching: bool,
    exhausted: bool,
    errors: u8,
    /// Consecutive pages with no comments. A quiet stretch is worth probing;
    /// a VOD with chat disabled is not worth hundreds of requests.
    empty_probes: u8,
    retry_at: Option<Instant>,
    generation: u64,
}

impl Render for EmoteCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let image = self.image.clone();
        let mut due = None;
        let frame_index = image.as_ref().and_then(|image| {
            if image.frame_count() <= 1 {
                return None;
            }
            let total = self.total.unwrap_or_else(|| frame_delays(image));
            self.total = Some(total);
            let elapsed = self.started.elapsed();
            let frame = animated_frame(elapsed, image.frame_count(), total, |index| {
                Duration::from(image.delay(index))
            });
            if let Some(remaining) =
                next_frame_delay(elapsed, image.frame_count(), total, frame, |index| {
                    Duration::from(image.delay(index))
                })
            {
                due = Some(self.started + elapsed + remaining);
            }
            Some(frame)
        });
        if let Some(due) = due {
            self.schedule_frame(due, cx);
        }
        emote_card(
            &self.name,
            self.owner.as_deref(),
            image,
            frame_index,
            self.global,
        )
    }
}

impl EmoteCardView {
    /// Wake this window when the card's next frame is due. A paint that asked
    /// for the display's next frame kept the card at the monitor's rate.
    fn schedule_frame(&mut self, due: Instant, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(pending) = self.frame_due
            && pending > now
            && pending <= due
        {
            return;
        }
        self.frame_due = Some(due);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(due.saturating_duration_since(Instant::now()))
                .await;
            this.update(cx, |this, cx| {
                if this.frame_due != Some(due) {
                    return;
                }
                this.frame_due = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

fn emote_card(
    name: &str,
    owner: Option<&str>,
    image: Option<Arc<RenderImage>>,
    frame_index: Option<usize>,
    global: bool,
) -> Div {
    let mut frame = div()
        .w_full()
        .h(px(EMOTE_CARD_IMAGE_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .bg(rgb(0x000000));
    if let Some(image) = image {
        if let Some(frame_index) = frame_index {
            // The card has its own clock, but each frame is painted through
            // the same multi-frame path as chat. GPUI's img would hold the
            // first frame, which is why the card looked static.
            let source_width = image.size(0).width.0 as f32;
            let source_height = image.size(0).height.0 as f32;
            let scale =
                (EMOTE_CARD_WIDTH / source_width).min(EMOTE_CARD_IMAGE_HEIGHT / source_height);
            let target_width = source_width * scale;
            let target_height = source_height * scale;
            let painted = image.clone();
            frame = frame.child(
                div().w(px(target_width)).h(px(target_height)).child(
                    canvas(
                        move |_, _, _| frame_index,
                        move |bounds, frame, window, _| {
                            let _ = window.paint_image(
                                bounds,
                                Corners::default(),
                                painted.clone(),
                                frame,
                                false,
                            );
                        },
                    )
                    .w_full()
                    .h_full(),
                ),
            );
        } else {
            frame = frame.child(
                img(ImageSource::Render(image))
                    .id("emote-card-image")
                    .w_full()
                    .h_full()
                    .object_fit(ObjectFit::ScaleDown),
            );
        }
    } else {
        frame = frame.child(
            div()
                .w(px(64.0))
                .h(px(64.0))
                .rounded(px(6.0))
                .bg(rgb(BORDER)),
        );
    }

    div()
        .w(px(EMOTE_CARD_WIDTH))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(6.0))
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(BORDER))
        .child(frame)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(1.0))
                .py(px(8.0))
                .px(px(8.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .child(SharedString::from(name.to_string())),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(MUTED))
                        .child(SharedString::from(owner.unwrap_or("7TV").to_string())),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(DIM))
                        .child(if global {
                            "7TV Global Emotes"
                        } else {
                            "7TV Channel Emotes"
                        }),
                ),
        )
}

/// The cache key for the larger hover-card image of a 7TV emote.
fn emote_card_key(id: &str) -> String {
    format!("emote:{id}:card")
}

/// Chat images are keyed by URL, not id: native, FFZ, BTTV, and 7TV numeric
/// ids can overlap, and an id-only key can show another source's image.
fn emote_image_key(emote: &Emote) -> String {
    format!("emote:{}", emote.url)
}

/// One painted chat fragment. The image key is built when the row resolves, so
/// a paint reuses it instead of allocating one per emote per frame.
enum ChatPart {
    Text(String),
    Emote { emote: Emote, key: SharedString },
}

fn chat_part(fragment: Fragment) -> ChatPart {
    match fragment {
        Fragment::Text(text) => ChatPart::Text(text),
        Fragment::Emote(emote) => {
            let key = SharedString::from(emote_image_key(&emote));
            ChatPart::Emote { emote, key }
        }
    }
}

/// The emote id inside a card cache key, or None for a chat image key.
fn emote_card_id(key: &str) -> Option<&str> {
    key.strip_prefix("emote:")
        .and_then(|rest| rest.strip_suffix(":card"))
}

struct FollowCardView {
    channel: FollowedChannel,
    preview: Option<Arc<RenderImage>>,
}

struct FollowMenuView {
    login: String,
    name: String,
    favorite: bool,
    /// The channel has its own quality, volume, or mute to drop.
    overrides: bool,
    /// The entry the keyboard is on, or None for a pointer menu.
    selected: Option<usize>,
    app: Entity<SpectateApp>,
}

impl FollowMenuView {
    /// Move the keyboard highlight. The menu window is non-activating, so the
    /// shell owns the keys and pushes the highlighted row here.
    fn select(&mut self, selected: Option<usize>) -> bool {
        if self.selected == selected {
            return false;
        }
        self.selected = selected;
        true
    }
}

impl Render for FollowMenuView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let favorite_app = self.app.clone();
        let favorite_login = self.login.clone();
        let vods_app = self.app.clone();
        let vods_login = self.login.clone();
        let close_app = self.app.clone();

        div()
            .w_full()
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .rounded(px(6.0))
            .bg(rgb(RAISED))
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .px(px(6.0))
                    .py(px(3.0))
                    .text_size(px(9.0))
                    .text_color(rgb(DIM))
                    .truncate()
                    .child(SharedString::from(self.name.clone())),
            )
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                close_app.update(cx, |app, cx| app.close_follow_menu(cx));
                // The app cannot remove this window while this window is the
                // one updating, so the menu closes itself instead.
                window.remove_window();
            })
            .child(
                div()
                    .id("follow-menu-favorite")
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT))
                    .bg(rgb(if self.selected == Some(0) {
                        SELECTED
                    } else {
                        RAISED
                    }))
                    .hover(|style| style.bg(rgb(HOVER)))
                    .on_click(move |_, window, cx| {
                        favorite_app.update(cx, |app, cx| app.toggle_favorite(&favorite_login, cx));
                        window.remove_window();
                    })
                    .child(if self.favorite {
                        "Remove from favourites"
                    } else {
                        "Add to favourites"
                    }),
            )
            .child(
                div()
                    .id("follow-menu-vods")
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT))
                    .bg(rgb(if self.selected == Some(1) {
                        SELECTED
                    } else {
                        RAISED
                    }))
                    .hover(|style| style.bg(rgb(HOVER)))
                    .on_click(move |_, window, cx| {
                        vods_app.update(cx, |app, cx| app.open_vods_from_menu(&vods_login, cx));
                        window.remove_window();
                    })
                    .child("Open VODs"),
            )
            .children(self.overrides.then(|| {
                let reset_app = self.app.clone();
                let reset_login = self.login.clone();
                div()
                    .id("follow-menu-reset")
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT))
                    .bg(rgb(if self.selected == Some(2) {
                        SELECTED
                    } else {
                        RAISED
                    }))
                    .hover(|style| style.bg(rgb(HOVER)))
                    .on_click(move |_, window, cx| {
                        reset_app.update(cx, |app, cx| app.reset_channel_prefs(&reset_login, cx));
                        window.remove_window();
                    })
                    .child("Reset to global settings")
            }))
    }
}

/// The chat copy menu. It is a pointer menu with no keyboard of its own, so it
/// opens in its own window at the pointer, the way the follow menu does, and
/// the shell keeps the focus it had.
struct ChatMenuView {
    message: ChatMessage,
    app: Entity<SpectateApp>,
}

impl Render for ChatMenuView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let message_app = self.app.clone();
        let name_app = self.app.clone();
        let copy_message = self.message.clone();
        let copy_name = self.message.clone();
        let close_app = self.app.clone();

        div()
            .w_full()
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .rounded(px(6.0))
            .bg(rgb(RAISED))
            .border_1()
            .border_color(rgb(BORDER))
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                close_app.update(cx, |app, cx| app.close_chat_menu(cx));
                // The app cannot remove this window while this window is the
                // one updating, so the menu closes itself instead.
                window.remove_window();
            })
            .child(
                div()
                    .px(px(6.0))
                    .py(px(3.0))
                    .text_size(px(9.0))
                    .text_color(rgb(DIM))
                    .truncate()
                    .child(SharedString::from(self.message.author.name.clone())),
            )
            .child(
                div()
                    .id("chat-menu-copy-message")
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT))
                    .hover(|style| style.bg(rgb(HOVER)))
                    .on_click(move |_, window, cx| {
                        message_app.update(cx, |app, cx| app.copy_chat_message(&copy_message, cx));
                        window.remove_window();
                    })
                    .child("Copy message"),
            )
            .child(
                div()
                    .id("chat-menu-copy-username")
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT))
                    .hover(|style| style.bg(rgb(HOVER)))
                    .on_click(move |_, window, cx| {
                        name_app.update(cx, |app, cx| app.copy_chat_username(&copy_name, cx));
                        window.remove_window();
                    })
                    .child("Copy username"),
            )
    }
}

/// The channel search dropdown. It is a regular GPUI view hosted by a small
/// non-activating window, because the main window cannot paint over the native
/// mpv video window.
struct ChannelSearchView {
    app: Entity<SpectateApp>,
    hits: Vec<ChannelHit>,
    selected: usize,
    /// The keyboard is in the list, so the selected row wears the focus mark.
    active: bool,
    busy: bool,
}

impl ChannelSearchView {
    fn sync(&mut self, hits: Vec<ChannelHit>, selected: usize, active: bool, busy: bool) -> bool {
        let changed = self.hits != hits
            || self.selected != selected
            || self.active != active
            || self.busy != busy;
        self.hits = hits;
        self.selected = selected;
        self.active = active;
        self.busy = busy;
        changed
    }
}

impl Render for ChannelSearchView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let panel_height = channel_search_popup_height(self.hits.len());
        let mut panel = div()
            .w_full()
            .h(px(panel_height))
            .p(px(SEARCH_POPUP_PADDING))
            .flex()
            .flex_col()
            .gap(px(SEARCH_POPUP_GAP))
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER));

        if self.hits.is_empty() {
            return panel.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(SEARCH_ROW_HEIGHT))
                    .px(px(10.0))
                    .rounded(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(MUTED))
                    .child(if self.busy {
                        "Searching channels..."
                    } else {
                        "No channels found. Check the spelling."
                    }),
            );
        }

        for (index, hit) in self.hits.iter().enumerate() {
            let selected = index == self.selected;
            let marked = selected && self.active;
            let app = self.app.clone();
            let login = hit.login.clone();
            let enabled = !self.busy;
            let detail = [hit.game.clone(), hit.viewers.map(format_viewers)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            let mut identity = div().min_w(px(0.0)).flex_1().flex().flex_col().child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT))
                    .child(hit.display_name.clone()),
            );
            if hit.display_name != hit.login {
                identity = identity.child(
                    div()
                        .truncate()
                        .text_size(px(9.5))
                        .text_color(rgb(MUTED))
                        .child(format!("@{}", hit.login)),
                );
            }
            let mut row = div()
                .id(SharedString::from(format!("channel-search-{index}")))
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(SEARCH_ROW_HEIGHT))
                .px(px(10.0))
                .rounded(px(4.0))
                .bg(if selected { rgb(RAISED) } else { rgb(PANEL) })
                .hover(|style| style.bg(rgb(HOVER)))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    if !enabled {
                        return;
                    }
                    app.update(cx, |app, cx| app.watch_channel(login.clone(), cx));
                    window.remove_window();
                })
                .child(
                    div()
                        .flex_none()
                        .size(px(6.0))
                        .rounded_full()
                        .bg(if hit.live { rgb(LIVE_TEXT) } else { rgb(DIM) }),
                )
                .child(identity);
            if !detail.is_empty() {
                row = row.child(
                    div()
                        .flex_none()
                        .max_w(px(150.0))
                        .truncate()
                        .text_size(px(9.5))
                        .text_color(rgb(MUTED))
                        .child(detail),
                );
            }
            // The same mark the followed list puts on its keyboard row. The
            // pointer still only changes the row's background on hover.
            if marked {
                row = row.border_1().border_color(rgb(ACCENT_RING));
            }
            panel = panel.child(row);
        }
        panel
    }
}

struct ScrubHover {
    time: f64,
    tile: StoryboardTile,
    image_key: String,
    muted: Option<(f64, f64)>,
}

struct ScrubPreviewView {
    image: Option<Arc<RenderImage>>,
    sprite_width: f32,
    sprite_height: f32,
    tile: StoryboardTile,
    time: f64,
    /// The muted range covering the hovered time, when Twitch muted it.
    muted: Option<(f64, f64)>,
}

impl Render for ScrubPreviewView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut frame = div()
            .w(px(SCRUB_PREVIEW_WIDTH))
            .h(px(SCRUB_PREVIEW_IMAGE_HEIGHT))
            .relative()
            .overflow_hidden()
            .bg(rgb(0x000000));

        if let Some(image) = self.image.clone() {
            frame = frame.child(
                img(ImageSource::Render(image))
                    .absolute()
                    .left(px(-self.tile.x))
                    .top(px(-self.tile.y))
                    .w(px(self.sprite_width))
                    .h(px(self.sprite_height)),
            );
        } else {
            frame = frame.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .text_color(rgb(MUTED))
                    .child("Loading preview"),
            );
        }

        div()
            .w(px(SCRUB_PREVIEW_WIDTH))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(6.0))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(frame)
            .child(
                div()
                    .h(px(SCRUB_PREVIEW_LABEL_HEIGHT))
                    .px(px(8.0))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.0))
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(SharedString::from(format_duration(
                                self.time.max(0.0) as u64
                            )))
                            .child(if let Some((start, end)) = self.muted {
                                div().flex_none().text_color(rgb(ACCENT_ON_DARK)).child(
                                    SharedString::from(format!(
                                        "Muted {} to {}",
                                        format_duration(start.max(0.0) as u64),
                                        format_duration(end.max(0.0) as u64)
                                    )),
                                )
                            } else {
                                div()
                            }),
                    ),
            )
    }
}

impl Render for FollowCardView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        follow_card(&self.channel, self.preview.clone())
    }
}

/// One card in the live toast stack. The text is copied out of the followed
/// list so the window paints without reaching back into the app for it.
#[derive(Clone, PartialEq)]
struct ToastCard {
    login: String,
    name: String,
    game: Option<String>,
}

/// The stack of cards for followed channels that just went live. It is its own
/// non-activating window, like the hover card, because the video window sits
/// over the client area and nothing painted in the shell would show there.
struct LiveToastView {
    cards: Vec<ToastCard>,
    app: Entity<SpectateApp>,
}

impl LiveToastView {
    /// Replace the cards. False when they are the same, so a sync that only
    /// raised the window paints nothing.
    fn sync(&mut self, cards: Vec<ToastCard>) -> bool {
        if self.cards == cards {
            return false;
        }
        self.cards = cards;
        true
    }
}

impl Render for LiveToastView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .flex()
            .flex_col()
            .justify_end()
            .gap(px(TOAST_GAP))
            .children(
                self.cards
                    .iter()
                    .map(|card| live_toast_card(card, &self.app)),
            )
    }
}

/// A card names the channel, shows its game when the followed data has one,
/// and carries the one watch action. A press anywhere on it watches too.
fn live_toast_card(card: &ToastCard, app: &Entity<SpectateApp>) -> impl IntoElement {
    let body_app = app.clone();
    let body_login = card.login.clone();
    let watch_app = app.clone();
    let watch_login = card.login.clone();
    let close_app = app.clone();
    let close_login = card.login.clone();
    let hover_app = app.clone();
    let hover_login = card.login.clone();

    let game = card.game.clone().unwrap_or_else(|| "Live now".to_string());

    div()
        .id(ElementId::Name(format!("toast-{}", card.login).into()))
        .relative()
        .flex_none()
        .w(px(TOAST_WIDTH))
        .h(px(TOAST_HEIGHT))
        .px(px(10.0))
        .py(px(8.0))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(2.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(RAISED))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(HOVER)))
        .on_hover(move |hovered, _, cx| {
            let hovered = *hovered;
            hover_app.update(cx, |app, _| app.hover_live_toast(&hover_login, hovered));
        })
        .on_click(move |_, _, cx| {
            let login = body_login.clone();
            body_app.update(cx, |app, cx| app.watch_live_toast(&login, cx));
        })
        .child(
            div()
                .pr(px(20.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(pill("LIVE", LIVE))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .child(SharedString::from(card.name.clone())),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(10.0))
                        .text_color(rgb(MUTED))
                        .child(SharedString::from(game)),
                )
                .child(
                    div()
                        .id(ElementId::Name(
                            format!("toast-watch-{}", card.login).into(),
                        ))
                        .flex_none()
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(rgb(ACCENT))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            let login = watch_login.clone();
                            watch_app.update(cx, |app, cx| app.watch_live_toast(&login, cx));
                        })
                        .child("Watch"),
                ),
        )
        .child(
            div()
                .id(ElementId::Name(
                    format!("toast-close-{}", card.login).into(),
                ))
                .absolute()
                .top(px(4.0))
                .right(px(6.0))
                .px(px(3.0))
                .text_size(px(12.0))
                .text_color(rgb(DIM))
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(TEXT)))
                .on_click(move |_, _, cx| {
                    let login = close_login.clone();
                    close_app.update(cx, |app, cx| app.dismiss_live_toast(&login, cx));
                })
                .child("×"),
        )
}

impl SpectateApp {
    fn new(
        settings: Settings,
        settings_path: PathBuf,
        placement: PlacementMode,
        window: &mut Window,
        cx: &mut Context<Self>,
        launch: crate::cli::Launch,
    ) -> Self {
        let crate::cli::Launch {
            channel: launch_channel,
            window_size,
            stats,
        } = launch;
        let channel_input = settings.channel.clone();
        // The channel bar names the channel, so an idle status would only
        // repeat it. Actions and errors fill this in.
        let status = SharedString::default();
        let brand_mark = brand_image(BRAND_MARK_PNG, BRAND_MARK_HEIGHT)
            .inspect_err(|err| tracing::warn!(error = %err, "could not decode the brand mark"))
            .ok();
        let brand_wordmark = brand_image(BRAND_WORDMARK_PNG, BRAND_WORDMARK_HEIGHT)
            .inspect_err(|err| tracing::warn!(error = %err, "could not decode the brand name"))
            .ok();

        let hwnd = win32::window_handle(window);
        if let Some(hwnd) = hwnd {
            win32::install_move_timer_guard(hwnd);
        } else {
            tracing::warn!("GPUI window has no Win32 handle");
        }
        let window_bounds = window.bounds();
        let chat_visible_at_start = shell_layout(
            f32::from(window_bounds.size.width),
            f32::from(window_bounds.size.height),
            false,
        )
        .chat_visible;

        let mpv_path = mpv_path();
        tracing::debug!(path = %mpv_path.display(), "mpv executable");

        let volume = settings.sane_volume();
        let muted = settings.muted || volume == 0.0;
        let last_volume = if volume > 0.0 { volume } else { 100.0 };
        let sidebar_collapsed = settings.sidebar_collapsed;
        let chat_density = ChatDensity::new(settings.chat_density);
        let time_display = TimeDisplay::from_remaining(settings.time_remaining);

        let mut app = Self {
            settings,
            settings_path,
            channel_caret: channel_input.chars().count(),
            channel_anchor: None,
            channel_drag: None,
            channel_error: None,
            channel_input,
            status,
            status_is_error: false,
            failure: None,
            resolve_generation: 0,
            focus_handle: cx.focus_handle(),
            screen_focus: cx.focus_handle(),
            player_focus: player_bar_keys::ALL
                .iter()
                .map(|control| (*control, cx.focus_handle()))
                .collect(),
            shell_focus: ShellControl::ALL
                .iter()
                .map(|control| (*control, cx.focus_handle()))
                .collect(),
            quality_toggle_focus: cx.focus_handle(),
            quality_focus: Vec::new(),
            quality_cursor: 0,
            login_focus: LoginControl::ALL
                .iter()
                .map(|control| (*control, cx.focus_handle()))
                .collect(),
            token_focus: cx.focus_handle(),
            confirm_focus: (0..2).map(|_| cx.focus_handle()).collect(),
            shortcuts_open: false,
            shortcuts_focus: cx.focus_handle(),
            switcher_open: false,
            switcher_query: String::new(),
            switcher_rows: Vec::new(),
            switcher_highlight: 0,
            switcher_focus: cx.focus_handle(),
            focus_return: FocusStop::Field,
            confirm_held: false,
            login_held: false,
            bounds_subscription: None,
            mpv: None,
            playback_generation: 0,
            playback_cancel: None,
            mpv_path,
            hwnd,
            video_hwnd: None,
            video_fitted: false,
            video_fit: None,
            video_ready: false,
            video_started: false,
            video_visible: false,
            loading: false,
            loading_since: None,
            loaded_at: None,
            recovering: false,
            recover_at: None,
            reload_window: None,
            live_end_retries: 0,
            recovery_backoff: RecoveryBackoff::default(),
            recovery_attempt: 0,
            recovery_delay: Duration::ZERO,
            recovery_resume_pending: false,
            wake: wake::Watch::new(),
            wake_retry: false,
            playing_channel: None,
            fps_log_pending: false,
            stream_info: None,
            stream_info_error: None,
            stream_info_generation: 0,
            metadata_cancel: None,
            resolve_cancel: None,
            seven_tv_cancel: None,
            ad_cancel: None,
            vods_cancel: None,
            vod_info_cancel: None,
            session: None,
            proxy: None,
            proxy_shown: None,
            proxy_seekable: false,
            proxy_window_seconds: 0.0,
            live_behind: None,
            adaptive: adaptive::AdaptiveQuality::default(),
            adaptive_clock: Instant::now(),
            adaptive_note: None,
            quality_pinned: false,
            quality_ceiling: None,
            #[cfg(debug_assertions)]
            proxy_fault: None,
            last_volume,
            muted,
            muted_badge: false,
            vod_speed: 1.0,
            time_display,
            chat_density,
            settings_slider_drag: None,
            settings_reset_press: ResetPress::default(),
            fullscreen: false,
            fullscreen_chat: false,
            fill_window: false,
            fill_amount: 0.0,
            fill_anim: None,
            controls_visible: true,
            controls_amount: 1.0,
            controls_anim: None,
            seek_preview: None,
            pending_seek: None,
            last_vod_save: Instant::now(),
            muted_skip_at: None,
            last_mouse_move: Instant::now(),
            window_drag: None,
            pending_drag: None,
            move_requested_at: None,
            sleep_timer: sleep_timer::SleepTimer::default(),
            sleep_label: None,
            quality_open: false,
            quality_amount: 0.0,
            quality_anim: None,
            stats_open: stats,
            settings_open: false,
            settings_section: SettingsSection::Account,
            settings_amount: 0.0,
            settings_anim: None,
            settings_focus: 0,
            settings_nav_focus: SettingsSection::ALL
                .iter()
                .map(|_| cx.focus_handle())
                .collect(),
            settings_body_focus: (0..7).map(|_| cx.focus_handle()).collect(),
            settings_close_focus: cx.focus_handle(),
            local_utc_offset: win32::local_utc_offset_seconds(),
            settings_scroll: ScrollHandle::new(),
            chat: None,
            chat_channel: None,
            chat_retry_at: None,
            chat_dropped: 0,
            chat_status: SharedString::from("Chat offline"),
            chat_modes: RoomModes::default(),
            chat_slow_at: None,
            chat_wait_seconds: 0,
            chat_composer: Composer::default(),
            chat_focus: cx.focus_handle(),
            chat_composer_scroll: ScrollHandle::new(),
            volume_focus: cx.focus_handle(),
            chat_focused: None,
            chat_menu: false,
            chat_menu_window: None,
            chat_status_flash: None,
            chat_highlight: LocalHighlight::default(),
            chat_budget: SendBudget::new(20, Duration::from_secs(30)),
            chat_pending: VecDeque::new(),
            chat_rows: VecDeque::new(),
            chat_history: ChatHistory::new(),
            chat_fragments: HashMap::new(),
            chat_image_refs: HashMap::new(),
            chat_frame_timings: HashMap::new(),
            author_colors: AuthorColors::default(),
            chat_sequence: 0,
            chat_list: ListState::new(0, ListAlignment::Bottom, px(CHAT_OVERDRAW)),
            chat_follow: true,
            chat_unread: 0,
            chat_epoch: Instant::now(),
            emote_frame_due: Cell::new(None),
            chat_images_dirty: false,
            emote_hover: None,
            emote_card: None,
            emote_owners: HashMap::new(),
            emote_card_fallbacks: HashMap::new(),
            vod_channel_id: None,
            vod_replay: None,
            replay_client: Arc::new(ChatReplay::new()),
            chat_collapsed: false,
            chat_open: chat_visible_at_start,
            chat_amount: if chat_visible_at_start { 1.0 } else { 0.0 },
            chat_anim: None,
            vods_open: false,
            vods: Vec::new(),
            vods_loading: false,
            vods_error: None,
            vods_channel: String::new(),
            vods_generation: 0,
            vods_list: ListState::new(0, ListAlignment::Top, px(VOD_ROW_OVERDRAW)),
            vods_history: false,
            vods_amount: 0.0,
            vods_anim: None,
            follow_menu: false,
            follow_menu_window: None,
            follow_menu_login: None,
            follow_menu_entry: None,
            boot_at: Instant::now(),
            boot_ready_at: None,
            boot_avatar_keys: Vec::new(),
            vod_menu: None,
            current_vod: None,
            vod_resume_prompt: None,
            vod_start_over: None,
            vod_sequence: Vec::new(),
            vod_sequence_channel: String::new(),
            vod_sequence_generation: 0,
            chat_room_id: None,
            seven_tv_channel_id: None,
            seven_tv_retry_at: None,
            ffz_channel: EmoteSet::default(),
            bttv_channel: EmoteSet::default(),
            seven_tv_channel: EmoteSet::default(),
            seven_tv_global: EmoteSet::default(),
            seven_tv_generation: 0,
            seven_tv_events: None,
            channel_search: Vec::new(),
            channel_search_highlight: channel_search_keys::Highlight::default(),
            channel_search_generation: 0,
            channel_search_open: false,
            channel_search_busy: false,
            channel_search_cancel: None,
            channel_search_window: None,
            window_title: None,
            images: ImageCache::new_with_budget(
                IMAGE_CACHE_LIMIT,
                IMAGE_CACHE_BYTES,
                IMAGE_RETRY_AFTER,
            ),
            image_loads: crate::image_cache::DecodeSlots::new(IMAGE_LOADS),
            image_requests: RefCell::new(VecDeque::new()),
            deferred_images: VecDeque::new(),
            brand_mark,
            brand_wordmark,
            dropped_images: Vec::new(),
            auth: None,
            auth_generation: 0,
            auth_file: Arc::new(AuthFile::new()),
            login_reason: None,
            login_open: false,
            login_method: LoginMethod::Pairing,
            device_login: None,
            login_generation: 0,
            token_input: String::new(),
            token_consent: TokenConsent::default(),
            client_id_input: String::new(),
            login_busy: false,
            login_error: false,
            login_status: SharedString::from("Get a pairing code, then approve it on Twitch."),
            confirm: None,
            followed: Vec::new(),
            followed_loading: false,
            followed_error: None,
            followed_generation: 0,
            live_logins: None,
            follow_scroll: UniformListScrollHandle::new(),
            follow_scroll_at: None,
            follow_cursor: None,
            follow_focus: cx.focus_handle(),
            sidebar_collapsed,
            sidebar_forced_open: false,
            sidebar_anim: None,
            chat_forced_open: false,
            channel_profile: None,
            follow_hover: None,
            follow_card: None,
            toasts: Toasts::default(),
            #[cfg(debug_assertions)]
            fake_input_done: false,
            toast_window: None,
            toast_window_count: 0,
            toast_suppressed: false,
            toast_clock_running: false,
            toast_clock_generation: 0,
            toast_sync_generation: 0,
            storyboard: None,
            scrub_hover: None,
            scrub_preview: None,
            scrub_hwnd: None,
            scrub_intent_at: None,
            scrub_intent_generation: 0,
            window_bounds,
            window_outer: window.window_bounds(),
            settings_dirty: false,
            settings_dirty_at: Instant::now(),
            settings_saving: false,
            settings_save_lock: Arc::new(Mutex::new(())),
            settings_epoch: Arc::new(AtomicU64::new(0)),
            settings_closing: Arc::new(AtomicBool::new(false)),
            launch_channel,
            window_size_pinned: window_size.is_some(),
            update_checking: false,
            update_notice: SharedString::default(),
            update_notice_error: false,
            diagnostics_notice: SharedString::default(),
            update: UpdateState::Hidden,
        };

        app.restore_auth(cx);
        app.start_follow_refresh(cx);
        app.start_update_check(cx, false);

        app.bounds_subscription =
            Some(cx.observe_window_bounds(window, move |this, window, cx| {
                // Activation changes call this observer too, with the same
                // bounds, so only a real move or resize makes a menu stale.
                let moved = this.window_bounds != window.bounds();
                // The forced placement is a development aid, so its size must never
                // become the saved release size.
                this.window_bounds = window.bounds();
                this.window_outer = window.window_bounds();
                this.video_fit = None;
                // A width change that crosses the chat breakpoint should not
                // leave the old column painted in the new window for a frame.
                // Button toggles still animate; a resize takes the new state.
                let chat_visible = this.chat_visible_for(f32::from(this.window_bounds.size.width));
                if chat_visible != this.chat_open {
                    this.chat_open = chat_visible;
                    this.chat_amount = if chat_visible { 1.0 } else { 0.0 };
                    this.chat_anim = None;
                }
                // A menu anchored to a screen point is stale once the shell
                // moves, so it closes with the bounds change.
                if moved
                    && this.follow_menu
                    && let Some(handle) = this.follow_menu_window.take()
                {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                    this.follow_menu = false;
                }
                if moved
                    && this.chat_menu
                    && let Some(handle) = this.chat_menu_window.take()
                {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                    this.chat_menu = false;
                }
                if moved && this.channel_search_open {
                    this.close_channel_search(cx);
                }
                if placement == PlacementMode::Saved {
                    this.record_window(window);
                }
                this.fit_video();
            }));

        // Keeps mpv events, chat events, and the video-window fit off the render path.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this
                    .update(cx, |this, cx| this.poll_background(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // The uptime label changes once a minute, so a wall-clock tick paints
        // only when it changes instead of rebuilding the shell every frame.
        cx.spawn(async move |this, cx| {
            let mut shown: Option<String> = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let label = this
                    .update(cx, |this, _| this.stream_uptime_label())
                    .ok()
                    .flatten();
                if label == shown {
                    continue;
                }
                shown = label;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();

        app.open_remembered_channel(cx);

        let bounds = window.bounds();
        tracing::info!(
            x = f32::from(bounds.origin.x),
            y = f32::from(bounds.origin.y),
            width = f32::from(bounds.size.width),
            height = f32::from(bounds.size.height),
            "window bounds"
        );

        #[cfg(all(windows, debug_assertions))]
        if let Some(hwnd) = app.hwnd {
            win32::place_console_window(hwnd);
        }

        app.focus_handle.focus(window);
        app
    }

    /// Save where the window is and how big it is. A maximized window saves the
    /// rectangle it returns to, so unmaximizing keeps the size it had. The
    /// rewrite only queues when something changed: a drag or a resize marks the
    /// settings once per settled move, not once per pixel.
    fn record_window(&mut self, window: &Window) {
        if self.window_size_pinned {
            return;
        }
        let Some(saved) = placement::geometry(window.window_bounds()) else {
            return;
        };

        if !placement::saves_geometry(self.settings.window, saved) {
            return;
        }

        self.settings.window = Some(saved);
        self.persist_settings("window size");
    }

    fn persist_settings(&mut self, what: &str) {
        mark_settings_dirty(&mut self.settings_dirty, &mut self.settings_dirty_at);
        tracing::trace!(what, "settings change queued");
    }

    fn flush_settings_if_idle(&mut self, cx: &mut Context<Self>) {
        if !settings_save_due(
            self.settings_dirty,
            self.settings_saving,
            self.settings_dirty_at.elapsed(),
            SETTINGS_SAVE_DELAY,
        ) {
            return;
        }

        self.settings_dirty = false;
        self.settings_saving = true;
        let settings = self.settings.clone();
        let path = self.settings_path.clone();
        let epoch = self.settings_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let lock = Arc::clone(&self.settings_save_lock);
        let latest = Arc::clone(&self.settings_epoch);
        let closing = Arc::clone(&self.settings_closing);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    // A newer snapshot, or a shutdown save, has already won.
                    if closing.load(Ordering::Acquire) || latest.load(Ordering::Acquire) != epoch {
                        return Ok(());
                    }
                    spectate_store::save(&path, &settings)
                })
                .await;
            this.update(cx, |this, _| {
                this.settings_saving = false;
                if let Err(err) = result {
                    this.settings_dirty = true;
                    this.settings_dirty_at = Instant::now();
                    tracing::warn!(error = %err, "could not save settings");
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks GitHub for a newer release. The launch check says nothing when the
    /// build is current; a manual check reports its result beside the button.
    fn start_update_check(&mut self, cx: &mut Context<Self>, manual: bool) {
        if self.update_checking || matches!(self.update, UpdateState::Downloading(_)) {
            return;
        }
        self.update_checking = true;
        if manual {
            self.update_notice = SharedString::from("Checking...");
            self.update_notice_error = false;
            cx.notify();
        }

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { update::check() })
                .await;
            this.update(cx, |this, cx| {
                this.update_checking = false;
                match result {
                    Ok(Some(info)) => {
                        tracing::info!(version = %info.version, "update available");
                        this.update = UpdateState::Available(info);
                        if manual {
                            this.update_notice = SharedString::from("Update available");
                            this.update_notice_error = false;
                        }
                    }
                    Ok(None) => {
                        tracing::debug!("no update available");
                        if manual {
                            this.update_notice = SharedString::from("Up to date");
                            this.update_notice_error = false;
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "update check failed");
                        if manual {
                            this.update_notice =
                                SharedString::from("Update check failed. Click to retry.");
                            this.update_notice_error = true;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        self.start_update_check(cx, true);
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let info = match &self.update {
            UpdateState::Available(info) | UpdateState::Failed(info) => info.clone(),
            UpdateState::Downloading(_) | UpdateState::Hidden => return,
        };
        self.update = UpdateState::Downloading(info.clone());
        self.status = SharedString::from(format!("Downloading Spectate {}...", info.version));
        self.status_is_error = false;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let download_info = info.clone();
            let result = cx
                .background_executor()
                .spawn(async move { update::download(&download_info) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(path) => {
                    // The installer replaces mpv.exe, and it starts while this
                    // process is still exiting, so the player has to be gone
                    // before the launch. Retiring it to the background pool can
                    // leave it holding the file, so kill it here and wait for
                    // the kill to finish. The playhead is read first, because
                    // only the live player knows it.
                    this.save_vod_position();
                    if let Some(mpv) = this.mpv.take() {
                        drop(mpv);
                    }
                    this.stop_playback(cx);
                    this.stop_chat(cx);
                    this.fit_video();
                    match update::launch(&path) {
                        Ok(()) => {
                            tracing::info!("update installer started");
                            cx.quit();
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "could not start the update installer");
                            this.update = UpdateState::Failed(info);
                            this.status = SharedString::from(
                                "Could not start the update installer. Try the update again.",
                            );
                            this.status_is_error = true;
                            cx.notify();
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!(error = %err, "update download failed");
                    this.update = UpdateState::Failed(info);
                    this.status = SharedString::from(
                        "Could not download the update. Check your connection and try again.",
                    );
                    this.status_is_error = true;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn shell_layout(&self, width: f32, height: f32) -> crate::layout::ShellLayout {
        shell_layout(width, height, self.auth.is_some())
    }

    fn sidebar_target_width_for(&self, width: f32) -> f32 {
        if self.sidebar_forced_open {
            SIDEBAR_WIDTH
        } else if self.sidebar_collapsed {
            if self.auth.is_some() {
                SIDEBAR_COLLAPSED_WIDTH
            } else {
                0.0
            }
        } else {
            self.shell_layout(width, f32::from(self.window_bounds.size.height))
                .sidebar_width
        }
    }

    /// The animated width, used by the shell, the video fit, and the card
    /// anchor so they move together during a toggle.
    fn sidebar_width_for(&self, width: f32) -> f32 {
        let Some((started, from, to)) = self.sidebar_anim else {
            return self.sidebar_target_width_for(width);
        };
        slide_amount(started, from, to, SIDEBAR_ANIMATION).0
    }

    fn sidebar_width(&self) -> f32 {
        self.sidebar_width_for(f32::from(self.window_bounds.size.width))
    }

    fn chat_width_for(&self, width: f32) -> f32 {
        chat_column_width(
            &self.settings,
            self.shell_layout(width, f32::from(self.window_bounds.size.height))
                .chat_width,
        )
    }

    /// Live always has chat; a VOD only when replay is on, and never while the
    /// archive list owns the column.
    fn chat_available(&self) -> bool {
        chat_available_for(
            self.vods_open,
            self.current_vod.is_some(),
            self.settings.vod_chat,
        )
    }

    /// Fullscreen only reserves a right column for chat, never for the archive
    /// list that was open before entering it.
    fn fullscreen_chat_column(&self) -> bool {
        fullscreen_chat_column(self.fullscreen, self.vods_open, self.vods_anim.is_some())
    }

    fn chat_visible_for(&self, width: f32) -> bool {
        if !self.chat_available() {
            return false;
        }
        let normal = if self.chat_forced_open {
            true
        } else {
            !self.chat_collapsed
                && self
                    .shell_layout(width, f32::from(self.window_bounds.size.height))
                    .chat_visible
        };
        chat_visible_in(self.fullscreen, self.fullscreen_chat, normal)
    }

    fn right_panel_width_for(&self, width: f32) -> f32 {
        if self.fullscreen {
            if !self.fullscreen_chat_column() {
                return 0.0;
            }
            return self.chat_width_for(width) * self.chat_amount.clamp(0.0, 1.0);
        }
        if self.vods_open || self.vods_anim.is_some() {
            self.chat_width_for(width) * self.vods_amount.clamp(0.0, 1.0)
        } else if self.chat_visible_for(width) || self.chat_amount > 0.001 {
            self.chat_width_for(width) * self.chat_amount.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn channel_bar_height_for(&self, height: f32) -> f32 {
        let base = self
            .shell_layout(f32::from(self.window_bounds.size.width), height)
            .channel_bar_height;
        base + self.quality_drawer_height()
    }

    fn quality_drawer_target_height(&self) -> f32 {
        let Some(session) = self.session.as_ref() else {
            return 0.0;
        };
        if session.web_session {
            QUALITY_DRAWER_HEIGHT
        } else {
            QUALITY_DRAWER_HEIGHT + QUALITY_HINT_HEIGHT
        }
    }

    fn quality_drawer_height(&self) -> f32 {
        self.quality_drawer_target_height() * self.quality_amount.clamp(0.0, 1.0)
    }

    fn close_quality_now(&mut self) {
        self.quality_open = false;
        self.quality_amount = 0.0;
        self.quality_anim = None;
    }

    fn set_quality_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.quality_open == open {
            return;
        }
        self.quality_open = open;
        if self.session.is_none() {
            self.close_quality_now();
            cx.notify();
            return;
        }

        let target = if open { 1.0 } else { 0.0 };
        if (self.quality_amount - target).abs() < 0.001 {
            self.quality_amount = target;
            self.quality_anim = None;
        } else {
            self.quality_anim = Some((Instant::now(), self.quality_amount));
        }
        cx.notify();
    }

    /// The row exists only to hold channel tags, so it takes no space when the
    /// channel has none.
    fn tags_height_for(&self, height: f32) -> f32 {
        let has_tags = self
            .channel_profile
            .as_ref()
            .is_some_and(|profile| !profile.tags.is_empty());
        if has_tags {
            self.shell_layout(f32::from(self.window_bounds.size.width), height)
                .tags_height
        } else {
            0.0
        }
    }

    fn sidebar_is_rail(&self, width: f32) -> bool {
        self.auth.is_some() && self.sidebar_target_width_for(width) <= SIDEBAR_COLLAPSED_WIDTH + 0.5
    }

    /// Keep the expanded layout while a collapse is running: the outer clip
    /// shrinks it. Rebuilding the list at every intermediate width makes the
    /// first transition hitch and the text wobble. The rail appears settled.
    fn sidebar_layout_is_rail(&self, width: f32) -> bool {
        should_lay_out_rail(self.sidebar_is_rail(width), self.sidebar_anim.is_some())
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let width = f32::from(self.window_bounds.size.width);
        let from = self.sidebar_width();
        if self.sidebar_target_width_for(width) > SIDEBAR_COLLAPSED_WIDTH + 0.5 {
            self.sidebar_forced_open = false;
            self.sidebar_collapsed = true;
        } else {
            self.sidebar_forced_open = true;
            self.sidebar_collapsed = false;
        }
        let target = self.sidebar_target_width_for(width);
        self.sidebar_anim = if (target - from).abs() > 0.5 {
            Some((Instant::now(), from, target))
        } else {
            None
        };
        self.follow_hover = None;
        self.close_follow_card(cx);
        self.settings.sidebar_collapsed = self.sidebar_collapsed;
        self.persist_settings("sidebar");
        self.fit_video();
        cx.notify();
    }

    fn toggle_chat(&mut self, cx: &mut Context<Self>) {
        let width = f32::from(self.window_bounds.size.width);
        if self.chat_visible_for(width) {
            self.chat_forced_open = false;
            self.chat_collapsed = true;
        } else {
            self.chat_forced_open = true;
            self.chat_collapsed = false;
        }
        self.reset_chat_follow();
        self.trim_chat(cx);
        self.scroll_chat_to_bottom();
        cx.notify();
    }

    /// The Stats panel opens on the same settings sheet rules as Quality. The
    /// proxy's longest wait resets here, so the number covers this look.
    fn toggle_stats(&mut self, cx: &mut Context<Self>) {
        self.stats_open = !self.stats_open;
        if self.stats_open {
            self.set_quality_open(false, cx);
            if let Some(proxy) = self.proxy.as_ref() {
                proxy.reset_longest_wait();
            }
        }
        cx.notify();
    }

    fn toggle_fullscreen_chat(&mut self, cx: &mut Context<Self>) {
        if !self.fullscreen {
            return;
        }
        self.fullscreen_chat = !self.fullscreen_chat;
        self.reset_chat_follow();
        self.trim_chat(cx);
        if self.fullscreen_chat {
            self.scroll_chat_to_bottom();
        }
        self.fit_video();
        cx.notify();
    }

    fn toggle_vod_chat(&mut self, cx: &mut Context<Self>) {
        self.settings.vod_chat = !self.settings.vod_chat;
        self.persist_settings("VOD chat replay");
        if self.settings.vod_chat {
            self.chat_forced_open = false;
            self.chat_collapsed = false;
            self.start_vod_replay(cx);
        } else {
            self.stop_vod_replay();
            self.stop_chat(cx);
        }
        self.fit_video();
        cx.notify();
    }

    fn restore_auth(&mut self, cx: &mut Context<Self>) {
        // The token file is DPAPI-sealed, so reading it decrypts on whichever
        // thread calls in. Keep that off the first frame.
        cx.spawn(async move |this, cx| {
            let stored = cx
                .background_executor()
                .spawn(async move { StoredAuth::load() })
                .await;
            this.update(cx, |this, cx| {
                let Some(stored) = stored else {
                    this.load_remembered_avatar(cx);
                    if this.settings.last_identity.is_some() {
                        this.login_reason = Some(LoginReason::MissingToken);
                    }
                    this.finish_boot(cx);
                    return;
                };

                let auth = AuthState::from_stored(stored);
                tracing::info!(login = %auth.login, "restoring the saved Twitch login");
                let refresh = auth.refresh_token.clone().map(|refresh_token| AuthRefresh {
                    refresh_token,
                    client_id: auth.client_id.clone(),
                });
                this.auth = Some(auth.clone());
                this.authenticate(auth.token, refresh, false, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Queue images the cache dropped for the next paint, where the current
    /// window is available to release its atlas tile too.
    fn release_images(&mut self, images: impl IntoIterator<Item = Arc<RenderImage>>) {
        self.dropped_images.extend(images);
    }

    /// Draw the remembered account's avatar on a signed-out boot. The bytes
    /// were written at login, so this reads the config folder and never asks
    /// Twitch for an image the viewer is no longer signed in to.
    fn load_remembered_avatar(&mut self, cx: &mut Context<Self>) {
        let Some(identity) = self.settings.last_identity.as_ref() else {
            return;
        };
        if identity.avatar_url.is_empty() {
            return;
        }
        let key = avatar_key(&identity.avatar_url);
        if self.images.peek(&key).is_some() {
            return;
        }
        // The file read and the decode are not shell work, and the signed-out
        // row can show the letter fallback until they finish.
        cx.spawn(async move |this, cx| {
            let decoded = cx
                .background_executor()
                .spawn(async move {
                    let bytes = crate::last_avatar::load()?;
                    match crate::image_decode::decode_image_with_dimension(
                        &bytes,
                        crate::image_decode::MAX_DIMENSION,
                    ) {
                        Ok(decoded) => Some(decoded),
                        Err(err) => {
                            tracing::debug!(error = %err, "the remembered avatar could not be decoded");
                            None
                        }
                    }
                })
                .await;
            let Some(decoded) = decoded else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.images.begin_load(key.clone()) {
                    let removed = this
                        .images
                        .finish_load_weighted(key, decoded.image, decoded.bytes);
                    this.release_images(removed);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Keep the avatar of a fresh login for the signed-out account row. One
    /// request per avatar change; later boots read the file instead.
    fn save_identity_avatar(&mut self, url: String, cx: &mut Context<Self>) {
        if url.is_empty() {
            return;
        }
        // The old file belongs to the previous account. A failed download must
        // leave the letter fallback rather than a stale face under the new name.
        crate::last_avatar::clear();
        // The download and the file write both stay off the shell.
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = spectate_chat::download_limited(
                        &small_avatar_url(&url),
                        crate::image_decode::MAX_INPUT_BYTES,
                    )
                    .map_err(|err| err.to_string())?;
                    crate::last_avatar::save(&bytes).map_err(|err| err.to_string())
                })
                .await;
            if let Err(err) = result {
                tracing::debug!(error = %err, "could not keep the remembered avatar");
            }
        })
        .detach();
    }

    /// Drop the remembered account and its avatar. Sign-out keeps them; a
    /// different-account login and a failed sign-in call this instead.
    fn forget_identity(&mut self, cx: &mut Context<Self>) {
        let Some(identity) = self.settings.last_identity.take() else {
            return;
        };
        if self.auth.is_none() && !identity.avatar_url.is_empty() {
            let removed = self.images.remove(&avatar_key(&identity.avatar_url));
            self.release_images(removed);
        }
        self.login_reason = None;
        crate::last_avatar::clear();
        self.persist_settings("last account");
        cx.notify();
    }

    fn authenticate(
        &mut self,
        token: AccessToken,
        refresh: Option<AuthRefresh>,
        from_modal: bool,
        cx: &mut Context<Self>,
    ) {
        self.auth_generation += 1;
        let generation = self.auth_generation;
        let auth_file = Arc::clone(&self.auth_file);
        let auth_epoch = auth_file.epoch();
        self.login_busy = true;
        self.login_error = false;
        self.login_status = SharedString::from("Checking the token with Twitch...");
        self.followed_loading = true;
        // The identity that owns the saved file. A rotated token is persisted
        // under it before anything else can fail.
        let identity = self.auth.as_ref().map(AuthState::stored);

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = Client::new();
                    let mut token = token;
                    let mut refresh = refresh;
                    let validation = match client.validate_token(&token) {
                        Ok(validation) => validation,
                        Err(spectate_twitch::Error::Unauthorized) => {
                            let Some(saved) = refresh.take() else {
                                return Err(if from_modal {
                                    AuthFailure::TokenRefused
                                } else {
                                    AuthFailure::ExpiredNoRefresh
                                });
                            };
                            tracing::info!("refreshing the saved Twitch login");
                            let renewed = match client
                                .refresh_token(&saved.refresh_token, &saved.client_id)
                            {
                                Ok(renewed) => renewed,
                                Err(err) => {
                                    tracing::warn!(
                                        step = "token refresh",
                                        error = %err,
                                        "Twitch login step failed"
                                    );
                                    return Err(match crate::auth::classify_refresh_failure(&err) {
                                        crate::auth::RefreshFailure::Revoked => {
                                            AuthFailure::Revoked
                                        }
                                        crate::auth::RefreshFailure::Transient => {
                                            AuthFailure::Other(err)
                                        }
                                    });
                                }
                            };
                            token = renewed.access_token;
                            let next_refresh = renewed
                                .refresh_token
                                .or_else(|| Some(saved.refresh_token.clone()));
                            refresh = Some(AuthRefresh {
                                refresh_token: next_refresh
                                    .clone()
                                    .unwrap_or_else(|| saved.refresh_token.clone()),
                                client_id: saved.client_id.clone(),
                            });
                            // Twitch has already invalidated the old refresh
                            // token. Save the new pair before validation,
                            // profile, or follows can fail.
                            if !from_modal && let Some(mut stored) = identity.clone() {
                                stored.token = token.clone();
                                stored.refresh_token = next_refresh;
                                if let Err(err) = auth_file.save(&stored, auth_epoch) {
                                    tracing::warn!(
                                        error = %err,
                                        "could not save the renewed Twitch login"
                                    );
                                }
                            }
                            client.validate_token(&token).map_err(|err| {
                                tracing::warn!(
                                    step = "token recheck",
                                    error = %err,
                                    "Twitch login step failed"
                                );
                                AuthFailure::Other(err)
                            })?
                        }
                        Err(err) => {
                            tracing::warn!(step = "token check", error = %err, "Twitch login step failed");
                            return Err(AuthFailure::Other(err));
                        }
                    };
                    // One public profile query supplies the display name and
                    // avatar, the same path channel cards already use. The token
                    // itself was proved by validate, so login does not need a
                    // second Helix lookup for the viewer.
                    let viewer = client.channel_profile(&validation.login).map_err(|err| {
                        tracing::warn!(step = "viewer profile", error = %err, "Twitch login step failed");
                        AuthFailure::Other(err)
                    })?;
                    let follows = if spectate_twitch::has_follow_scope(&validation.scopes) {
                        client
                            .followed_channels(&Credentials {
                                token: token.clone(),
                                client_id: validation.client_id.clone(),
                                user_id: validation.user_id.clone(),
                            })
                            .map_err(|err| match err {
                                spectate_twitch::Error::Unauthorized => {
                                    "Twitch refused this login for followed channels. Sign in \
                                     again or use a pairing code."
                                        .to_string()
                                }
                                other => {
                                    tracing::warn!(error = %other, "could not load followed channels");
                                    "Could not load your followed channels. Spectate retries on its own."
                                        .to_string()
                                }
                            })
                    } else {
                        // The login itself succeeded. The sidebar's empty
                        // state explains the missing scope instead of a raw
                        // error string.
                        Ok(Vec::new())
                    };
                    let refresh_token = refresh.map(|refresh| refresh.refresh_token);

                    Ok::<_, AuthFailure>(AuthSuccess {
                        token,
                        refresh_token,
                        validation,
                        viewer,
                        follows,
                    })
                })
                .await;

            this.update(cx, |this, cx| {
                this.handle_auth(generation, result, from_modal, cx);
            })
            .ok();
        })
        .detach();
    }

    fn handle_auth(
        &mut self,
        generation: u64,
        result: AuthOutcome,
        from_modal: bool,
        cx: &mut Context<Self>,
    ) {
        if self.auth_generation != generation {
            return;
        }

        self.login_busy = false;
        self.followed_loading = false;

        match result {
            Ok(success) => {
                let AuthSuccess {
                    token,
                    refresh_token,
                    validation,
                    viewer,
                    follows,
                } = success;
                let can_follow = spectate_twitch::has_follow_scope(&validation.scopes);
                let can_chat = spectate_twitch::has_chat_scope(&validation.scopes);
                let (followed, follow_error) = match follows {
                    Ok(followed) => (followed, None),
                    Err(note) => (Vec::new(), Some(SharedString::from(note))),
                };
                let created_at = viewer.created_at.clone();
                let auth = AuthState {
                    token,
                    refresh_token,
                    client_id: validation.client_id,
                    user_id: validation.user_id,
                    login: viewer.login,
                    display_name: viewer.display_name,
                    avatar_url: viewer.avatar_url,
                    scopes: validation.scopes,
                    can_follow,
                    can_chat,
                };

                // Sealing the pair with DPAPI and writing the file are disk
                // work, and the login is already in memory.
                let stored = auth.stored();
                let auth_file = Arc::clone(&self.auth_file);
                let epoch = auth_file.next_epoch();
                cx.spawn(async move |_, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { auth_file.save(&stored, epoch) })
                        .await;
                    if let Err(err) = result {
                        tracing::warn!(error = %err, "could not save the Twitch login");
                    }
                })
                .detach();

                tracing::info!(
                    login = %auth.login,
                    followed = followed.len(),
                    live = followed.iter().filter(|channel| channel.live).count(),
                    previews = followed
                        .iter()
                        .filter(|channel| channel.thumbnail_url.is_some())
                        .count(),
                    "Twitch login ready"
                );

                let known = self.settings.last_identity.as_ref();
                let avatar_changed = known.is_none_or(|old| old.avatar_url != auth.avatar_url);
                // The same account coming back changes nothing, and a launch
                // that was told to open a channel or a size for this run must
                // leave the settings file exactly as it found it. Only a new
                // or different account queues a write here.
                let identity_changed = known.is_none_or(|old| {
                    old.login != auth.login
                        || old.display_name != auth.display_name
                        || old.avatar_url != auth.avatar_url
                });
                if identity_changed {
                    self.settings.last_identity = Some(LastIdentity {
                        login: auth.login.clone(),
                        display_name: auth.display_name.clone(),
                        avatar_url: auth.avatar_url.clone(),
                        created_at,
                    });
                    self.persist_settings("last account");
                }
                if avatar_changed {
                    self.save_identity_avatar(auth.avatar_url.clone(), cx);
                }

                self.followed_generation += 1;
                self.follow_hover = None;
                self.close_follow_card(cx);
                self.auth = Some(auth);
                self.followed = followed;
                self.sort_followed();
                // The login snapshot is the baseline, so a channel that was
                // already live at launch never flashes one refresh later.
                self.live_logins = Some(live_logins(&self.followed));
                self.followed_error = follow_error;
                self.login_reason = None;
                self.login_error = false;
                self.login_status = SharedString::from("Logged in.");
                self.queue_avatar_images(cx);
                self.chat_budget.reset();
                self.reconnect_chat(cx);

                if from_modal {
                    self.login_open = false;
                    self.token_input.clear();
                    self.restore_video();
                }
            }
            Err(failure) => {
                self.finish_boot(cx);
                self.follow_hover = None;
                self.close_follow_card(cx);
                tracing::warn!(error = %failure, "could not load the Twitch login");

                if from_modal {
                    // An expired pasted token or a transport error keeps the
                    // remembered account so the token tab can offer it again.
                    // Only a real rejection drops the identity.
                    let revoked = matches!(&failure, AuthFailure::Revoked);
                    if revoked && login_failure_forgets_identity(self.auth.is_some(), from_modal) {
                        self.forget_identity(cx);
                    }
                    if matches!(
                        &failure,
                        AuthFailure::ExpiredNoRefresh | AuthFailure::TokenRefused
                    ) {
                        self.login_method = LoginMethod::Token;
                    }
                    self.login_error = true;
                    self.login_status = SharedString::from(match &failure {
                        AuthFailure::Other(_) => {
                            "Could not sign in to Twitch. Check your connection and try again."
                                .to_string()
                        }
                        other => other.to_string(),
                    });
                } else {
                    match failure {
                        AuthFailure::Revoked => {
                            // A rejection proves the token we sent is dead, not
                            // that the file is: a saved rotated pair outranks it.
                            let tried = self
                                .auth
                                .as_ref()
                                .and_then(|auth| auth.refresh_token.clone());
                            self.auth = None;
                            self.followed.clear();
                            self.login_reason = Some(LoginReason::RefusedToken);
                            self.auth_file.clear_rejected(tried.as_ref());
                            self.followed_error =
                                Some(SharedString::from("Twitch session expired. Log in again."));
                            self.chat_budget.reset();
                            self.reconnect_chat(cx);
                        }
                        AuthFailure::ExpiredNoRefresh | AuthFailure::TokenRefused => {
                            // Keep the file and the remembered identity. The
                            // account row offers the token tab instead of a
                            // fresh pairing.
                            self.auth = None;
                            self.followed.clear();
                            self.login_reason = Some(LoginReason::ExpiredToken);
                            self.login_method = LoginMethod::Token;
                            self.followed_error = Some(SharedString::from(
                                "Twitch session expired. Paste a new session token.",
                            ));
                            self.chat_budget.reset();
                            self.reconnect_chat(cx);
                        }
                        AuthFailure::Other(_) => {
                            // A refresh can rotate the pair and save it, then
                            // fail on a later step. Adopt it, or the next poll
                            // retries a token Twitch already replaced.
                            if let Some(stored) = StoredAuth::load()
                                && let Some(auth) = self.auth.as_mut()
                            {
                                auth.token = stored.token;
                                if stored.refresh_token.is_some() {
                                    auth.refresh_token = stored.refresh_token;
                                }
                            }
                            // Keep the login already in memory so the follow
                            // poll can retry when the network returns.
                            self.followed_error = Some(SharedString::from(
                                "Could not load your followed channels. Spectate retries on its own.",
                            ));
                        }
                    }
                }
            }
        }

        cx.notify();
    }

    fn active_login_field(&mut self) -> &mut String {
        if self.login_method == LoginMethod::Pairing
            && self.settings.twitch_client_id.trim().is_empty()
        {
            &mut self.client_id_input
        } else {
            &mut self.token_input
        }
    }

    fn login_field_max(&self) -> usize {
        if self.login_method == LoginMethod::Pairing
            && self.settings.twitch_client_id.trim().is_empty()
        {
            CLIENT_ID_MAX_LEN
        } else {
            TOKEN_MAX_LEN
        }
    }

    fn login_has_field(&self) -> bool {
        self.login_method == LoginMethod::Token || self.settings.twitch_client_id.trim().is_empty()
    }

    fn save_client_id(&mut self, cx: &mut Context<Self>) {
        let client_id: String = self
            .client_id_input
            .trim()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
            .collect();

        if client_id.chars().count() < 10 {
            self.login_error = true;
            self.login_status =
                SharedString::from("The client id is too short. Paste the whole value.");
            cx.notify();
            return;
        }

        self.settings.twitch_client_id = client_id;
        self.persist_settings("twitch client id");
        self.client_id_input.clear();
        self.start_device_login(cx);
    }

    fn change_client_id(&mut self, cx: &mut Context<Self>) {
        self.login_generation += 1;
        self.login_busy = false;
        self.device_login = None;
        self.login_error = false;
        self.settings.twitch_client_id.clear();
        self.persist_settings("twitch client id");
        self.client_id_input.clear();
        self.login_status = SharedString::from("Paste the client id of your Twitch app.");
        cx.notify();
    }

    fn set_login_method(&mut self, method: LoginMethod, cx: &mut Context<Self>) {
        if self.login_method == method {
            return;
        }

        self.login_generation += 1;
        self.login_method = method;
        self.device_login = None;
        self.login_busy = false;
        self.login_error = false;
        self.token_input.clear();
        self.client_id_input.clear();
        self.login_status = SharedString::from(match method {
            LoginMethod::Pairing => "Get a pairing code, then approve it on Twitch.",
            LoginMethod::Token => "Paste the auth-token value from your Twitch session.",
        });
        cx.notify();
    }

    fn start_device_login(&mut self, cx: &mut Context<Self>) {
        let client_id = self.settings.twitch_client_id.trim().to_string();
        if client_id.is_empty() {
            self.login_error = true;
            self.login_status = SharedString::from("Add the client id of your Twitch app first.");
            cx.notify();
            return;
        }

        self.login_generation += 1;
        let generation = self.login_generation;
        self.login_busy = true;
        self.login_error = false;
        self.device_login = None;
        self.login_status = SharedString::from("Requesting a pairing code from Twitch...");
        cx.notify();

        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn({
                    let client_id = client_id.clone();
                    async move { Client::new().device_login_start(&client_id) }
                })
                .await;

            let code = match started {
                Ok(code) => code,
                Err(err) => {
                    tracing::warn!(error = %err, "could not start the Twitch pairing login");
                    this.update(cx, |this, cx| {
                        this.finish_device_login(
                            generation,
                            SharedString::from(
                                "Could not get a pairing code. Check your connection and try again.",
                            ),
                            cx,
                        );
                    })
                    .ok();
                    return;
                }
            };

            let device_code = code.device_code;
            let expires_in = code.expires_in;
            let user_code = code.user_code;
            let verification_uri = code.verification_uri;
            let deadline = Instant::now() + Duration::from_secs(expires_in);
            let mut interval = code.interval;

            let shown = this
                .update(cx, |this, cx| {
                    if this.login_generation != generation {
                        return false;
                    }
                    this.login_busy = false;
                    this.device_login = Some(DeviceLogin {
                        user_code,
                        verification_uri,
                        expires_in,
                    });
                    this.login_status =
                        SharedString::from("Waiting for you to approve the code on Twitch...");
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !shown {
                return;
            }

            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(interval))
                    .await;

                let alive = this
                    .update(cx, |this, _| this.login_generation == generation)
                    .unwrap_or(false);
                if !alive {
                    return;
                }

                if Instant::now() >= deadline {
                    this.update(cx, |this, cx| {
                        this.finish_device_login(
                            generation,
                            SharedString::from("The pairing code expired. Get a new code."),
                            cx,
                        );
                    })
                    .ok();
                    return;
                }

                let polled = cx
                    .background_executor()
                    .spawn({
                        let client_id = client_id.clone();
                        let device_code = device_code.clone();
                        async move { Client::new().device_login_poll(&client_id, &device_code) }
                    })
                    .await;

                match polled {
                    Ok(DevicePoll::Pending) => {}
                    Ok(DevicePoll::SlowDown) => interval += 5,
                    Ok(DevicePoll::Approved(token)) => {
                        tracing::info!("Twitch pairing approved");
                        this.update(cx, |this, cx| {
                            if this.login_generation != generation {
                                return;
                            }
                            this.device_login = None;
                            this.authenticate(
                                token.access_token,
                                token.refresh_token.map(|refresh_token| AuthRefresh {
                                    refresh_token,
                                    client_id: client_id.clone(),
                                }),
                                true,
                                cx,
                            );
                        })
                        .ok();
                        return;
                    }
                    Ok(DevicePoll::Expired) => {
                        this.update(cx, |this, cx| {
                            this.finish_device_login(
                                generation,
                                SharedString::from("The pairing code expired. Get a new code."),
                                cx,
                            );
                        })
                        .ok();
                        return;
                    }
                    Ok(DevicePoll::Denied) => {
                        this.update(cx, |this, cx| {
                            this.finish_device_login(
                                generation,
                                SharedString::from("Login was denied on Twitch. Get a new code to try again."),
                                cx,
                            );
                        })
                        .ok();
                        return;
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "the Twitch pairing poll failed");
                        this.update(cx, |this, cx| {
                            this.finish_device_login(
                                generation,
                                SharedString::from(
                                    "Lost contact with Twitch while waiting. Get a new code and try again.",
                                ),
                                cx,
                            );
                        })
                        .ok();
                        return;
                    }
                }
            }
        })
        .detach();
    }

    fn finish_device_login(
        &mut self,
        generation: u64,
        message: SharedString,
        cx: &mut Context<Self>,
    ) {
        if self.login_generation != generation {
            return;
        }
        self.login_busy = false;
        self.device_login = None;
        self.login_error = true;
        self.login_status = message;
        cx.notify();
    }

    fn submit_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.login_method == LoginMethod::Pairing {
            if self.settings.twitch_client_id.trim().is_empty() {
                self.save_client_id(cx);
            } else if let Some(device) = self.device_login.as_ref() {
                let code = device.user_code.clone();
                cx.write_to_clipboard(ClipboardItem::new_string(code));
                self.login_status =
                    SharedString::from("Code copied. Enter it at twitch.tv/activate.");
                cx.notify();
            } else if !self.login_busy {
                self.start_device_login(cx);
            }
            self.screen_focus.focus(window);
            cx.notify();
            return;
        }

        let token = AccessToken::new(&self.token_input);
        if token.is_empty() {
            self.login_error = true;
            self.login_status = SharedString::from(
                "The token field is empty. Paste a Twitch session token to log in.",
            );
            cx.notify();
            return;
        }
        if self.login_busy {
            return;
        }

        if self.token_consent.needs_confirmation(&token) {
            self.confirm = Some(Confirmation::SessionToken(token));
            cx.notify();
            return;
        }

        tracing::info!("checking a pasted Twitch token");
        self.authenticate(token, None, true, cx);
        self.screen_focus.focus(window);
        cx.notify();
    }

    fn paste_login(&mut self, cx: &mut Context<Self>) {
        if !self.login_has_field() {
            return;
        }

        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.login_error = true;
            self.login_status = SharedString::from(
                "The clipboard is empty. Copy the token or client id, then paste again.",
            );
            cx.notify();
            return;
        };

        let limit = self.login_field_max();
        let value: String = AccessToken::new(&text)
            .as_str()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
            .take(limit)
            .collect();

        if value.is_empty() {
            self.login_error = true;
            self.login_status = SharedString::from(
                "The clipboard has nothing usable. Copy the token or client id, then paste again.",
            );
            cx.notify();
            return;
        }

        let length = value.chars().count();
        let client_id_mode = self.login_method == LoginMethod::Pairing;
        if client_id_mode {
            self.client_id_input = value;
        } else {
            self.token_input = value;
        }
        self.login_error = false;
        self.login_status = SharedString::from(if client_id_mode {
            format!("Pasted {length} characters. Press Enter to save the client id.")
        } else {
            format!("Pasted {length} characters. Press Enter or Log in.")
        });
        cx.notify();
    }

    /// The login card follows the reason it is opening. A signed-in viewer is
    /// switching accounts. A signed-out first run keeps the pairing tab; a
    /// refused, expired, or missing saved token starts on the token field.
    fn signed_out_login_reason(&self) -> LoginReason {
        if self.auth.is_some() {
            return LoginReason::SwitchAccount;
        }
        self.login_reason.unwrap_or_else(|| {
            if self.settings.last_identity.is_some() {
                LoginReason::MissingToken
            } else {
                LoginReason::FirstRun
            }
        })
    }

    fn open_login(&mut self, window: &mut Window, cx: &mut Context<Self>, reason: LoginReason) {
        self.close_channel_search(cx);
        self.login_open = true;
        let start = login_start(reason);
        self.login_method = if start == LoginStart::TokenField {
            LoginMethod::Token
        } else {
            LoginMethod::Pairing
        };
        self.focus_return = self.current_focus_stop(window);
        self.token_input.clear();
        self.client_id_input.clear();
        self.device_login = None;
        self.login_busy = false;
        self.login_error = false;
        self.show_video(false);
        match start {
            LoginStart::TokenField => {
                self.login_status = SharedString::from("Paste a new Twitch session token.");
                self.token_focus.focus(window);
                cx.notify();
            }
            LoginStart::Pairing => {
                // The card's first control takes focus as the dialog opens, so
                // a keyboard open and a click open reach the same stop.
                self.login_handle(LoginControl::Method).focus(window);
                if self.settings.twitch_client_id.trim().is_empty() {
                    self.login_status =
                        SharedString::from("Add the client id of your Twitch app to start.");
                    cx.notify();
                } else {
                    self.start_device_login(cx);
                }
            }
        }
    }

    fn close_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.login_open = false;
        self.login_generation += 1;
        self.device_login = None;
        self.token_input.clear();
        self.client_id_input.clear();
        self.login_busy = false;
        self.focus_handle.focus(window);
        self.restore_video();
        cx.notify();
    }

    /// The shortcut panel takes the keyboard while it is up, so no field or
    /// transport key runs behind it. Esc, or F1 again, puts it away.
    fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcuts_open {
            return;
        }
        self.shortcuts_open = true;
        // The panel is drawn inside the shell and the video is its own window
        // above it, so the video has to step aside while the panel is up.
        self.show_video(false);
        self.shortcuts_focus.focus(window);
        cx.notify();
    }

    fn close_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcuts_open = false;
        self.screen_focus.focus(window);
        self.restore_video();
        cx.notify();
    }

    /// The shortcut panel: the one table in `shortcuts_panel`, grouped by where
    /// each key works. It reads the table directly, so a key cannot be listed
    /// here without being in the handlers' table.
    /// Open the quick switcher on the lists the app already holds. The video is
    /// its own window above the shell, so it steps aside while the overlay is
    /// up, exactly as the shortcut panel and the settings sheet do.
    fn open_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher_open {
            return;
        }
        self.close_channel_search(cx);
        self.switcher_open = true;
        self.switcher_query.clear();
        self.switcher_highlight = 0;
        self.refresh_switcher();
        self.show_video(false);
        self.switcher_focus.focus(window);
        tracing::debug!(rows = self.switcher_rows.len(), "quick switcher opened");
        cx.notify();
    }

    fn close_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.switcher_open {
            return;
        }
        self.switcher_open = false;
        self.screen_focus.focus(window);
        self.restore_video();
        cx.notify();
    }

    /// Rebuild the list from memory. The scan is a substring test over a few
    /// hundred names at most, so it stays on this thread; a worker would add a
    /// frame of latency and a stale-list race for no measurable saving.
    fn refresh_switcher(&mut self) {
        let rows = quick_switch::rows(
            &self.switcher_query,
            &self.followed,
            &self.settings.channel,
            &self.vods,
            &self.vods_channel,
            &self.settings.vod_history,
        );
        self.switcher_rows = rows;
        if self.switcher_highlight >= self.switcher_rows.len() {
            self.switcher_highlight = self.switcher_rows.len().saturating_sub(1);
        }
    }

    fn play_switcher_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.switcher_rows.get(self.switcher_highlight).cloned() else {
            return;
        };
        self.close_switcher(window, cx);
        match row.target {
            quick_switch::Target::Channel(login) => {
                tracing::info!(channel = %login, "quick switcher chose a channel");
                self.watch_channel(login, cx);
            }
            quick_switch::Target::Vod(vod) => {
                tracing::info!(vod = %vod.id, "quick switcher chose a VOD");
                self.play_vod(vod, cx);
            }
        }
    }

    /// The overlay owns the keyboard while it is up: Esc closes it, Enter plays
    /// the highlight, the arrows move it, and text filters the rows.
    fn on_switcher_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        match keystroke.key.to_ascii_lowercase().as_str() {
            "escape" => self.close_switcher(window, cx),
            "enter" => self.play_switcher_row(window, cx),
            "up" => {
                if self.switcher_highlight > 0 {
                    self.switcher_highlight -= 1;
                }
                cx.notify();
            }
            "down" => {
                if self.switcher_highlight + 1 < self.switcher_rows.len() {
                    self.switcher_highlight += 1;
                }
                cx.notify();
            }
            "backspace" => {
                if self.switcher_query.pop().is_some() {
                    self.switcher_highlight = 0;
                    self.refresh_switcher();
                    tracing::debug!(
                        query = %self.switcher_query,
                        rows = self.switcher_rows.len(),
                        "quick switcher filtered"
                    );
                }
                cx.notify();
            }
            _ => {
                if keystroke.modifiers.control
                    || keystroke.modifiers.alt
                    || keystroke.modifiers.platform
                {
                    return;
                }
                let Some(text) = keystroke.key_char.as_deref() else {
                    return;
                };
                if text.chars().any(char::is_control) || self.switcher_query.chars().count() >= 64 {
                    return;
                }
                self.switcher_query.push_str(text);
                self.switcher_highlight = 0;
                self.refresh_switcher();
                tracing::debug!(
                    query = %self.switcher_query,
                    rows = self.switcher_rows.len(),
                    "quick switcher filtered"
                );
                cx.notify();
            }
        }
    }

    /// The overlay card: one filter line over up to `MAX_ROWS` rows, each with
    /// its name and one line of context.
    fn switcher_modal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.switcher_query.clone();
        let mut list = div()
            .id("switcher-rows")
            .flex()
            .flex_col()
            .gap(px(1.0))
            .py(px(4.0));
        if self.switcher_rows.is_empty() {
            list = list.child(
                div()
                    .px(px(12.0))
                    .py(px(12.0))
                    .text_size(px(12.0))
                    .text_color(rgb(MUTED))
                    .child("No channel or VOD matches."),
            );
        }
        for (index, row) in self.switcher_rows.iter().enumerate() {
            let selected = index == self.switcher_highlight;
            list = list.child(
                div()
                    .id(SharedString::from(format!("switcher-row-{index}")))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(rgb(if selected { SELECTED } else { PANEL }))
                    .hover(|style| style.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.switcher_highlight = index;
                        this.play_switcher_row(window, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(rgb(TEXT))
                            .child(SharedString::from(row.label.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(MUTED))
                            .child(SharedString::from(row.context.clone())),
                    ),
            );
        }

        let card = div()
            .track_focus(&self.switcher_focus)
            .focus(focus::style)
            .w(px(560.0))
            .flex()
            .flex_col()
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(40.0))
                    .px(px(12.0))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.0))
                            .text_color(rgb(DIM))
                            .child("Go to"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(13.0))
                            .text_color(if query.is_empty() {
                                rgb(MUTED)
                            } else {
                                rgb(TEXT)
                            })
                            .child(SharedString::from(if query.is_empty() {
                                "Type to filter channels and VODs".to_string()
                            } else {
                                query
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(10.0))
                            .text_color(rgb(DIM))
                            .child("Esc"),
                    ),
            )
            .child(list);

        div()
            .id("switcher-backdrop")
            .occlude()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .justify_center()
            .pt(px(96.0))
            .bg(rgba(0x000000aa))
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.close_switcher(window, cx)),
            )
            .child(
                div()
                    .id("switcher-card")
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(card),
            )
            .into_any_element()
    }

    fn shortcuts_modal(&mut self, window_height: f32, cx: &mut Context<Self>) -> AnyElement {
        // The list scrolls inside the card, so the whole panel still fits a
        // window at its smallest height.
        let list_height = (window_height - 180.0).max(180.0);
        let mut columns = div()
            .id("shortcuts-body")
            .flex()
            .flex_wrap()
            .gap(px(16.0))
            .max_h(px(list_height))
            .overflow_y_scroll();
        for group in shortcuts_panel::Group::ALL {
            let mut column = div().flex().flex_col().gap(px(6.0)).w(px(282.0)).child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(MUTED))
                    .child(group.label()),
            );
            for shortcut in shortcuts_panel::SHORTCUTS
                .iter()
                .filter(|shortcut| shortcut.group == group)
            {
                let mut row = div().flex().items_center().gap(px(6.0)).min_h(px(20.0));
                for cap in shortcut.caps() {
                    row = row.child(
                        div()
                            .flex_none()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(rgb(ACCENT_RING))
                            .bg(rgba(ACCENT_SELECTION))
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT))
                            .child(SharedString::from(cap)),
                    );
                }
                row = row.child(
                    div()
                        .flex_shrink()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT))
                        .child(SharedString::from(shortcut.action)),
                );
                column = column.child(row);
            }
            columns = columns.child(column);
        }

        let card = div()
            .track_focus(&self.shortcuts_focus)
            .focus(focus::style)
            .w(px(640.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(24.0))
            .rounded(px(6.0))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::BOLD)
                            .child(shortcuts_panel::TITLE),
                    )
                    .child(
                        div()
                            .id("close-shortcuts")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_shortcuts(window, cx)
                            }))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .text_size(px(10.0))
                            .text_color(rgb(MUTED))
                            .hover(|style| style.bg(rgb(RAISED)).text_color(rgb(TEXT)))
                            .child("Esc"),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(MUTED))
                    .child("Esc closes this panel."),
            )
            .child(columns);

        div()
            .id("shortcuts-backdrop")
            .occlude()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(BG))
            .child(card)
            .into_any_element()
    }

    /// Open the settings sheet from the account button. The video is a separate
    /// window above the shell, so it hides while the sheet is up and comes back
    /// when the sheet closes.
    fn open_settings(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_channel_search(cx);
        self.close_follow_menu(cx);
        self.set_quality_open(false, cx);
        self.stats_open = false;
        self.settings_section = section;
        self.settings_open = true;
        self.settings_slider_drag = None;
        self.settings_reset_press = ResetPress::default();
        // Reopening during the close animation carries on from where the card
        // is instead of snapping back to the start.
        self.settings_anim = Some((Instant::now(), self.settings_amount));
        self.focus_return = self.current_focus_stop(window);
        self.settings_focus = section.nav_index();
        self.show_video(false);
        self.focus_settings_target(window);
        cx.notify();
    }

    /// Dismiss the sheet. The card animates out, and the video comes back when
    /// that animation settles, so a close during the open animation still
    /// restores it. A second close while it is already animating out does
    /// nothing, so a double Esc cannot fire twice.
    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_open {
            return;
        }
        self.settings_open = false;
        self.settings_anim = Some((Instant::now(), self.settings_amount));
        self.settings_slider_drag = None;
        self.settings_reset_press = ResetPress::default();
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn logout(&mut self, cx: &mut Context<Self>) {
        // The remembered identity stays in settings so the signed-out row can
        // offer the same account again. Only "use another account" or a failed
        // sign-in drops it.
        self.auth_file.clear();
        self.auth_generation += 1;
        self.followed_generation += 1;
        self.login_generation += 1;
        self.login_reason = None;
        self.device_login = None;
        self.auth = None;
        self.followed.clear();
        self.live_logins = None;
        self.followed_error = None;
        self.followed_loading = false;
        self.follow_hover = None;
        self.close_follow_card(cx);
        self.login_status = SharedString::from("Logged out.");
        self.chat_budget.reset();
        self.reconnect_chat(cx);
        tracing::info!("Twitch login removed");
        cx.notify();
    }

    fn restore_video(&mut self) {
        if !self.video_started
            || self.login_open
            || self.shortcuts_open
            || self.switcher_open
            || self.settings.audio_only
        {
            return;
        }
        if let (Some(owner), Some(video)) = (self.hwnd, self.video_hwnd)
            && !win32::is_window_minimized(owner)
        {
            self.fit_video();
            self.show_video(true);
            win32::refresh_video_window(video);
        }
    }

    fn start_follow_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;

                let alive = this
                    .update(cx, |this, cx| {
                        if this.auth.as_ref().is_some_and(|auth| auth.can_follow) {
                            this.refresh_follows(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn refresh_follows(&mut self, cx: &mut Context<Self>) {
        if self.followed_loading {
            return;
        }
        let Some(auth) = self.auth.clone() else {
            return;
        };
        if !auth.can_follow {
            return;
        }

        self.followed_generation += 1;
        let generation = self.followed_generation;
        self.followed_loading = true;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Client::new().followed_channels(&auth.credentials()) })
                .await;

            this.update(cx, |this, cx| {
                this.handle_follow_refresh(generation, result, cx);
            })
            .ok();
        })
        .detach();
    }

    fn handle_follow_refresh(
        &mut self,
        generation: u64,
        result: Result<Vec<FollowedChannel>, spectate_twitch::Error>,
        cx: &mut Context<Self>,
    ) {
        if self.followed_generation != generation {
            return;
        }
        self.followed_loading = false;

        match result {
            Ok(followed) => {
                self.follow_hover = None;
                self.close_follow_card(cx);
                self.followed = followed;
                self.sort_followed();
                self.followed_error = None;
                self.queue_avatar_images(cx);

                // Only a channel that crosses offline to live while the app
                // runs gets a notice. The first good refresh after launch
                // records the baseline, and an error never reaches this arm.
                let came_up = newly_live(&mut self.live_logins, live_logins(&self.followed));
                if !came_up.is_empty() {
                    self.announce_live(&came_up, cx);
                }
                if !came_up.is_empty()
                    && self.settings.flash_live_follows
                    && let Some(hwnd) = self.hwnd
                    && win32::foreground_window() != Some(hwnd)
                {
                    win32::flash_taskbar_button(hwnd);
                }
            }
            Err(spectate_twitch::Error::Unauthorized) => {
                if let Some(auth) = self.auth.clone()
                    && let Some(refresh_token) = auth.refresh_token.clone()
                {
                    tracing::info!("refreshing the expired Twitch login");
                    self.authenticate(
                        auth.token,
                        Some(AuthRefresh {
                            refresh_token,
                            client_id: auth.client_id,
                        }),
                        false,
                        cx,
                    );
                    return;
                }
                // A pasted session token has no refresh token. Keep the file
                // and the remembered identity; sign the live state out and
                // point the account row at the token tab so the viewer can
                // paste the next one.
                self.auth = None;
                self.followed.clear();
                self.login_method = LoginMethod::Token;
                self.followed_error = Some(SharedString::from(
                    "Twitch session expired. Paste a new session token.",
                ));
                self.chat_budget.reset();
                self.reconnect_chat(cx);
                tracing::warn!("the saved Twitch login expired");
            }
            Err(err) => {
                self.followed_error = Some(SharedString::from(
                    "Could not refresh your followed channels. Spectate retries on its own.",
                ));
                tracing::warn!(error = %err, "could not refresh followed channels");
            }
        }

        cx.notify();
    }

    fn queue_avatar_images(&mut self, cx: &mut Context<Self>) {
        let mut urls = Vec::new();
        if let Some(auth) = self.auth.as_ref() {
            urls.push(auth.avatar_url.clone());
        }
        urls.extend(
            self.followed
                .iter()
                .map(|channel| channel.avatar_url.clone()),
        );

        let boot_waiting = self.boot_ready_at.is_none();
        let mut keys = Vec::new();
        for url in urls {
            if url.is_empty() {
                continue;
            }
            let key = avatar_key(&url);
            self.ensure_image(key.clone(), small_avatar_url(&url), cx);
            if boot_waiting {
                keys.push(key);
            }
        }
        if boot_waiting {
            if keys.is_empty() {
                self.finish_boot(cx);
            } else {
                self.boot_avatar_keys = keys;
                self.mark_boot_ready_when_avatars_settle(cx);
            }
        }
    }

    /// Marks the splash ready to fade. The first call wins, so a later login
    /// cannot restart a fade that already ran.
    fn finish_boot(&mut self, cx: &mut Context<Self>) {
        if self.boot_ready_at.is_none() {
            self.boot_ready_at = Some(Instant::now());
            self.boot_avatar_keys.clear();
            cx.notify();
        }
    }

    /// The first refresh queues a small avatar image per followed channel. The
    /// splash holds until they settle, and BOOT_CEILING releases it if one
    /// never does.
    fn mark_boot_ready_when_avatars_settle(&mut self, cx: &mut Context<Self>) {
        if self.boot_ready_at.is_some() || self.boot_avatar_keys.is_empty() {
            return;
        }
        if self
            .boot_avatar_keys
            .iter()
            .all(|key| self.images.settled(key))
        {
            self.finish_boot(cx);
        }
    }

    fn set_channel_input(&mut self, text: String) {
        self.channel_input = text;
        self.channel_caret = self.channel_input.chars().count();
        self.channel_anchor = None;
        self.channel_error = None;
        self.clear_status_error();
    }

    /// Debounce a public channel search for the top bar. A URL, a channel
    /// path, and a one-character prefix are not searches; Enter still accepts
    /// those through the resolver.
    fn queue_channel_search(&mut self, cx: &mut Context<Self>) {
        self.channel_search_generation += 1;
        let generation = self.channel_search_generation;
        self.channel_search_highlight.clear();
        if let Some(cancel) = self.channel_search_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let Some(query) = channel_search_query(&self.channel_input) else {
            self.close_channel_search(cx);
            return;
        };

        // Keep the previous rows visible while the debounce and request run.
        // Clearing them here makes the popup collapse and grow on every
        // keystroke. Enter and row clicks ignore the stale rows while busy.
        self.channel_search_busy = true;
        self.channel_search_open = true;
        self.sync_channel_search_window(cx);
        let cancel = Arc::new(AtomicBool::new(false));
        self.channel_search_cancel = Some(cancel.clone());

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { Client::for_metadata().search_channels(&query, SEARCH_ROWS) })
                .await;
            if cancel.load(Ordering::Acquire) {
                return;
            }

            this.update(cx, |this, cx| {
                if this.channel_search_generation != generation {
                    return;
                }
                this.channel_search_busy = false;
                match result {
                    Ok(hits) => {
                        this.channel_search = hits;
                        this.channel_search_highlight.clear();
                    }
                    Err(spectate_twitch::Error::InvalidSearch) => {
                        this.channel_search.clear();
                    }
                    Err(err) => {
                        this.channel_search.clear();
                        tracing::warn!(error = %err, "channel search failed");
                    }
                }
                this.sync_channel_search_window(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn close_channel_search(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.channel_search_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        if let Some(handle) = self.channel_search_window.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        self.channel_search.clear();
        self.channel_search_highlight.clear();
        self.channel_search_generation += 1;
        self.channel_search_open = false;
        self.channel_search_busy = false;
    }

    /// Keep the dropdown rows in step with the field. The window hugs the
    /// panel, so its background follows the rows instead of framing a box
    /// that is still empty while the search runs.
    fn sync_channel_search_window(&mut self, cx: &mut Context<Self>) {
        if !self.channel_search_open {
            return;
        }
        let hits = self.channel_search.clone();
        let selected = self.channel_search_highlight.index();
        let active = self.channel_search_highlight.active();
        let busy = self.channel_search_busy;
        let height = channel_search_popup_height(self.channel_search.len());
        if let Some(handle) = self.channel_search_window.as_ref() {
            let update = handle
                .update(cx, |view, window, cx| {
                    if view.sync(hits, selected, active, busy) {
                        cx.notify();
                    }
                    let hwnd = win32::window_handle(window);
                    let bounds = window.bounds();
                    // The dropdown hugs the panel, so its background and
                    // shadow sit on the rows instead of around an empty box
                    // while a search still runs. The open path keeps the top
                    // clamped with all six rows reserved, so growing stays on
                    // the display. The preview windows are borderless, so the
                    // content size is the outer size at this DPI.
                    let fit = hwnd.and_then(|hwnd| {
                        ((f32::from(bounds.size.height) - height).abs() >= 0.5).then(|| {
                            let scale = win32::window_dpi(hwnd) as f32 / 96.0;
                            let width = (f32::from(bounds.size.width) * scale).round() as i32;
                            let height = (height * scale).round() as i32;
                            (hwnd, width, height)
                        })
                    });
                    (hwnd, fit)
                })
                .ok();
            if let Some((hwnd, fit)) = update {
                if let Some((target, width, height)) = fit {
                    // Resizing inside this update would run GPUI's window
                    // callbacks nested, and `Window::resize` takes no
                    // `SWP_NOACTIVATE`, which would take focus from the
                    // field. Resize from a foreground task instead.
                    cx.spawn(async move |_, _| {
                        win32::resize_preview_window(target, width, height);
                    })
                    .detach();
                }
                if let Some(hwnd) = hwnd {
                    win32::raise_preview_window(hwnd);
                }
            }
        } else {
            self.open_channel_search_window(cx);
        }
    }

    fn open_channel_search_window(&mut self, cx: &mut Context<Self>) {
        let width = f32::from(self.window_bounds.size.width);
        let height = f32::from(self.window_bounds.size.height);
        let compact = shell_layout(width, height, self.auth.is_some()).compact_top_bar;
        let left_inside = channel_search_left(compact);
        let popup_width = SEARCH_POPUP_WIDTH.min((width - left_inside - 12.0).max(220.0));
        // The window hugs the panel, which starts one row tall while a search
        // runs and grows with the results. The clamp below still reserves all
        // six rows, so growing never runs past the display bottom.
        let popup_height = channel_search_popup_height(self.channel_search.len());
        let clamp_height = channel_search_popup_height(SEARCH_ROWS);
        let origin = self.window_bounds.origin;
        let mut left = f32::from(origin.x) + left_inside;
        let mut top = f32::from(origin.y) + channel_search_top(self.fill_progress());
        let display = cx.displays().into_iter().find(|display| {
            let bounds = display.bounds();
            origin.x >= bounds.origin.x
                && origin.x < bounds.origin.x + bounds.size.width
                && origin.y >= bounds.origin.y
                && origin.y < bounds.origin.y + bounds.size.height
        });
        let display_id = display.as_ref().map(|display| display.id());
        if let Some(bounds) = display.map(|display| display.bounds()) {
            let min_left = f32::from(bounds.origin.x) + 4.0;
            let max_left =
                f32::from(bounds.origin.x) + f32::from(bounds.size.width) - popup_width - 4.0;
            left = left.clamp(min_left, max_left.max(min_left));
            let min_top = f32::from(bounds.origin.y) + 4.0;
            let max_top =
                f32::from(bounds.origin.y) + f32::from(bounds.size.height) - clamp_height - 4.0;
            top = top.clamp(min_top, max_top.max(min_top));
        }

        let bounds = Bounds {
            origin: point(px(left), px(top)),
            size: size(px(popup_width), px(popup_height)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            kind: WindowKind::PopUp,
            focus: false,
            window_background: WindowBackgroundAppearance::Transparent,
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };

        let hits = self.channel_search.clone();
        let selected = self.channel_search_highlight.index();
        let active = self.channel_search_highlight.active();
        let busy = self.channel_search_busy;
        let app = cx.entity();
        let previous_foreground = win32::foreground_window();
        let opened = cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = win32::window_handle(window) {
                win32::make_preview_window(hwnd);
            }
            cx.new(|_| ChannelSearchView {
                app,
                hits,
                selected,
                active,
                busy,
            })
        });

        match opened {
            Ok(handle) => {
                if let Some(previous) = previous_foreground {
                    win32::restore_foreground_window(previous);
                }
                if let Some(hwnd) = handle
                    .update(cx, |_, window, _| win32::window_handle(window))
                    .ok()
                    .flatten()
                {
                    win32::raise_preview_window(hwnd);
                }
                self.channel_search_window = Some(handle);
            }
            Err(err) => {
                tracing::warn!(error = %err, "could not open the channel search dropdown");
            }
        }
    }

    /// Editing the channel field replaces a validation error in the status line.
    fn clear_status_error(&mut self) {
        if !self.status_is_error {
            return;
        }
        self.status = SharedString::default();
        self.status_is_error = false;
    }

    fn channel_char_count(&self) -> usize {
        self.channel_input.chars().count()
    }

    fn channel_selection(&self) -> Option<(usize, usize)> {
        let anchor = self.channel_anchor?;
        if anchor == self.channel_caret {
            None
        } else if anchor < self.channel_caret {
            Some((anchor, self.channel_caret))
        } else {
            Some((self.channel_caret, anchor))
        }
    }

    fn channel_byte_index(&self, char_index: usize) -> usize {
        self.channel_input
            .char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(self.channel_input.len())
    }

    fn select_channel_all(&mut self) {
        self.channel_anchor = Some(0);
        self.channel_caret = self.channel_char_count();
    }

    /// Mouse-down starts a selection at the character under the pointer. A
    /// double-click selects all and leaves no drag behind for a tiny move to
    /// collapse the selection.
    fn start_channel_drag(&mut self, index: usize, select_all: bool) {
        if select_all {
            self.select_channel_all();
            self.channel_drag = None;
            return;
        }
        let index = index.min(self.channel_char_count());
        self.channel_drag = Some(index);
        self.channel_caret = index;
        self.channel_anchor = Some(index);
    }

    fn end_channel_drag(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.channel_drag.take().is_some() {
            cx.notify();
        }
    }

    /// Extends the selection from the drag origin to the character under the
    /// pointer and reports whether anything moved.
    fn extend_channel_drag(&mut self, hovered: usize) -> bool {
        let Some(origin) = self.channel_drag else {
            return false;
        };
        let (start, caret) = drag_selection(origin, hovered, self.channel_char_count());
        let changed = self.channel_anchor != Some(start) || self.channel_caret != caret;
        self.channel_anchor = Some(start);
        self.channel_caret = caret;
        changed
    }

    fn move_channel_caret(&mut self, to: usize, select: bool, cx: &mut Context<Self>) {
        let to = to.min(self.channel_char_count());
        if select {
            self.channel_anchor.get_or_insert(self.channel_caret);
        } else {
            self.channel_anchor = None;
        }
        self.channel_caret = to;
        cx.notify();
    }

    fn delete_channel_selection(&mut self) -> bool {
        let Some((start, end)) = self.channel_selection() else {
            return false;
        };
        let start_byte = self.channel_byte_index(start);
        let end_byte = self.channel_byte_index(end);
        self.channel_input.replace_range(start_byte..end_byte, "");
        self.channel_caret = start;
        self.channel_anchor = None;
        self.clear_status_error();
        true
    }

    fn insert_channel_text(&mut self, raw: &str) -> bool {
        let (text, dropped) = sanitize_channel_text(raw);
        let selection = self.channel_selection();
        let (start, end) = selection.unwrap_or((self.channel_caret, self.channel_caret));
        let room = CHANNEL_MAX_LEN.saturating_sub(self.channel_char_count() - (end - start));
        let inserted: String = text.chars().take(room).collect();
        let truncated = text.len() > inserted.len();

        if !inserted.is_empty() {
            let start_byte = self.channel_byte_index(start);
            let end_byte = self.channel_byte_index(end);
            self.channel_input
                .replace_range(start_byte..end_byte, &inserted);
            self.channel_caret = start + inserted.chars().count();
        } else if selection.is_some() {
            self.delete_channel_selection();
        }
        self.channel_anchor = None;
        self.channel_error = if truncated {
            Some(SharedString::from(
                "Channel names are at most 25 characters. Use a shorter one.",
            ))
        } else if dropped {
            Some(SharedString::from(
                "A channel name uses only letters, numbers, and underscores. Remove any other character.",
            ))
        } else {
            None
        };
        let changed = !inserted.is_empty() || selection.is_some() || truncated || dropped;
        if changed {
            self.clear_status_error();
        }
        changed
    }

    fn delete_channel_backward(&mut self) -> bool {
        if self.delete_channel_selection() {
            self.channel_error = None;
            self.clear_status_error();
            return true;
        }
        if self.channel_caret == 0 {
            return false;
        }
        let end = self.channel_caret;
        let start = end - 1;
        let start_byte = self.channel_byte_index(start);
        let end_byte = self.channel_byte_index(end);
        self.channel_input.replace_range(start_byte..end_byte, "");
        self.channel_caret = start;
        self.channel_error = None;
        self.clear_status_error();
        true
    }

    fn delete_channel_forward(&mut self) -> bool {
        if self.delete_channel_selection() {
            self.channel_error = None;
            return true;
        }
        if self.channel_caret >= self.channel_char_count() {
            return false;
        }
        let start = self.channel_caret;
        let end = start + 1;
        let start_byte = self.channel_byte_index(start);
        let end_byte = self.channel_byte_index(end);
        self.channel_input.replace_range(start_byte..end_byte, "");
        self.channel_error = None;
        self.clear_status_error();
        true
    }

    fn copy_channel_selection(&mut self, cx: &mut Context<Self>, cut: bool) -> bool {
        let Some((start, end)) = self.channel_selection() else {
            return false;
        };
        let text: String = self
            .channel_input
            .chars()
            .skip(start)
            .take(end - start)
            .collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            self.delete_channel_selection();
            self.channel_error = None;
            self.clear_status_error();
        }
        true
    }

    /// Ctrl+C in the chat copies the message under the click, or the newest
    /// message when nothing was clicked.
    fn copy_focused_chat_message(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(message) =
            chat_copy_target(&self.chat_rows, self.chat_focused.as_deref()).cloned()
        else {
            return false;
        };
        self.copy_chat_message(&message, cx);
        true
    }

    fn copy_chat_message(&mut self, message: &ChatMessage, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(chat_copy_text(
            message,
            self.settings.chat_timestamps,
            self.local_utc_offset,
        )));
        self.flash_chat_status("Message copied", cx);
    }

    fn copy_chat_username(&mut self, message: &ChatMessage, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(chat_copy_username(message)));
        self.flash_chat_status("Username copied", cx);
    }

    /// Shows a copy confirmation in the chat status line for two seconds. The
    /// line it replaced comes back only if no other status took it first.
    fn flash_chat_status(&mut self, text: &'static str, cx: &mut Context<Self>) {
        if self.chat_status_flash.is_none() {
            self.chat_status_flash = Some(self.chat_status.clone());
        }
        let flash = SharedString::from(text);
        self.chat_status = flash.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            this.update(cx, |this, cx| {
                let previous = this.chat_status_flash.take();
                if this.chat_status != flash {
                    return;
                }
                if let Some(previous) = previous {
                    this.chat_status = previous;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn paste_channel(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.channel_error = Some(SharedString::from(
                "The clipboard is empty. Copy a channel name or link first.",
            ));
            cx.notify();
            return true;
        };
        let (channel, dropped) = channel_from_clipboard(&text);
        if channel.is_empty() {
            self.channel_error = Some(SharedString::from(
                "The clipboard has no channel name. Copy a Twitch link or a name.",
            ));
            cx.notify();
            return true;
        }

        let inserted = self.insert_channel_text(&channel);
        if inserted && dropped {
            self.channel_error = Some(SharedString::from(
                "Pasted channel cleaned to letters, numbers, and underscores.",
            ));
        }
        cx.notify();
        true
    }

    fn channel_hint(&self) -> Option<SharedString> {
        if let Some(error) = self.channel_error.as_ref() {
            return Some(error.clone());
        }
        channel_validation_message(&self.channel_input).map(SharedString::from)
    }

    /// The shape the bar is painting, so the Tab order is the same set of
    /// controls the viewer can see.
    fn player_bar_shape(&self, window: &Window) -> player_bar_keys::PlayerBarShape {
        player_bar_keys::PlayerBarShape {
            is_vod: self.current_vod.is_some(),
            dvr_seekable: self.proxy_seekable,
            dvr_pending: self.proxy.is_some() && !self.proxy_seekable,
            tiny: player_bar_layout(self.video_pane_width(window)) == PlayerBarLayout::Tiny,
            fullscreen: self.fullscreen,
            fullscreen_chat_available: self.chat_available(),
            sleep_running: self.sleep_timer.running(),
        }
    }

    /// The handle for one bar control, keyed by the control so a hidden control
    /// cannot shift another one's focus.
    fn player_bar_handle(&self, control: PlayerBarControl) -> &FocusHandle {
        self.player_focus
            .iter()
            .find(|(candidate, _)| *candidate == control)
            .map(|(_, handle)| handle)
            .unwrap_or(&self.screen_focus)
    }

    fn focused_player_control(&self, window: &Window) -> Option<PlayerBarControl> {
        self.player_focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(control, _)| *control)
    }

    /// Every stop the Tab order visits, in paint order. A surface that is not
    /// on screen is left out, so Tab never lands on something hidden.
    fn keyboard_stops(&self, window: &Window) -> Vec<(FocusStop, FocusHandle)> {
        let player = player_bar_keys::controls(self.player_bar_shape(window));
        let chips = if self.quality_open {
            self.painted_quality_chips()
        } else {
            0
        };
        let followed = self.auth.is_some() && !self.followed.is_empty();
        focus_order(
            &player,
            self.session.is_some(),
            chips,
            followed,
            &self.visible_shell_controls(window),
        )
        .into_iter()
        .map(|stop| (stop, self.stop_handle(stop).clone()))
        .collect()
    }

    fn stop_handle(&self, stop: FocusStop) -> &FocusHandle {
        match stop {
            FocusStop::Field => &self.focus_handle,
            FocusStop::Player(control) => self.player_bar_handle(control),
            FocusStop::QualityToggle => &self.quality_toggle_focus,
            FocusStop::Chip(index) => self.quality_focus.get(index).unwrap_or(&self.screen_focus),
            FocusStop::Followed => &self.follow_focus,
            FocusStop::Shell(control) => self.shell_handle(control),
        }
    }

    fn shell_handle(&self, control: ShellControl) -> &FocusHandle {
        self.shell_focus
            .iter()
            .find(|(candidate, _)| *candidate == control)
            .map(|(_, handle)| handle)
            .unwrap_or(&self.screen_focus)
    }

    /// The chips the sheet and the drawer paint. `quality_focus` only grows, so
    /// the stop count has to come from the rows, not from that vector.
    fn painted_quality_chips(&self) -> usize {
        if self.session.is_some() {
            self.quality_ids().len()
        } else {
            0
        }
    }

    /// The shell controls painted this frame, in Tab order. Every condition
    /// mirrors the branch that paints the control, so a hidden control is never
    /// a stop.
    fn visible_shell_controls(&self, window: &Window) -> Vec<ShellControl> {
        let mut controls = vec![ShellControl::Watch, ShellControl::History];
        if matches!(
            self.update,
            UpdateState::Available(_) | UpdateState::Failed(_)
        ) {
            controls.push(ShellControl::Update);
        }
        if self.auth.is_some() {
            controls.push(ShellControl::Account);
        } else {
            controls.push(ShellControl::LoginTitle);
            controls.push(ShellControl::LoginSide);
            controls.push(ShellControl::SettingsLink);
        }
        controls.push(ShellControl::SidebarToggle);
        if self.chat_composer_visible() {
            controls.push(ShellControl::ChatComposer);
            controls.push(ShellControl::SendChat);
        }
        if player_bar_layout(self.video_pane_width(window)) != PlayerBarLayout::Tiny {
            controls.push(ShellControl::Volume);
        }
        // The version line is painted only in the expanded sidebar.
        if !self.sidebar_layout_is_rail(f32::from(self.window_bounds.size.width)) {
            controls.push(ShellControl::CheckUpdates);
        }
        controls
    }

    /// The composer is painted only when a live room can take a message.
    fn chat_composer_visible(&self) -> bool {
        self.current_vod.is_none()
            && self.chat.is_some()
            && self.auth.as_ref().is_some_and(|auth| auth.can_chat)
    }

    /// Move focus one stop. The field, the player bar, the quality drawer, and
    /// the followed list share one order, and the ends wrap, so Tab never
    /// leaves the viewer without a way back.
    fn step_keyboard_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let stops = self.keyboard_stops(window);
        let current = stops
            .iter()
            .position(|(_, handle)| handle.is_focused(window));
        let next = match current {
            Some(index) if back => (index + stops.len() - 1) % stops.len(),
            Some(index) => (index + 1) % stops.len(),
            None if back => stops.len() - 1,
            None => 0,
        };
        let (stop, handle) = stops
            .into_iter()
            .nth(next)
            .expect("the stop list always holds the channel field");
        match stop {
            FocusStop::Chip(index) => {
                self.quality_cursor = index;
                handle.focus(window);
                cx.notify();
            }
            FocusStop::Followed => self.focus_followed(window, cx),
            _ => handle.focus(window),
        }
        // Tab into the list opens the card on its row, and Tab out hides it.
        self.sync_follow_cursor_card(window, cx);
    }

    fn login_handle(&self, control: LoginControl) -> &FocusHandle {
        self.login_focus
            .iter()
            .find(|(candidate, _)| *candidate == control)
            .map(|(_, handle)| handle)
            .unwrap_or(&self.screen_focus)
    }

    /// The login card's controls for the branch on screen.
    fn login_stops_now(&self) -> Vec<LoginControl> {
        login_stops(
            self.login_method,
            !self.settings.twitch_client_id.trim().is_empty(),
            self.device_login.is_some(),
        )
    }

    fn login_stop_handles(&self) -> Vec<FocusHandle> {
        self.login_stops_now()
            .iter()
            .map(|control| self.login_handle(*control).clone())
            .collect()
    }

    /// The stop an open dialog has to give the keyboard back to.
    fn current_focus_stop(&self, window: &Window) -> FocusStop {
        if let Some(control) = self.focused_player_control(window) {
            return FocusStop::Player(control);
        }
        if self.quality_toggle_focus.is_focused(window) {
            return FocusStop::QualityToggle;
        }
        if let Some((control, _)) = self
            .shell_focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
        {
            return FocusStop::Shell(*control);
        }
        FocusStop::Field
    }

    fn restore_focus(&self, window: &mut Window) {
        match self.focus_return {
            FocusStop::Player(control) => self.player_bar_handle(control).focus(window),
            FocusStop::QualityToggle => self.quality_toggle_focus.focus(window),
            FocusStop::Shell(control) => self.shell_handle(control).focus(window),
            FocusStop::Field | FocusStop::Chip(_) | FocusStop::Followed => {
                self.focus_handle.focus(window)
            }
        }
    }

    /// Tab inside an open dialog. The list is the dialog's own stops, so focus
    /// can never reach the shell behind it.
    fn advance_dialog_focus(
        &mut self,
        handles: &[FocusHandle],
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = handles.iter().position(|handle| handle.is_focused(window));
        if let Some(index) = modals::step(handles.len(), current, back) {
            handles[index].focus(window);
            cx.notify();
        }
    }

    /// Run the action behind one bar control. Every control the bar can paint
    /// has a case here, so a focused control always does something.
    fn activate_player_control(
        &mut self,
        control: PlayerBarControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match control {
            PlayerBarControl::Pause => self.toggle_pause(cx),
            PlayerBarControl::GoLive => self.jump_to_live(cx),
            PlayerBarControl::BackToLive => self.live_seek_back(cx),
            PlayerBarControl::SeekBack => self.nudge_seek(-10.0, cx),
            PlayerBarControl::SeekForward => self.nudge_seek(10.0, cx),
            PlayerBarControl::Speed => self.cycle_vod_speed(cx),
            PlayerBarControl::SkipMuted => self.toggle_skip_muted(cx),
            PlayerBarControl::Replay => self.toggle_vod_chat(cx),
            PlayerBarControl::Mute => self.toggle_mute(cx),
            PlayerBarControl::Sleep => self.cycle_sleep_timer(cx),
            PlayerBarControl::SleepOff => self.cancel_sleep_timer(cx),
            PlayerBarControl::Fullscreen => self.toggle_fullscreen(window, cx),
            PlayerBarControl::Fill => self.toggle_fill_window(window, cx),
            PlayerBarControl::Chat => self.toggle_fullscreen_chat(cx),
        }
    }

    /// The rows the drawer shows, in paint order: the automatic pick, then the
    /// renditions from the highest down.
    fn quality_ids(&self) -> Vec<String> {
        let mut ids = vec![quality_drawer::BEST_AVAILABLE.to_string()];
        if let Some(session) = self.session.as_ref() {
            ids.extend(session.quality_chips().iter().map(|(id, _)| id.clone()));
        }
        ids
    }

    fn focus_quality_cursor(&self, window: &mut Window) {
        if let Some(handle) = self.quality_focus.get(self.quality_cursor) {
            handle.focus(window);
        }
    }

    /// Open or close the drawer from its button. Opening puts the cursor on the
    /// rendition that is playing; closing hands the keyboard back to the button.
    fn toggle_quality_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quality_open {
            self.close_quality_drawer(window, cx);
            return;
        }
        let Some(selected) = self
            .session
            .as_ref()
            .map(|session| session.selected.clone())
        else {
            return;
        };
        // The cursor opens on the automatic row while it is the active choice,
        // and on the playing rendition once a rendition was picked.
        let opening = if self.quality_auto() {
            quality_drawer::BEST_AVAILABLE.to_string()
        } else {
            selected
        };
        self.quality_cursor =
            quality_drawer::opening_cursor(&self.quality_ids(), Some(opening.as_str()));
        let count = self.quality_ids().len();
        while self.quality_focus.len() < count {
            self.quality_focus.push(cx.focus_handle());
        }
        self.set_quality_open(true, cx);
        self.stats_open = false;
        self.focus_quality_cursor(window);
        cx.notify();
    }

    fn close_quality_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_quality_open(false, cx);
        self.quality_toggle_focus.focus(window);
        cx.notify();
    }

    fn move_quality_cursor(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.quality_cursor =
            quality_drawer::step(self.quality_ids().len(), self.quality_cursor, back);
        self.focus_quality_cursor(window);
        cx.notify();
    }

    fn choose_quality_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.quality_ids().get(self.quality_cursor).cloned() {
            if id == quality_drawer::BEST_AVAILABLE {
                self.choose_best_available(cx);
            } else {
                self.select_quality(id, cx);
            }
        }
        self.focus_quality_cursor(window);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Tab is the one key the field hands back to the shell, so focus can
        // leave it in both directions without a mouse.
        if let channel_field::FieldRoute::Leave { back } =
            channel_field::route(&event.keystroke.key, event.keystroke.modifiers.shift)
        {
            self.step_keyboard_focus(back, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.login_open || self.settings_open {
            return;
        }
        let keystroke = &event.keystroke;

        if keystroke.key.eq_ignore_ascii_case("f11") {
            self.toggle_fullscreen(window, cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key.eq_ignore_ascii_case("f12") {
            self.toggle_fill_window(window, cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key.eq_ignore_ascii_case("f1") {
            self.open_shortcuts(window, cx);
            cx.stop_propagation();
            return;
        }

        if keystroke.modifiers.control {
            match keystroke.key.to_ascii_lowercase().as_str() {
                "a" => self.select_channel_all(),
                "c" => {
                    // The field keeps its copy while it holds a selection.
                    // Otherwise Ctrl+C copies the message a click made current,
                    // or the newest one when nothing was clicked.
                    if !self.copy_channel_selection(cx, false) {
                        self.copy_focused_chat_message(cx);
                    }
                }
                "x" => {
                    self.copy_channel_selection(cx, true);
                    self.queue_channel_search(cx);
                }
                "v" => {
                    self.paste_channel(cx);
                    self.queue_channel_search(cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // Esc clears the highlight first: the query and the popup stay, and
        // the field keeps every typed key. A second Esc closes the dropdown,
        // so a third reaches the field reset below.
        if self.channel_search_open && keystroke.key.eq_ignore_ascii_case("escape") {
            if self.channel_search_highlight.active() {
                self.channel_search_highlight.clear();
                self.focus_handle.focus(window);
                self.sync_channel_search_window(cx);
            } else {
                self.close_channel_search(cx);
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }

        // The search's arrows and Enter belong to the channel field. They used
        // to run on any keystroke while the query had results, so a focused
        // control never saw them: with the drawer open, Down stepped the search
        // highlight instead of the rendition cursor.
        if self.focus_handle.is_focused(window) && !self.channel_search.is_empty() {
            match keystroke.key.to_ascii_lowercase().as_str() {
                "down" | "up" => {
                    self.channel_search_highlight.step(
                        keystroke.key.eq_ignore_ascii_case("up"),
                        self.channel_search.len(),
                    );
                    self.sync_channel_search_window(cx);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "enter" if !self.channel_search_busy => {
                    if let Some(login) = self
                        .channel_search
                        .get(self.channel_search_highlight.index())
                        .map(|hit| hit.login.clone())
                    {
                        self.watch_channel(login, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                _ => {}
            }
        }

        let select = keystroke.modifiers.shift;
        match keystroke.key.to_ascii_lowercase().as_str() {
            "left" => self.move_channel_caret(self.channel_caret.saturating_sub(1), select, cx),
            "right" => self.move_channel_caret(self.channel_caret + 1, select, cx),
            "home" => self.move_channel_caret(0, select, cx),
            "end" => self.move_channel_caret(self.channel_char_count(), select, cx),
            "backspace" => {
                if self.delete_channel_backward() {
                    self.queue_channel_search(cx);
                    cx.notify();
                }
            }
            "delete" => {
                if self.delete_channel_forward() {
                    self.queue_channel_search(cx);
                    cx.notify();
                }
            }
            "enter" => self.commit(window, cx),
            "escape" => {
                if self.fill_window {
                    self.toggle_fill_window(window, cx);
                } else if self.fullscreen {
                    self.toggle_fullscreen(window, cx);
                } else if self.quality_open || self.stats_open {
                    self.set_quality_open(false, cx);
                    self.stats_open = false;
                    cx.notify();
                } else {
                    let saved = self.settings.channel.clone();
                    self.set_channel_input(saved);
                    cx.notify();
                }
            }
            _ => {
                if keystroke.modifiers.alt || keystroke.modifiers.platform {
                    return;
                }

                let Some(text) = keystroke.key_char.as_deref() else {
                    return;
                };
                if !channel_field::accepts_text(text) {
                    return;
                }
                if self.insert_channel_text(text) {
                    self.queue_channel_search(cx);
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    /// True while a text field owns the keyboard, so transport keys stay with it.
    fn text_field_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window) || self.chat_focus.is_focused(window)
    }

    fn on_global_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.vod_resume_prompt.is_some() {
            let keystroke = &event.keystroke;
            match keystroke.key.as_str() {
                "escape" => self.choose_vod_resume(false, cx),
                "enter" => {
                    let resume = self
                        .vod_resume_prompt
                        .as_ref()
                        .is_some_and(|prompt| !prompt.start_over);
                    self.choose_vod_resume(resume, cx);
                }
                "tab" => {
                    if let Some(prompt) = self.vod_resume_prompt.as_mut() {
                        prompt.start_over = !prompt.start_over;
                        cx.notify();
                    }
                }
                "left" | "right" => {
                    if let Some(prompt) = self.vod_resume_prompt.as_mut() {
                        prompt.start_over = keystroke.key == "left";
                        cx.notify();
                    }
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        if self.confirm.is_some() {
            match event.keystroke.key.as_str() {
                "escape" => self.cancel_confirmation(cx),
                "tab" => {
                    let handles = self.confirm_focus.clone();
                    self.advance_dialog_focus(&handles, event.keystroke.modifiers.shift, window, cx)
                }
                "enter" => {
                    if self.confirm_focus[1].is_focused(window) {
                        self.confirm_pending(cx);
                    } else {
                        self.cancel_confirmation(cx);
                    }
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        // The shortcut panel is a plain list, so it holds the keyboard: F1 or
        // Esc puts it away and every other key is swallowed.
        if self.shortcuts_open {
            if event.keystroke.key.eq_ignore_ascii_case("f1")
                || event.keystroke.key.eq_ignore_ascii_case("escape")
            {
                self.close_shortcuts(window, cx);
            }
            cx.stop_propagation();
            return;
        }

        // The sheet traps the keyboard while it is up: nothing behind it takes
        // a transport or panel key, and Esc is the way out.
        if self.settings_open {
            let keystroke = &event.keystroke;
            match keystroke.key.as_str() {
                "escape" => self.close_settings(window, cx),
                "tab" => self.advance_settings_focus(keystroke.modifiers.shift, window, cx),
                "left" | "right" | "home" | "end" => self.adjust_settings_slider(
                    keystroke.key.as_str(),
                    keystroke.modifiers.shift,
                    window,
                    cx,
                ),
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        if self.login_open {
            let keystroke = &event.keystroke;
            match keystroke.key.as_str() {
                "escape" => self.close_login(window, cx),
                "tab" => {
                    let handles = self.login_stop_handles();
                    self.advance_dialog_focus(&handles, event.keystroke.modifiers.shift, window, cx)
                }
                "left" | "right" => {
                    if self.login_handle(LoginControl::Method).is_focused(window)
                        && let Some(method) =
                            login_method_step(self.login_method, keystroke.key.as_str())
                    {
                        self.set_login_method(method, cx);
                        self.login_handle(LoginControl::Method).focus(window);
                        cx.notify();
                    }
                }
                "enter" => {
                    // A focused control turns Enter into its own click. The tab
                    // group has no action of its own, so Enter there runs the
                    // card's main action for the tab in view.
                    if self.login_handle(LoginControl::Method).is_focused(window) {
                        self.submit_login(window, cx);
                    }
                }
                "backspace" => {
                    if self.login_has_field() && self.active_login_field().pop().is_some() {
                        self.login_error = false;
                        cx.notify();
                    }
                }
                _ => {
                    if keystroke.modifiers.control && keystroke.key.eq_ignore_ascii_case("v") {
                        self.paste_login(cx);
                    } else if self.login_has_field()
                        && !keystroke.modifiers.control
                        && !keystroke.modifiers.alt
                        && !keystroke.modifiers.platform
                        && let Some(text) = keystroke.key_char.as_deref()
                    {
                        let max = self.login_field_max();
                        for ch in text.chars() {
                            if !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') {
                                continue;
                            }
                            if self.active_login_field().chars().count() >= max {
                                break;
                            }
                            self.active_login_field().push(ch);
                        }
                        self.login_error = false;
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        // The quick switcher holds every key while it is up, so no transport or
        // panel key runs behind it and Esc is always the way out.
        if self.switcher_open {
            self.on_switcher_key(event, window, cx);
            cx.stop_propagation();
            return;
        }

        // A focused bar control, drawer chip, or the quality button owns Enter,
        // Space, Tab, and its own arrows. The dialogs returned above, so this
        // only runs in the shell.
        let focused = &event.keystroke;
        if let Some(control) = self.focused_player_control(window) {
            if player_bar_keys::activates(&focused.key) {
                self.activate_player_control(control, window, cx);
                cx.stop_propagation();
                return;
            }
            if focused.key.eq_ignore_ascii_case("tab") {
                self.step_keyboard_focus(focused.modifiers.shift, window, cx);
                cx.stop_propagation();
                return;
            }
            if focused.key.eq_ignore_ascii_case("escape") {
                if self.quality_open {
                    self.close_quality_drawer(window, cx);
                } else {
                    self.focus_handle.focus(window);
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
        }
        if self.quality_toggle_focus.is_focused(window) {
            if self.quality_open {
                // The drawer owns the keyboard while it is open. The press that
                // opened it lands on this button, so hand the keyboard back
                // before the key is read, and Enter chooses instead of closing.
                self.focus_quality_cursor(window);
            } else if quality_drawer::opens(&focused.key) {
                self.toggle_quality_drawer(window, cx);
                cx.stop_propagation();
                return;
            }
            if focused.key.eq_ignore_ascii_case("tab") {
                self.step_keyboard_focus(focused.modifiers.shift, window, cx);
                cx.stop_propagation();
                return;
            }
        }
        // The same press can leave the keyboard on another bar control; while
        // the drawer is open and no field is typing, the first key takes it.
        if self.quality_open
            && !self.focus_handle.is_focused(window)
            && !self.chat_focus.is_focused(window)
            && !self
                .quality_focus
                .iter()
                .any(|handle| handle.is_focused(window))
        {
            self.focus_quality_cursor(window);
            cx.notify();
        }
        if self.quality_open
            && let Some(index) = self
                .quality_focus
                .iter()
                .position(|handle| handle.is_focused(window))
        {
            self.quality_cursor = index;
            let action = if quality_drawer::opens(&focused.key) {
                quality_drawer::DrawerKey::Choose
            } else {
                quality_drawer::key(&focused.key)
            };
            let handled = match action {
                quality_drawer::DrawerKey::Previous => {
                    self.move_quality_cursor(true, window, cx);
                    true
                }
                quality_drawer::DrawerKey::Next => {
                    self.move_quality_cursor(false, window, cx);
                    true
                }
                quality_drawer::DrawerKey::Choose => {
                    self.choose_quality_cursor(window, cx);
                    true
                }
                quality_drawer::DrawerKey::Close => {
                    self.close_quality_drawer(window, cx);
                    true
                }
                quality_drawer::DrawerKey::Ignore if focused.key.eq_ignore_ascii_case("tab") => {
                    self.step_keyboard_focus(focused.modifiers.shift, window, cx);
                    true
                }
                quality_drawer::DrawerKey::Ignore => false,
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }

        // The followed list keeps its own arrows, but Tab belongs to the shell
        // order, so a viewer can leave it without a mouse.
        if self.follow_focus.is_focused(window) && focused.key.eq_ignore_ascii_case("tab") {
            self.step_keyboard_focus(focused.modifiers.shift, window, cx);
            cx.stop_propagation();
            return;
        }

        // An open keyboard menu owns its four keys. It sits in a non-activating
        // window, so focus never left the followed list, and Escape hands the
        // keyboard straight back to it. A pointer menu keeps only Escape, as it
        // always did.
        if self.follow_menu {
            let overrides = self.follow_menu_login.as_deref().is_some_and(|login| {
                self.settings
                    .channel_prefs
                    .contains_key(&spectate_store::channel_key(login))
            });
            let len = follow_menu_keys::entries(overrides);
            match event.keystroke.key.to_ascii_lowercase().as_str() {
                "escape" => {
                    let keyboard = self.follow_menu_entry.is_some();
                    self.close_follow_menu(cx);
                    if keyboard {
                        self.focus_followed(window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "up" | "down" if self.follow_menu_entry.is_some() => {
                    let current = self.follow_menu_entry.unwrap_or(0);
                    let next = follow_menu_keys::step(
                        len,
                        current,
                        event.keystroke.key.eq_ignore_ascii_case("up"),
                    );
                    self.follow_menu_entry = Some(next);
                    if let Some(handle) = self.follow_menu_window.as_ref() {
                        let _ = handle.update(cx, |view, _, cx| {
                            if view.select(Some(next)) {
                                cx.notify();
                            }
                        });
                    }
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "enter" if self.follow_menu_entry.is_some() => {
                    if let (Some(login), Some(index)) =
                        (self.follow_menu_login.clone(), self.follow_menu_entry)
                    {
                        match follow_menu_keys::entry(index, overrides) {
                            Some(follow_menu_keys::Entry::Favorite) => {
                                self.toggle_favorite(&login, cx)
                            }
                            Some(follow_menu_keys::Entry::Vods) => {
                                self.open_vods_from_menu(&login, cx)
                            }
                            Some(follow_menu_keys::Entry::Reset) => {
                                self.reset_channel_prefs(&login, cx)
                            }
                            None => {}
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        let keystroke = &event.keystroke;
        let text_field_focused = self.text_field_focused(window);
        // The switcher is one chord away from anywhere in the shell, including
        // a focused player control. Nothing else binds Ctrl+F.
        if keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && (keystroke.key.eq_ignore_ascii_case("k") || keystroke.key.eq_ignore_ascii_case("f"))
        {
            self.open_switcher(window, cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key.eq_ignore_ascii_case("f1") {
            self.open_shortcuts(window, cx);
            cx.stop_propagation();
        } else if keystroke.key.eq_ignore_ascii_case("f11") {
            self.toggle_fullscreen(window, cx);
            cx.stop_propagation();
        } else if keystroke.key.eq_ignore_ascii_case("f12")
            || (keystroke.key == "escape" && self.fill_window)
        {
            self.toggle_fill_window(window, cx);
            cx.stop_propagation();
        } else if keystroke.key == "escape" && self.quality_open {
            self.close_quality_drawer(window, cx);
            cx.stop_propagation();
        } else if keystroke.key == "escape" && self.fullscreen {
            self.toggle_fullscreen(window, cx);
            cx.stop_propagation();
        } else if keystroke.key.eq_ignore_ascii_case("tab")
            && self.auth.is_some()
            && !self.followed.is_empty()
            && !self.follow_menu
            && self.vod_menu.is_none()
            && !self.quality_open
        {
            // Tab hands the keyboard to the followed list, whose own handler
            // then owns the arrows.
            self.focus_followed(window, cx);
            cx.stop_propagation();
        } else if !self.follow_menu
            && self.vod_menu.is_none()
            && !self.quality_open
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && !self.focus_handle.is_focused(window)
            && !self.channel_search_open
            && !self.chat_focus.is_focused(window)
            && let Some(action) = panel_action(&keystroke.key)
        {
            match action {
                PanelAction::Chat => {
                    if !self.vods_open && (self.current_vod.is_none() || self.settings.vod_chat) {
                        if self.fullscreen {
                            self.toggle_fullscreen_chat(cx);
                        } else {
                            self.toggle_chat(cx);
                        }
                    }
                }
                PanelAction::Fill => self.toggle_fill_window(window, cx),
                PanelAction::Stats => self.toggle_stats(cx),
            }
            cx.stop_propagation();
        } else if !self.follow_menu
            && self.vod_menu.is_none()
            && !self.quality_open
            && !self.channel_search_open
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && !text_field_focused
            && let Some(step) = channel_step(&keystroke.key)
        {
            // `[` and `]` move to the previous and next followed channel that
            // is live, in the order the sidebar shows them.
            let live: Vec<String> = self
                .followed
                .iter()
                .filter(|channel| channel.live)
                .map(|channel| channel.login.clone())
                .collect();
            if let Some(login) = live_neighbour(&live, self.playing_channel.as_deref(), step) {
                let login = login.to_string();
                self.play_followed(login, cx);
                cx.stop_propagation();
            }
        } else if self.volume_focus.is_focused(window)
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && let Some(target) = volume_end(&keystroke.key)
        {
            self.set_volume(target, cx);
            cx.stop_propagation();
        } else if self.mpv.is_some()
            && !self.follow_menu
            && self.vod_menu.is_none()
            && !self.quality_open
            && !self.stats_open
            && !self.vods_open
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && !text_field_focused
            && let Some(action) = transport_action_for(
                &keystroke.key,
                keystroke.modifiers.shift,
                text_field_focused,
            )
        {
            match action {
                TransportAction::TogglePause => {
                    self.toggle_pause(cx);
                    if keystroke.key == " " || keystroke.key.eq_ignore_ascii_case("space") {
                        self.note_space_pause(cx);
                    }
                }
                TransportAction::Seek(delta) => {
                    if self.current_vod.is_some() {
                        self.nudge_seek(delta, cx);
                    }
                }
                TransportAction::Volume(delta) => {
                    let volume = if self.muted {
                        self.last_volume
                    } else {
                        self.mpv
                            .as_ref()
                            .and_then(|mpv| mpv.stats().volume)
                            .unwrap_or(self.last_volume)
                    };
                    self.set_volume((volume + delta).clamp(0.0, MAX_VOLUME), cx);
                }
                TransportAction::ToggleMute => self.toggle_mute(cx),
            }
            cx.stop_propagation();
        }
    }

    /// The live uptime label, read from the wall clock at paint time so the
    /// tick only has to announce that it changed.
    fn stream_uptime_label(&self) -> Option<String> {
        let info = self.stream_info.as_ref()?;
        let now = unix_now()?;
        stream_uptime_seconds(info, now).map(format_uptime)
    }

    /// The cursor's row in the followed list. A favourite toggle re-sorts the
    /// list under the cursor, so the row is found again from its login.
    fn follow_cursor_index(&self) -> Option<usize> {
        let cursor = self.follow_cursor.as_deref()?;
        self.followed
            .iter()
            .position(|channel| channel.login == cursor)
    }

    /// The window-space top of one followed row, so a keyboard menu or card
    /// sits where the pointer would put it. The uniform list keeps the measured
    /// row height and the scroll offset between paints.
    fn follow_row_top(&self, index: usize) -> f32 {
        let state = self.follow_scroll.0.borrow();
        let row = state
            .last_item_size
            .map(|size| f32::from(size.item.height))
            .unwrap_or(40.0);
        f32::from(state.base_handle.bounds().origin.y + state.base_handle.offset().y)
            + index as f32 * row
    }

    /// Show the hover card on the row the keyboard is on, and hide it when the
    /// list no longer has the keyboard. It reuses the hover card and its
    /// placement, so the pointer and the keyboard show the same thing.
    fn sync_follow_cursor_card(&mut self, window: &Window, cx: &mut Context<Self>) {
        let index = self.follow_cursor_index();
        let live = index.is_some_and(|index| self.followed[index].live);
        if !follow_card_keys::shows(
            self.follow_focus.is_focused(window),
            index,
            live,
            self.follow_menu,
        ) {
            // Only the card this rule opened is dropped. A pointer hover that
            // is still waiting to promote keeps its own state.
            if self.follow_card.is_some() {
                self.follow_hover = None;
                self.close_follow_card(cx);
                cx.notify();
            }
            return;
        }
        let Some(index) = index else {
            return;
        };
        let login = self.followed[index].login.clone();
        if self
            .follow_hover
            .as_ref()
            .is_some_and(|hover| hover.login == login)
            && self.follow_card.is_some()
        {
            return;
        }
        let y = self.follow_row_top(index);
        // `shown` marks this as the open card, so the poll's preview loader and
        // its image update treat it the same as the hover path.
        self.follow_hover = Some(FollowHover {
            login,
            y,
            since: Instant::now(),
            shown: true,
        });
        if let Some((key, url)) = self.hovered_preview() {
            self.ensure_image(key, url, cx);
        }
        let channel = self.followed[index].clone();
        self.open_follow_card(&channel, y, cx);
    }

    /// Hand the keyboard to the followed list. The cursor starts on the
    /// channel the shell is playing, so the arrows move from there.
    fn focus_followed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.follow_cursor_index().is_none() {
            let playing = self.playing_channel.clone();
            let start = self
                .followed
                .iter()
                .position(|channel| Some(&channel.login) == playing.as_ref())
                .unwrap_or(0);
            self.follow_cursor = self
                .followed
                .get(start)
                .map(|channel| channel.login.clone());
        }
        self.follow_focus.focus(window);
        if let Some(index) = self.follow_cursor_index() {
            self.follow_scroll
                .scroll_to_item(index, ScrollStrategy::Center);
        }
        self.sync_follow_cursor_card(window, cx);
        cx.notify();
    }

    fn move_follow_cursor(&mut self, delta: isize, window: &Window, cx: &mut Context<Self>) {
        let Some(index) = next_follow_index(self.follow_cursor_index(), delta, self.followed.len())
        else {
            return;
        };
        self.follow_cursor = Some(self.followed[index].login.clone());
        self.follow_scroll
            .scroll_to_item(index, ScrollStrategy::Center);
        self.sync_follow_cursor_card(window, cx);
        cx.notify();
    }

    /// The keys the followed list owns once it has the keyboard. The arrows
    /// move its cursor instead of the volume, Enter opens the row the way a
    /// click does, and Shift+F10 or the menu key opens the row's menu on its
    /// first entry.
    fn on_follow_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The open menu owns the arrows and Escape, so the list must not move
        // behind it. Its keys are handled by the shell's handler above it.
        if self.follow_menu {
            return;
        }
        let keystroke = &event.keystroke;
        let context_menu = follow_menu_keys::opens(&keystroke.key, keystroke.modifiers.shift);
        if keystroke.key.eq_ignore_ascii_case("up") {
            self.move_follow_cursor(-1, window, cx);
            cx.stop_propagation();
        } else if keystroke.key.eq_ignore_ascii_case("down") {
            self.move_follow_cursor(1, window, cx);
            cx.stop_propagation();
        } else if keystroke.key.eq_ignore_ascii_case("enter") {
            if let Some(index) = self.follow_cursor_index() {
                let login = self.followed[index].login.clone();
                let live = self.followed[index].live;
                if live {
                    self.play_followed(login, cx);
                } else {
                    self.open_vods_for(login, cx);
                }
                cx.stop_propagation();
            }
        } else if context_menu {
            if let Some(index) = self.follow_cursor_index() {
                let login = self.followed[index].login.clone();
                let name = self.followed[index].name.clone();
                let y = self.follow_row_top(index);
                self.open_follow_menu(&login, &name, y, Some(0), window, cx);
                cx.stop_propagation();
            }
        } else if keystroke.key.eq_ignore_ascii_case("escape") {
            self.follow_cursor = None;
            self.focus_handle.focus(window);
            self.sync_follow_cursor_card(window, cx);
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn on_titlebar_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_drag = None;
        self.pending_drag = None;
        self.move_requested_at = None;
        if event.click_count >= 2 {
            // The system also toggles maximize on a caption double click, so
            // consume this one to keep it from toggling twice.
            win32::disarm_move_timer_guard();
            if let Some(hwnd) = self.hwnd {
                win32::toggle_maximize(hwnd);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // A caption press starts the shell's move loop. Pause GPUI's repaint
        // timer for that loop so the drag can follow the mouse at the display
        // rate; a resize never arms this.
        win32::arm_move_timer_guard();
        if let (Some(hwnd), Some(cursor)) = (self.hwnd, win32::cursor_position())
            && let Some(origin) = win32::window_origin(hwnd)
        {
            self.pending_drag = Some((origin.0, origin.1, cursor.0, cursor.1));
        }
    }

    fn end_titlebar_drag(&mut self, _: &MouseUpEvent, _: &mut Window, _cx: &mut Context<Self>) {
        win32::disarm_move_timer_guard();
        self.window_drag = None;
        self.pending_drag = None;
        self.move_requested_at = None;
    }

    fn on_mouse_move(
        &mut self,
        _event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((win_x, win_y, cursor_x, cursor_y)) = self.pending_drag {
            if !win32::left_button_down() {
                win32::disarm_move_timer_guard();
                self.pending_drag = None;
                self.move_requested_at = None;
            } else if let Some(requested) = self.move_requested_at {
                let moved = self
                    .hwnd
                    .and_then(win32::window_origin)
                    .is_some_and(|origin| origin != (win_x, win_y));
                if moved {
                    // Windows owns the drag now.
                    self.pending_drag = None;
                    self.move_requested_at = None;
                } else if requested.elapsed() > Duration::from_millis(120) {
                    // The shell refused its move loop, so drag it ourselves.
                    // There is no GPUI move timer on this path.
                    win32::disarm_move_timer_guard();
                    self.pending_drag = None;
                    self.move_requested_at = None;
                    self.window_drag = Some((win_x, win_y, cursor_x, cursor_y));
                }
            } else if let Some(hwnd) = self.hwnd {
                // Refresh the arm at the moment the loop is requested; a long
                // hold before the first move must still pause the timer.
                win32::arm_move_timer_guard();
                win32::post_move_loop(hwnd);
                self.move_requested_at = Some(Instant::now());
            }
        }
        if let Some((win_x, win_y, cursor_x, cursor_y)) = self.window_drag {
            if win32::left_button_down() {
                if let (Some(hwnd), Some(cursor)) = (self.hwnd, win32::cursor_position()) {
                    win32::move_window(
                        hwnd,
                        win_x + cursor.0 - cursor_x,
                        win_y + cursor.1 - cursor_y,
                    );
                }
            } else {
                self.window_drag = None;
            }
        }
        self.last_mouse_move = Instant::now();
        if self.video_fills_window() && !self.controls_visible {
            self.set_controls_visible(true, cx);
        }
    }

    /// True when the video takes the whole window: real fullscreen or the
    /// windowed fill. Both hide the top bar, sidebar, chat, and the info stack.
    fn video_fills_window(&self) -> bool {
        self.fullscreen || self.fill_window
    }

    fn fill_chrome_height(&self) -> f32 {
        if self.mpv.is_some() {
            PLAYER_BAR_HEIGHT
        } else {
            0.0
        }
    }

    fn fill_progress(&self) -> f32 {
        if self.fullscreen {
            1.0
        } else {
            self.fill_amount.clamp(0.0, 1.0)
        }
    }

    /// Keep the GPUI rows and the mpv child on the same bottom edge. The
    /// values stay fractional here so the chrome follows the frame clock; the
    /// native child rounds only when it applies its physical rectangle.
    fn bottom_margin(&self, fill: f32) -> f32 {
        let visible = 1.0 - fill;
        let chrome = self.fill_chrome_height() * self.controls_amount.clamp(0.0, 1.0);
        let height = f32::from(self.window_bounds.size.height);
        let channel = self.channel_bar_height_for(height) * visible;
        let tags = self.tags_height_for(height) * visible;
        chrome + channel + tags
    }

    fn set_controls_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.controls_visible == visible {
            return;
        }
        self.controls_visible = visible;
        if visible {
            self.last_mouse_move = Instant::now();
        }
        self.animate_controls(cx);
    }

    /// Slide the bottom chrome and the video together in fill mode. The player
    /// bar lives in the chrome, and the spacer above it is the exact height the
    /// video gives up, so both move on the same amount.
    fn animate_controls(&mut self, cx: &mut Context<Self>) {
        let from = self.controls_amount;
        let to = if self.controls_visible { 1.0 } else { 0.0 };
        if (from - to).abs() < 0.001 {
            self.controls_amount = to;
            self.controls_anim = None;
            self.fit_video();
            cx.notify();
            return;
        }

        // Advance on the painted frame clock with the rest of the shell. A
        // separate 16 ms timer landed every other vsync and moved the bar and
        // video in a different frame from the panels.
        self.controls_anim = Some((Instant::now(), from));
        self.fit_video();
        cx.notify();
    }

    /// Start a fill transition from the current amount toward the new mode.
    /// `render` advances it once per painted frame; a 16 ms executor timer
    /// landed every other vsync and turned the middle of the curve into a few
    /// large jumps.
    ///
    /// The normal tree stays rendered throughout, so the bar and info are the
    /// same elements at both ends and nothing pops when the mode changes.
    fn animate_fill(&mut self, cx: &mut Context<Self>) {
        let from = self.fill_amount.clamp(0.0, 1.0);
        let to = if self.fill_window { 1.0 } else { 0.0 };
        if (from - to).abs() < 0.001 {
            self.fill_amount = to;
            self.fill_anim = None;
            self.fit_video();
            cx.notify();
            return;
        }

        self.fill_anim = Some((Instant::now(), from));
        self.fit_video();
        cx.notify();
    }

    fn toggle_fill_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_channel_search(cx);
        if self.fullscreen {
            // GPUI restores the style saved on entering fullscreen, which
            // brings the hint bits back; the window procedure clears them
            // when that style change lands.
            win32::request_obs_hint_clear();
            window.toggle_fullscreen();
            self.fullscreen = false;
        }
        self.fill_window = !self.fill_window;
        self.follow_hover = None;
        self.close_follow_card(cx);
        self.close_scrub_preview(cx);
        if self.fill_window {
            self.controls_anim = None;
            self.controls_amount = 1.0;
            self.controls_visible = true;
        } else {
            // The bar may be hidden after the idle delay. Bring it back on the
            // same clock as the exit; snapping it visible here would drop the
            // video by a full chrome height before the first frame.
            self.set_controls_visible(true, cx);
        }
        self.last_mouse_move = Instant::now();
        if self.fill_window {
            self.screen_focus.focus(window);
        } else {
            self.focus_handle.focus(window);
        }
        tracing::info!(fill_window = self.fill_window, "window fill toggled");
        self.animate_fill(cx);
    }

    fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_channel_search(cx);
        self.fill_window = false;
        let entering = !self.fullscreen;
        if entering {
            let normal_chat = self.chat_visible_for(f32::from(self.window_bounds.size.width));
            self.fullscreen_chat = normal_chat;
        }
        self.fullscreen = entering;
        if entering {
            // GPUI applies the fullscreen style on a deferred task. Set the
            // hint before that, so OBS's fullscreen detector never sees the
            // window without it.
            if let Some(hwnd) = self.hwnd {
                win32::mark_obs_fullscreen(hwnd);
            }
        } else {
            // GPUI restores the style saved on entering, which brings the
            // hint bits back. The window procedure clears them when that
            // style change lands.
            win32::request_obs_hint_clear();
        }
        window.toggle_fullscreen();
        self.fill_anim = None;
        self.fill_amount = if entering { 1.0 } else { 0.0 };
        self.follow_hover = None;
        self.close_follow_card(cx);
        self.close_scrub_preview(cx);
        self.controls_anim = None;
        self.controls_amount = 1.0;
        self.controls_visible = true;
        self.last_mouse_move = Instant::now();
        if entering {
            self.screen_focus.focus(window);
        } else {
            self.focus_handle.focus(window);
        }
        tracing::info!(fullscreen = self.fullscreen, "fullscreen toggled");
        self.fit_video();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            this.update(cx, |this, _| this.fit_video()).ok();
        })
        .detach();
        cx.notify();
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let channel = match spectate_twitch::normalize_channel(&self.channel_input) {
            Ok(channel) => channel,
            Err(_) => {
                let message = channel_validation_message(&self.channel_input)
                    .unwrap_or("Enter a channel name.");
                self.channel_error = Some(SharedString::from(message));
                self.status = SharedString::from(message);
                self.status_is_error = true;
                cx.notify();
                return;
            }
        };

        self.watch_channel(channel, cx);
        // Playback is the player's now, so space pauses without a click and
        // the channel field keeps every printable key once it is clicked.
        self.screen_focus.focus(window);
    }

    fn watch_channel(&mut self, channel: String, cx: &mut Context<Self>) {
        self.set_channel_input(channel.clone());
        self.close_channel_search(cx);
        self.settings.channel = channel.clone();
        // The store write serializes the settings, writes a temp file, fsyncs
        // it, and renames. Queue it for the debounced writer instead of
        // running that inside the click.
        self.persist_settings("channel");

        tracing::info!(channel = %channel, "watching channel");
        self.failure = None;
        self.status = SharedString::from(format!("Resolving {channel}..."));
        self.status_is_error = false;
        self.stop_playback(cx);
        // A new channel must not pause at the old deadline.
        self.sleep_timer.channel_switched();
        self.session = None;
        // A channel switch is a fresh session, not a retry of the old one.
        self.recovery_backoff.reset();
        self.recover_at = None;
        self.recovery_resume_pending = false;
        self.stop_chat(cx);
        self.set_vods_open(false);
        self.vods_loading = false;
        self.vods_generation += 1;
        self.fit_video();
        self.close_quality_now();
        self.stats_open = false;
        self.start_resolve(channel, cx);
        cx.notify();
    }

    fn play_followed(&mut self, channel: String, cx: &mut Context<Self>) {
        self.follow_hover = None;
        self.close_follow_card(cx);
        self.watch_channel(channel, cx);
    }

    /// A VOD opened from a list. A saved playhead asks one question first;
    /// every other VOD starts right away.
    fn play_vod(&mut self, vod: Vod, cx: &mut Context<Self>) {
        if self.vod_resume_prompt.is_none()
            && self.vod_start_over.as_deref() != Some(vod.id.as_str())
            && let Some(position) = resume_position(
                vod.length_seconds,
                self.settings.vod_positions.get(&vod.id).copied(),
                self.settings.vod_resume,
            )
        {
            self.vod_resume_prompt = Some(VodResumePrompt {
                vod,
                position,
                start_over: false,
            });
            cx.notify();
            return;
        }
        self.start_vod(vod, cx);
    }

    /// Finish the resume question. Start over is remembered for the session
    /// that is about to begin, so its playhead is not restored.
    fn choose_vod_resume(&mut self, resume: bool, cx: &mut Context<Self>) {
        let Some(prompt) = self.vod_resume_prompt.take() else {
            return;
        };
        if !resume {
            self.vod_start_over = Some(prompt.vod.id.clone());
        }
        self.start_vod(prompt.vod, cx);
    }

    fn start_vod(&mut self, vod: Vod, cx: &mut Context<Self>) {
        let channel = if self.vods_channel.is_empty() {
            self.playing_channel
                .clone()
                .unwrap_or_else(|| self.settings.channel.clone())
        } else {
            self.vods_channel.clone()
        };
        if channel.is_empty() {
            self.status = SharedString::from("Open a channel before playing a VOD.");
            self.status_is_error = true;
            cx.notify();
            return;
        }

        self.resolve_generation += 1;
        let generation = self.resolve_generation;
        if let Some(cancel) = self.resolve_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.resolve_cancel = Some(cancel.clone());
        let quality = self.quality_for(&channel);
        let auth = self.auth.as_ref().map(|auth| auth.token.clone());
        let web_login = self
            .auth
            .as_ref()
            .is_some_and(|auth| is_web_login(&auth.client_id));
        let video_id = vod.id.clone();

        self.set_channel_input(channel.clone());
        self.settings.channel = channel.clone();
        self.persist_settings("channel");
        self.stop_playback(cx);
        self.session = None;
        self.stop_chat(cx);
        self.chat_status = SharedString::from("Loading VOD...");
        self.set_vods_open(false);
        self.vods_loading = false;
        self.vods_generation += 1;
        self.close_quality_now();
        self.stats_open = false;
        self.status = SharedString::from("Resolving VOD...");
        self.status_is_error = false;
        self.start_metadata(channel.clone(), cx);
        self.load_vod_sequence(&channel, &video_id, cx);
        self.fit_video();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let resolved = cx
                .background_executor()
                .spawn(async move {
                    playback_client(auth, web_login)
                        .with_cancel(cancel)
                        .resolve_vod(&video_id, &channel, quality.as_deref())
                })
                .await;

            this.update(cx, |this, cx| {
                if this.resolve_generation != generation {
                    return;
                }

                match resolved {
                    Ok(resolved) => {
                        tracing::info!(
                            channel = %resolved.channel,
                            variants = resolved.master.variants.len(),
                            selected = %resolved.selected.id,
                            "VOD resolved"
                        );
                        this.begin_session(resolved, Some(vod), cx);
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "could not resolve VOD");
                        this.status =
                            SharedString::from("Could not start this VOD. Try another one.");
                        this.status_is_error = true;
                        this.chat_status = SharedString::from("Chat offline");
                    }
                }

                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The archive list is the sequence for the player bar's VOD buttons.
    /// Opening a VOD from the archive reuses that list; a VOD opened from
    /// history fetches the channel's archives once.
    fn load_vod_sequence(&mut self, channel: &str, video_id: &str, cx: &mut Context<Self>) {
        if self.vod_sequence_channel == channel
            && self.vod_sequence.iter().any(|vod| vod.id == video_id)
        {
            return;
        }
        if self.vods_channel == channel && !self.vods.is_empty() {
            self.vod_sequence = self.vods.clone();
            self.vod_sequence_channel = channel.to_string();
            return;
        }

        self.vod_sequence.clear();
        self.vod_sequence_channel = channel.to_string();
        self.vod_sequence_generation += 1;
        let generation = self.vod_sequence_generation;
        if let Some(cancel) = self.vods_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.vods_cancel = Some(cancel.clone());
        let channel = channel.to_string();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Client::new().with_cancel(cancel).channel_vods(&channel) })
                .await;
            this.update(cx, |this, cx| {
                if this.vod_sequence_generation != generation {
                    return;
                }
                if let Ok(vods) = result {
                    // Stepping through the archive is not a reason to load a
                    // hundred thumbnails; the panel asks for what it paints.
                    this.vod_sequence = vods;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The archive is newest first, so the next row is older and the previous
    /// row is newer. A VOD outside the latest 100 has no neighbor.
    fn vod_neighbors(&self) -> (Option<Vod>, Option<Vod>) {
        let Some(current) = self.current_vod.as_ref() else {
            return (None, None);
        };
        let Some(index) = self
            .vod_sequence
            .iter()
            .position(|vod| vod.id == current.id)
        else {
            return (None, None);
        };

        (
            self.vod_sequence.get(index + 1).cloned(),
            index
                .checked_sub(1)
                .and_then(|index| self.vod_sequence.get(index))
                .cloned(),
        )
    }

    fn vod_channel(&self) -> Option<String> {
        spectate_twitch::normalize_channel(&self.channel_input)
            .ok()
            .or_else(|| self.playing_channel.clone())
            .or_else(|| (!self.settings.channel.is_empty()).then(|| self.settings.channel.clone()))
    }

    fn open_vods(&mut self, cx: &mut Context<Self>) {
        self.close_channel_search(cx);
        let Some(channel) = self.vod_channel() else {
            self.status = SharedString::from("Open a channel before browsing VODs.");
            self.status_is_error = true;
            cx.notify();
            return;
        };

        self.open_vods_for(channel, cx);
    }

    fn open_vods_for(&mut self, channel: String, cx: &mut Context<Self>) {
        self.close_channel_search(cx);
        self.follow_hover = None;
        self.close_follow_card(cx);
        let channel = match spectate_twitch::normalize_channel(&channel) {
            Ok(channel) => channel,
            Err(_) => {
                self.status =
                    SharedString::from("Channel names use 1-25 letters, numbers, or underscores.");
                self.status_is_error = true;
                cx.notify();
                return;
            }
        };

        self.set_channel_input(channel.clone());
        self.set_vods_open(true);
        self.vods_history = false;
        self.vod_menu = None;
        self.vods_channel = channel.clone();
        self.vods.clear();
        self.vods_list.reset(0);
        self.vods_error = None;
        self.vods_loading = true;
        self.vods_generation += 1;
        let generation = self.vods_generation;
        if let Some(cancel) = self.vods_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.vods_cancel = Some(cancel.clone());
        self.fit_video();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Client::new().with_cancel(cancel).channel_vods(&channel) })
                .await;

            this.update(cx, |this, cx| {
                if this.vods_generation != generation {
                    return;
                }

                this.vods_loading = false;
                match result {
                    Ok(vods) => {
                        this.vods = vods;
                        this.vods_error = None;
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "could not load VODs");
                        this.vods_error = Some(SharedString::from(
                            "Could not load the VOD list. Reopen it to try again.",
                        ));
                    }
                }

                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens or closes the right column. The history panel slides from the
    /// width the right side already shows, so it grows out of the empty space
    /// instead of filling it in one frame.
    fn set_vods_open(&mut self, open: bool) {
        if self.vods_open == open {
            return;
        }
        if open {
            let from = self.chat_amount.clamp(0.0, 1.0);
            self.vods_open = true;
            self.vods_amount = from;
            self.vods_anim = (from < 0.999).then_some((Instant::now(), from));
            return;
        }
        self.vods_open = false;
        if self.chat_visible_for(f32::from(self.window_bounds.size.width)) {
            // The chat already had the column, so take it back at full width
            // instead of sliding the archive list out and the chat back in.
            self.vods_amount = 1.0;
            self.vods_anim = None;
            self.chat_open = true;
            self.chat_amount = 1.0;
            self.chat_anim = None;
        } else {
            self.vods_anim = Some((Instant::now(), self.vods_amount));
        }
    }

    fn toggle_vods(&mut self, cx: &mut Context<Self>) {
        self.close_channel_search(cx);
        if self.vods_open && !self.vods_history {
            self.set_vods_open(false);
            self.vod_menu = None;
            self.vods_loading = false;
            self.vods_generation += 1;
            if let Some(cancel) = self.vods_cancel.take() {
                cancel.store(true, Ordering::Release);
            }
            self.fit_video();
            cx.notify();
            return;
        }

        self.open_vods(cx);
    }

    fn toggle_vod_history(&mut self, cx: &mut Context<Self>) {
        self.close_channel_search(cx);
        if self.vods_open && self.vods_history {
            self.set_vods_open(false);
            self.vod_menu = None;
            self.fit_video();
            cx.notify();
            return;
        }

        self.open_vod_history(cx);
    }

    fn open_vod_history(&mut self, cx: &mut Context<Self>) {
        self.close_channel_search(cx);
        self.follow_hover = None;
        self.close_follow_card(cx);
        self.set_vods_open(true);
        self.vods_history = true;
        self.vods_loading = false;
        self.vods_error = None;
        self.vod_menu = None;
        self.vods_generation += 1;
        if let Some(cancel) = self.vods_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.fit_video();
        cx.notify();

        self.vods_list.reset(0);
    }

    fn remove_history_vod(&mut self, video_id: &str, cx: &mut Context<Self>) {
        self.settings
            .vod_history
            .retain(|entry| entry.id != video_id);
        self.vod_menu = None;
        self.persist_settings("watch history");
        cx.notify();
    }

    fn request_clear_history(&mut self, cx: &mut Context<Self>) {
        if self.settings.vod_history.is_empty() {
            self.status = SharedString::from("Watch history is already empty.");
            self.status_is_error = false;
            cx.notify();
            return;
        }
        self.vod_menu = None;
        self.confirm = Some(Confirmation::ClearHistory);
        cx.notify();
    }

    fn apply_clear_history(&mut self, cx: &mut Context<Self>) {
        let count = self.settings.vod_history.len();
        self.settings.vod_history.clear();
        self.vod_menu = None;
        self.persist_settings("watch history");
        self.status = SharedString::from(format!(
            "Cleared {} from the watch history. Saved playback positions are kept.",
            counted(count, "entry")
        ));
        self.status_is_error = false;
        cx.notify();
    }

    fn export_settings(&mut self, cx: &mut Context<Self>) {
        // The dialog pumps a message loop, so it runs off this thread. Opening
        // it here re-enters GPUI with its app state borrowed and aborts.
        let owner = self.hwnd;
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move {
                    win32::save_file_dialog(
                        owner,
                        "Export Spectate settings",
                        "spectate-settings.json",
                    )
                })
                .await;
            let Some(path) = picked else {
                return;
            };

            let export = match this.update(cx, |this, _| {
                // Do not carry the account name, history, or playheads into a
                // file the viewer may share. The fixes are still exported.
                let mut export = this.settings.clone();
                export.last_identity = None;
                export.vod_history.clear();
                export.vod_positions.clear();
                export
            }) {
                Ok(export) => export,
                Err(_) => return,
            };
            // The copy and the save are disk work, so they stay off the shell.
            // An existing file at the chosen path is copied beside itself first,
            // so a mistaken overwrite leaves the old settings recoverable.
            let target = path.clone();
            let written = cx
                .background_executor()
                .spawn(async move {
                    spectate_store::backup(&target)
                        .and_then(|_| spectate_store::save(&target, &export))
                })
                .await;

            this.update(cx, |this, cx| {
                match written {
                    Ok(()) => {
                        this.status =
                            SharedString::from(format!("Settings exported to {}.", path.display()));
                        this.status_is_error = false;
                    }
                    Err(err) => {
                        this.status =
                            SharedString::from(format!("Could not export settings: {err}"));
                        this.status_is_error = true;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn begin_import(&mut self, cx: &mut Context<Self>) {
        // Same reason as the export dialog: never pump it on this thread.
        let owner = self.hwnd;
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move { win32::open_file_dialog(owner, "Import Spectate settings") })
                .await;
            let Some(path) = picked else {
                return;
            };

            // The load reads and sanitizes a file the viewer chose, so it stays
            // off the shell.
            let target = path.clone();
            let imported = cx
                .background_executor()
                .spawn(async move { spectate_store::load(&target) })
                .await;

            this.update(cx, |this, cx| {
                // The import runs through the same load as launch, so a hand-edited
                // or older file is sanitized before it can reach the store.
                let imported = match imported {
                    Ok(settings) => settings,
                    Err(err) => {
                        tracing::warn!(error = %err, "could not import settings");
                        this.status = SharedString::from(format!(
                            "Could not import {}. The file is not valid Spectate settings.",
                            path.display()
                        ));
                        this.status_is_error = true;
                        cx.notify();
                        return;
                    }
                };

                let replaced = replaced_settings(&this.settings, &imported);
                if replaced.is_empty() {
                    this.status = SharedString::from(format!(
                        "{} matches the current settings.",
                        path.display()
                    ));
                    this.status_is_error = false;
                    cx.notify();
                    return;
                }

                this.confirm = Some(Confirmation::Import {
                    path,
                    settings: Box::new(imported),
                    replaced,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply_import(&mut self, path: PathBuf, imported: Settings, cx: &mut Context<Self>) {
        // The copy and the write are disk work, and the running settings change
        // only once both succeed.
        let settings_path = self.settings_path.clone();
        let target = imported.clone();
        cx.spawn(async move |this, cx| {
            let written = cx
                .background_executor()
                .spawn(async move {
                    spectate_store::backup(&settings_path).and_then(|copy| {
                        spectate_store::save(&settings_path, &target)?;
                        Ok(copy)
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                let copy = match written {
                    Ok(copy) => copy,
                    Err(err) => {
                        tracing::warn!(error = %err, "could not write imported settings");
                        this.status = SharedString::from(
                            "Could not import the settings. The current settings are unchanged.",
                        );
                        this.status_is_error = true;
                        cx.notify();
                        return;
                    }
                };

                this.settings = imported;
                this.adopt_imported_settings();
                // Queue the writer again so a save that was already in flight cannot
                // leave the old file behind the imported one.
                this.persist_settings("import");
                this.status = SharedString::from(match copy {
                    Some(copy) => format!(
                        "Imported {}. The previous settings are at {}.",
                        path.display(),
                        copy.display()
                    ),
                    None => format!("Imported {}.", path.display()),
                });
                this.status_is_error = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Bring the running app in line with settings that were just imported.
    /// The playing session is left running; the file's choices apply to what
    /// can change without restarting playback.
    fn adopt_imported_settings(&mut self) {
        self.time_display = TimeDisplay::from_remaining(self.settings.time_remaining);
        self.chat_density = ChatDensity::new(self.settings.chat_density);
        self.sidebar_collapsed = self.settings.sidebar_collapsed;
        self.sort_followed();
        // A file imported on a fresh machine fills the channel field, so Watch
        // works without retyping. A running session keeps its own channel.
        if self.playing_channel.is_none() {
            self.set_channel_input(self.settings.channel.clone());
        }
        if let Some(channel) = self.playing_channel.clone() {
            self.apply_channel_volume(&channel);
            self.sync_player_volume();
            if let Some(mpv) = self.mpv.as_mut()
                && let Err(err) = mpv.set_hardware_decode(self.settings.hardware_decode)
            {
                tracing::warn!(error = %err, "could not change hardware decoding");
            }
        }
    }

    /// Put every setting back to the store's default through the same writer
    /// the rows use. The debounced save writes the file, and the running app
    /// adopts what can change without a restart.
    fn reset_settings(&mut self, cx: &mut Context<Self>) {
        let Some(next) = reset_answered(true, &self.settings) else {
            return;
        };
        let was_audio_only = self.settings.audio_only;
        let proxy_was = self.settings.hls_proxy;
        self.settings = next;
        self.adopt_imported_settings();
        if self.playing_channel.is_none() {
            self.last_volume = self.settings.sane_volume();
            self.muted = self.settings.muted;
            self.sync_player_volume();
        }
        if was_audio_only && !self.settings.audio_only {
            self.apply_audio_only(false);
            self.fit_video();
        }
        // The proxy restarts live playback the way its switch does, so the new
        // choice is in force now rather than at the next tune.
        if self.settings.hls_proxy != proxy_was
            && self.session.is_some()
            && self.current_vod.is_none()
        {
            self.go_live(cx);
        }
        self.persist_settings("reset");
        self.status = SharedString::from("Settings are back to their defaults.");
        self.status_is_error = false;
        cx.notify();
    }

    fn cancel_confirmation(&mut self, cx: &mut Context<Self>) {
        if self.confirm.take().is_some() {
            cx.notify();
        }
    }

    fn confirm_pending(&mut self, cx: &mut Context<Self>) {
        match self.confirm.take() {
            Some(Confirmation::ClearHistory) => self.apply_clear_history(cx),
            Some(Confirmation::Import { path, settings, .. }) => {
                self.apply_import(path, *settings, cx)
            }
            Some(Confirmation::ResetSettings) => self.reset_settings(cx),
            Some(Confirmation::SessionToken(token)) => {
                self.token_consent.acknowledge(&token);
                tracing::info!("checking a pasted Twitch token");
                self.authenticate(token, None, true, cx);
            }
            None => {}
        }
    }

    /// Drop one channel's saved quality, volume, and mute. Its next session
    /// follows the global settings, and a channel that is playing switches its
    /// audio now.
    fn reset_channel_prefs(&mut self, login: &str, cx: &mut Context<Self>) {
        let key = spectate_store::channel_key(login);
        if self.settings.channel_prefs.remove(&key).is_none() {
            return;
        }
        self.close_follow_menu(cx);
        if self.playing_channel.as_deref() == Some(login) {
            self.apply_channel_volume(login);
            self.sync_player_volume();
        }
        self.persist_settings("channel prefs");
        self.status = SharedString::from(format!("{login} now uses the global settings."));
        self.status_is_error = false;
        cx.notify();
    }

    /// Send the current channel audio state to a running player.
    fn sync_player_volume(&mut self) {
        let Some(mpv) = self.mpv.as_mut() else {
            return;
        };
        let volume = if self.muted { 0.0 } else { self.last_volume };
        if let Err(err) = mpv.set_volume(volume) {
            tracing::warn!(error = %err, "could not set volume");
        }
    }

    /// One archive or history row. The list calls this for the visible rows
    /// and their overdraw only, so the thumbnail request below runs for what
    /// is on screen instead of every video in the archive.
    fn render_vod_row(&self, index: usize, history: bool, cx: &mut Context<Self>) -> AnyElement {
        let (vod, channel) = if history {
            let Some(entry) = self.settings.vod_history.get(index) else {
                return div().into_any_element();
            };
            (vod_from_history(entry), entry.channel.clone())
        } else {
            let Some(vod) = self.vods.get(index) else {
                return div().into_any_element();
            };
            (vod.clone(), self.vods_channel.clone())
        };
        if let Some((key, url)) = vod_thumbnail_request(&vod) {
            self.request_chat_image(key, url);
        }

        let id = vod.id.clone();
        let title = vod.title.clone();
        let game = vod.game.clone();
        let thumbnail = self.images.peek(&format!("vod:{id}")).cloned();
        let meta = if history {
            match resume_position(
                vod.length_seconds,
                self.settings.vod_positions.get(&id).copied(),
                self.settings.vod_resume,
            ) {
                Some(position) => {
                    format!("Resume {}  ·  {channel}", format_duration(position as u64))
                }
                None => format!("{channel}  ·  {}", format_duration(vod.length_seconds)),
            }
        } else {
            let mut meta = format_duration(vod.length_seconds);
            if let Some(date) = short_date(&vod.published_at) {
                meta.push_str("  ");
                meta.push_str(&date);
            }
            meta
        };

        let vod_for_click = vod.clone();
        let channel_for_click = channel.clone();
        let mut row = div()
            .id(SharedString::from(format!("vod-{id}")))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.vods_channel = channel_for_click.clone();
                this.play_vod(vod_for_click.clone(), cx)
            }))
            .flex()
            .items_center()
            .gap(px(8.0))
            .p(px(6.0))
            .mb(px(6.0))
            .rounded(px(6.0))
            .bg(rgb(RAISED))
            .hover(|style| style.bg(rgb(HOVER)));

        if history {
            let menu_id = id.clone();
            row = row.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.close_follow_menu(cx);
                    this.vod_menu = if this.vod_menu.as_deref() == Some(menu_id.as_str()) {
                        None
                    } else {
                        Some(menu_id.clone())
                    };
                    cx.notify();
                }),
            );
        }

        row = match thumbnail {
            Some(image) => row.child(
                img(ImageSource::Render(image))
                    .w(px(96.0))
                    .h(px(54.0))
                    .rounded(px(6.0))
                    .object_fit(ObjectFit::Cover),
            ),
            None => row.child(
                div()
                    .w(px(96.0))
                    .h(px(54.0))
                    .rounded(px(6.0))
                    .bg(rgb(BORDER)),
            ),
        };

        let mut details = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .truncate()
                    .child(SharedString::from(title)),
            )
            .child(div().text_size(px(9.0)).text_color(rgb(MUTED)).child(meta));
        if let Some(game) = game {
            details = details.child(
                div()
                    .text_size(px(9.0))
                    .text_color(rgb(DIM))
                    .truncate()
                    .child(SharedString::from(game)),
            );
        }

        row.child(details).into_any_element()
    }

    fn render_vods(&mut self, cx: &mut Context<Self>) -> Div {
        let history = self.vods_history;
        let panel_width = self.chat_width_for(f32::from(self.window_bounds.size.width));
        let count = if history {
            self.settings.vod_history.len()
        } else {
            self.vods.len()
        };
        // The list builds only the rows on screen, so a hundred video archive
        // lays out, paints, and downloads the visible handful.
        if self.vods_list.item_count() != count {
            let old = self.vods_list.item_count();
            self.vods_list.splice(0..old, count);
        }

        let body: AnyElement = if !history && self.vods_loading {
            div()
                .p(px(8.0))
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .child("Loading VODs...")
                .into_any_element()
        } else if !history && let Some(err) = self.vods_error.as_ref() {
            div()
                .p(px(8.0))
                .text_size(px(11.0))
                .text_color(rgb(ERROR))
                .child(err.clone())
                .into_any_element()
        } else if count == 0 {
            div()
                .p(px(8.0))
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .child(if history {
                    "No VODs started yet."
                } else {
                    "No recent VODs."
                })
                .into_any_element()
        } else {
            list(
                self.vods_list.clone(),
                cx.processor(move |this, index: usize, _, cx| {
                    this.render_vod_row(index, history, cx)
                }),
            )
            .flex_1()
            .min_h(px(0.0))
            .p(px(8.0))
            .into_any_element()
        };

        let header_title = if history { "Watch history" } else { "VODs" };
        let header_detail = if history {
            format!("{} started", self.settings.vod_history.len())
        } else {
            self.vods_channel.clone()
        };

        let mut panel = div()
            .relative()
            .w(px(panel_width))
            .min_h(px(0.0))
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .h(px(40.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child(header_title),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(rgb(MUTED))
                                    .child(SharedString::from(header_detail)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .children((history && !self.settings.vod_history.is_empty()).then(
                                || {
                                    div()
                                        .id("clear-vod-history")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.request_clear_history(cx)
                                        }))
                                        .px(px(6.0))
                                        .py(px(4.0))
                                        .rounded(px(4.0))
                                        .text_size(px(9.0))
                                        .text_color(rgb(MUTED))
                                        .hover(|style| style.bg(rgb(RAISED)).text_color(rgb(ERROR)))
                                        .child("Clear all")
                                },
                            ))
                            .child(
                                div()
                                    .id("close-vods")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if this.vods_history {
                                            this.toggle_vod_history(cx);
                                        } else {
                                            this.toggle_vods(cx);
                                        }
                                    }))
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .min_w(px(28.0))
                                    .min_h(px(28.0))
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(4.0))
                                            .rounded(px(4.0))
                                            .hover(|style| style.bg(rgb(RAISED)))
                                            .child(icon_svg(icons::CLOSE, MUTED, 12.0)),
                                    ),
                            ),
                    ),
            )
            .child(body);

        if history
            && let Some(menu_id) = self.vod_menu.as_ref()
            && let Some(entry) = self
                .settings
                .vod_history
                .iter()
                .find(|entry| &entry.id == menu_id)
        {
            let title = entry.title.clone();
            let menu_id = menu_id.clone();
            panel = panel
                .child(
                    // A left press dismisses the menu and stops there. A right
                    // press has no listener here, so outside the menu panel it
                    // reaches the history row under the pointer, which replaces
                    // the open menu instead of being blocked until it is gone.
                    div()
                        .id("vod-menu-backdrop")
                        .absolute()
                        .top(px(0.0))
                        .left(px(0.0))
                        .w_full()
                        .h_full()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.vod_menu = None;
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("vod-menu")
                        .occlude()
                        .absolute()
                        .top(px(44.0))
                        .right(px(8.0))
                        .w(px(210.0))
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .rounded(px(6.0))
                        .bg(rgb(RAISED))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(3.0))
                                .text_size(px(9.0))
                                .text_color(rgb(DIM))
                                .truncate()
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .id("remove-vod-history")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.remove_history_vod(&menu_id, cx);
                                }))
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .text_size(px(11.0))
                                .text_color(rgb(ERROR))
                                .hover(|style| style.bg(rgb(HOVER)))
                                .child("Remove from watch history"),
                        ),
                );
        }

        panel
    }

    /// Look up the channel from the last session once, off the UI thread, and
    /// open it only when it is live. The window and the channel field are up
    /// before this runs, and a channel the viewer opens first wins.
    fn open_remembered_channel(&mut self, cx: &mut Context<Self>) {
        // A channel from the command line opens once and leaves the saved
        // channel alone, so a later normal launch is unchanged.
        if let Some(channel) = self.launch_channel.take() {
            self.set_channel_input(channel.clone());
            self.status = SharedString::from(format!("Resolving {channel}..."));
            self.status_is_error = false;
            self.start_resolve(channel, cx);
            cx.notify();
            return;
        }

        // The fixture needs no Twitch lookup or saved channel; start it now.
        #[cfg(debug_assertions)]
        if crate::fixture::playlist_url().is_some() {
            self.watch_channel(crate::fixture::CHANNEL.to_string(), cx);
            return;
        }
        let enabled =
            self.settings.resume_last_channel || std::env::var_os("SPECTATE_AUTOPLAY").is_some();
        let Some(channel) = resume::launch_channel(&self.settings.channel, enabled) else {
            return;
        };
        // Opening any channel or VOD bumps this, so a lookup that lands late
        // cannot replace what the viewer chose.
        let generation = self.resolve_generation;

        let lookup = channel.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Client::for_metadata().stream_metadata(&lookup) })
                .await;

            this.update(cx, |this, cx| {
                if this.resolve_generation != generation {
                    return;
                }

                let check = resume::launch_check(result.as_ref().ok());
                tracing::debug!(channel = %channel, ?check, "remembered channel checked");
                match check {
                    LaunchCheck::Live => this.watch_channel(channel.clone(), cx),
                    LaunchCheck::Offline => {
                        // One line, no retry: the field is ready for another
                        // channel and Watch still works.
                        this.status = SharedString::from(resume::offline_status(&channel));
                        cx.notify();
                    }
                    LaunchCheck::Missing => {
                        // The name is gone for good, so the next launch has
                        // nothing to look up and nothing to say.
                        this.settings.channel.clear();
                        this.persist_settings("channel");
                        this.set_channel_input(String::new());
                        this.status = SharedString::from(resume::missing_status(&channel));
                        cx.notify();
                    }
                    LaunchCheck::Unknown => {}
                }
            })
            .ok();
        })
        .detach();
    }

    fn start_metadata(&mut self, channel: String, cx: &mut Context<Self>) {
        self.stream_info_generation += 1;
        let generation = self.stream_info_generation;
        if let Some(cancel) = self.metadata_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.metadata_cancel = Some(cancel.clone());
        self.stream_info = None;
        self.stream_info_error = None;
        self.channel_profile = None;

        // Metadata and the profile are independent requests. Run them
        // concurrently and let the slower one finish without blocking the other.
        let metadata_channel = channel.clone();
        let metadata_cancel = cancel.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    Client::for_metadata()
                        .with_cancel(metadata_cancel)
                        .stream_metadata(&metadata_channel)
                })
                .await;

            this.update(cx, |this, cx| {
                if this.stream_info_generation != generation {
                    return;
                }

                match result {
                    Ok(info) => {
                        tracing::debug!(
                            channel = %info.channel,
                            live = info.live,
                            title = ?info.title,
                            game = ?info.game,
                            viewers = ?info.viewers,
                            "stream metadata loaded"
                        );
                        this.stream_info = Some(info);
                        this.stream_info_error = None;
                    }
                    Err(spectate_twitch::Error::Cancelled) => {}
                    Err(err) => {
                        tracing::debug!(error = %err, "could not load stream metadata");
                        this.stream_info = None;
                        this.stream_info_error =
                            Some(SharedString::from("Stream info unavailable."));
                    }
                }

                cx.notify();
            })
            .ok();
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    Client::for_metadata()
                        .with_cancel(cancel)
                        .channel_profile(&channel)
                })
                .await;

            this.update(cx, |this, cx| {
                if this.stream_info_generation != generation {
                    return;
                }

                match result {
                    Ok(profile) => {
                        tracing::debug!(
                            channel = %profile.login,
                            partner = profile.is_partner(),
                            tags = profile.tags.len(),
                            "channel profile loaded"
                        );
                        this.ensure_image(
                            avatar_key(&profile.avatar_url),
                            small_avatar_url(&profile.avatar_url),
                            cx,
                        );
                        this.channel_profile = Some(profile);
                    }
                    Err(spectate_twitch::Error::Cancelled) => {}
                    Err(err) => {
                        tracing::debug!(error = %err, "could not load the channel profile");
                        this.channel_profile = None;
                    }
                }

                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_resolve(&mut self, channel: String, cx: &mut Context<Self>) {
        self.start_resolve_with_fallback(channel, None, cx);
    }

    fn start_resolve_with_fallback(
        &mut self,
        channel: String,
        fallback: Option<Url>,
        cx: &mut Context<Self>,
    ) {
        // A debug-only source for the smoke job. The variable is read only in
        // a debug build, and an unset variable leaves this path untouched.
        #[cfg(debug_assertions)]
        if let Some(url) = crate::fixture::playlist_url() {
            if crate::fixture::went_offline(&url) {
                // The fixture reproduced a real end of stream: the playlist
                // answers the usher's 404. Report it the way a real resolve
                // does, so the run covers the offline notice and the stop.
                tracing::warn!(
                    error = "the channel is not live",
                    "could not resolve channel"
                );
                let notice =
                    failure::from_twitch(&spectate_twitch::Error::Offline, crate::fixture::CHANNEL);
                self.stop_offline(cx);
                self.status = SharedString::from(notice.display());
                self.failure = Some(notice);
                self.status_is_error = true;
                cx.notify();
                return;
            }
            match crate::fixture::resolved(url) {
                Some(resolved) => {
                    tracing::info!(url = %resolved.selected.url, "fixture playback");
                    // The real resolve clears this on its callback. The fixture
                    // starts the session here, so it has to clear it too or a
                    // second recovery waits on an attempt that already ran.
                    self.recovering = false;
                    self.begin_session(resolved, None, cx);
                }
                None => {
                    self.status = SharedString::from("The fixture playlist has no rendition.");
                    self.status_is_error = true;
                    cx.notify();
                }
            }
            return;
        }

        self.resolve_generation += 1;
        let generation = self.resolve_generation;
        // A manual resolve supersedes any scheduled recovery, and a resolve
        // starts as a normal one; `wake_retry` marks the one wake attempt.
        self.recover_at = None;
        self.wake_retry = false;
        // A manual start gets a fresh reconnect allowance. A recovery keeps
        // the count, so a stream that keeps ending still gives up.
        if !self.recovering {
            live_end_reset(&mut self.live_end_retries);
        }
        if let Some(cancel) = self.resolve_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.resolve_cancel = Some(cancel.clone());
        let quality = self.quality_for(&channel);
        let auth = self.auth.as_ref().map(|auth| auth.token.clone());
        let web_login = self
            .auth
            .as_ref()
            .is_some_and(|auth| is_web_login(&auth.client_id));
        self.start_metadata(channel.clone(), cx);
        // The failure line names the channel this resolve asked for. The saved
        // channel can still be the one before it when a launch fails at once.
        let notice_channel = channel.clone();

        cx.spawn(async move |this, cx| {
            // Blocking HTTP runs on GPUI's background pool, never the UI thread.
            let resolved = cx
                .background_executor()
                .spawn(async move {
                    playback_client(auth, web_login)
                        .with_cancel(cancel)
                        .resolve_quality(&channel, quality.as_deref())
                })
                .await;

            this.update(cx, |this, cx| {
                if this.resolve_generation != generation {
                    return;
                }

                let was_recovering = this.recovering;
                this.recovering = false;
                match resolved {
                    Ok(resolved) => {
                        tracing::info!(
                            channel = %resolved.channel,
                            variants = resolved.master.variants.len(),
                            selected = %resolved.selected.id,
                            bitrate_kbps = resolved.selected.bitrate_kbps,
                            "channel resolved"
                        );
                        this.recover_at = None;
                        this.wake_retry = false;
                        this.begin_session(resolved, None, cx);
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "could not resolve channel");
                        let woke = std::mem::take(&mut this.wake_retry);
                        if let Some(url) = fallback {
                            this.load_url(&url, "Returning to live...", false, cx);
                            return;
                        }
                        let definitive = definitive_failure(&err);
                        if definitive {
                            // An offline channel or a login with no account is a
                            // final answer. Asking again cannot change it, so the
                            // ladder stops here instead of cycling over a dead
                            // channel with a retry line.
                            this.stop_offline(cx);
                        }
                        let channel_name = notice_channel;
                        let notice = if woke {
                            // One quiet attempt per wake. A second automatic
                            // one would repeat the same failure, so name the
                            // cause and leave Retry as the way back.
                            this.recover_at = None;
                            this.recovery_backoff.reset();
                            let kind = wake::wake_failure(&err);
                            failure::wake_failed(
                                matches!(kind, wake::WakeFailure::Expired),
                                kind.status(&err),
                            )
                        } else {
                            failure::from_twitch(&err, &channel_name)
                        };
                        let notice = if was_recovering && !woke && !definitive {
                            let delay = this.recovery_backoff.next_delay();
                            this.recovery_attempt = this.recovery_backoff.attempt();
                            this.recovery_delay = delay;
                            this.recover_at = Some(Instant::now() + delay);
                            failure::with_retry(notice, delay.as_secs())
                        } else {
                            notice
                        };
                        this.status = SharedString::from(notice.display());
                        this.failure = Some(notice);
                        this.status_is_error = true;
                    }
                }

                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn hover_follow(&mut self, login: &str, y: f32, cx: &mut Context<Self>) {
        // The preview card would cover the open menu, so the pointer would have
        // to right-click again to get the menu back.
        if self.follow_menu {
            return;
        }

        if let Some(hover) = self.follow_hover.as_mut()
            && hover.login == login
        {
            if (hover.y - y).abs() >= 4.0 {
                hover.y = y;
                cx.notify();
            }
            return;
        }

        // A row can be hovered immediately after a fast scroll. Remember the
        // current offset so the next poll does not treat that scroll as
        // movement away from the new hover.
        self.follow_scroll_at = Some(self.follow_scroll.0.borrow().base_handle.offset());
        self.close_follow_card(cx);
        self.follow_hover = Some(FollowHover {
            login: login.to_string(),
            y,
            since: Instant::now(),
            shown: false,
        });
        cx.notify();
    }

    fn clear_follow_hover(&mut self, login: &str, cx: &mut Context<Self>) {
        if self
            .follow_hover
            .as_ref()
            .is_some_and(|hover| hover.login == login)
        {
            self.follow_hover = None;
            self.close_follow_card(cx);
            cx.notify();
        }
    }

    fn open_follow_menu(
        &mut self,
        login: &str,
        name: &str,
        y: f32,
        selected: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.close_follow_menu(cx);
        self.follow_hover = None;
        self.close_follow_card(cx);
        self.vod_menu = None;
        self.follow_menu = true;
        self.follow_menu_login = Some(login.to_string());
        self.follow_menu_entry = selected;

        // A menu drawn in the shell is cut off where the video's window starts,
        // so it opens in its own window above the video instead. It sits beside
        // the sidebar, like the hover card, so it leaves the followed rows
        // clear: a right-click on another row has to reach that row.
        let origin = window.bounds().origin;
        let mut left = f32::from(origin.x) + self.sidebar_width() + 4.0;
        let mut top = f32::from(origin.y) + y;
        let display = cx.displays().into_iter().find(|display| {
            let bounds = display.bounds();
            origin.x >= bounds.origin.x
                && origin.x < bounds.origin.x + bounds.size.width
                && origin.y >= bounds.origin.y
                && origin.y < bounds.origin.y + bounds.size.height
        });
        let display_id = display.as_ref().map(|display| display.id());
        let overrides = self
            .settings
            .channel_prefs
            .contains_key(&spectate_store::channel_key(login));
        let menu_height = FOLLOW_MENU_HEIGHT
            + if overrides {
                FOLLOW_MENU_RESET_ROW
            } else {
                0.0
            };
        if let Some(bounds) = display.map(|display| display.bounds()) {
            let min_left = f32::from(bounds.origin.x) + 4.0;
            let max_left =
                f32::from(bounds.origin.x) + f32::from(bounds.size.width) - FOLLOW_MENU_WIDTH - 4.0;
            left = left.clamp(min_left, max_left.max(min_left));
            let min_top = f32::from(bounds.origin.y) + 4.0;
            let max_top =
                f32::from(bounds.origin.y) + f32::from(bounds.size.height) - menu_height - 4.0;
            top = top.clamp(min_top, max_top.max(min_top));
        }

        let bounds = Bounds {
            origin: point(px(left), px(top)),
            size: size(px(FOLLOW_MENU_WIDTH), px(menu_height)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };

        let favorite = self
            .settings
            .favorite_channels
            .contains(&spectate_store::channel_key(login));
        let menu_login = login.to_string();
        let menu_name = name.to_string();
        let app = cx.entity();
        let previous_foreground = win32::foreground_window();
        let opened = cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = win32::window_handle(window) {
                win32::make_preview_window(hwnd);
            }
            cx.new(|_| FollowMenuView {
                login: menu_login,
                name: menu_name,
                favorite,
                overrides,
                selected,
                app,
            })
        });

        match opened {
            Ok(handle) => {
                if let Some(previous) = previous_foreground {
                    win32::restore_foreground_window(previous);
                }
                if let Some(hwnd) = handle
                    .update(cx, |_, window, _| win32::window_handle(window))
                    .ok()
                    .flatten()
                {
                    win32::raise_preview_window(hwnd);
                }
                self.follow_menu_window = Some(handle);
            }
            Err(err) => {
                tracing::warn!(error = %err, "could not open the follow menu");
                self.close_follow_menu(cx);
            }
        }
        cx.notify();
    }

    /// Hides the menu and its window. Removing a window only marks it, so this
    /// is safe from the menu's own click handlers.
    fn close_follow_menu(&mut self, cx: &mut Context<Self>) {
        self.follow_menu = false;
        self.follow_menu_login = None;
        self.follow_menu_entry = None;
        if let Some(handle) = self.follow_menu_window.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        cx.notify();
    }

    /// Opens the chat copy menu at a pointer position, in its own window so the
    /// chat column and the video window cannot clip it.
    fn open_chat_menu(
        &mut self,
        message: ChatMessage,
        x: f32,
        y: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.close_chat_menu(cx);
        self.close_follow_menu(cx);
        self.chat_focused = Some(message.id.clone());
        self.chat_menu = true;

        let origin = window.bounds().origin;
        let mut left = f32::from(origin.x) + x;
        let mut top = f32::from(origin.y) + y;
        let display = cx.displays().into_iter().find(|display| {
            let bounds = display.bounds();
            origin.x >= bounds.origin.x
                && origin.x < bounds.origin.x + bounds.size.width
                && origin.y >= bounds.origin.y
                && origin.y < bounds.origin.y + bounds.size.height
        });
        let display_id = display.as_ref().map(|display| display.id());
        if let Some(bounds) = display.map(|display| display.bounds()) {
            let min_left = f32::from(bounds.origin.x) + 4.0;
            let max_left =
                f32::from(bounds.origin.x) + f32::from(bounds.size.width) - CHAT_MENU_WIDTH - 4.0;
            left = left.clamp(min_left, max_left.max(min_left));
            let min_top = f32::from(bounds.origin.y) + 4.0;
            let max_top =
                f32::from(bounds.origin.y) + f32::from(bounds.size.height) - CHAT_MENU_HEIGHT - 4.0;
            top = top.clamp(min_top, max_top.max(min_top));
        }

        let bounds = Bounds {
            origin: point(px(left), px(top)),
            size: size(px(CHAT_MENU_WIDTH), px(CHAT_MENU_HEIGHT)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };

        let app = cx.entity();
        let previous_foreground = win32::foreground_window();
        let opened = cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = win32::window_handle(window) {
                win32::make_preview_window(hwnd);
            }
            cx.new(|_| ChatMenuView { message, app })
        });

        match opened {
            Ok(handle) => {
                if let Some(previous) = previous_foreground {
                    win32::restore_foreground_window(previous);
                }
                if let Some(hwnd) = handle
                    .update(cx, |_, window, _| win32::window_handle(window))
                    .ok()
                    .flatten()
                {
                    win32::raise_preview_window(hwnd);
                }
                self.chat_menu_window = Some(handle);
            }
            Err(err) => {
                tracing::warn!(error = %err, "could not open the chat copy menu");
                self.close_chat_menu(cx);
            }
        }
        cx.notify();
    }

    fn close_chat_menu(&mut self, cx: &mut Context<Self>) {
        self.chat_menu = false;
        if let Some(handle) = self.chat_menu_window.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        cx.notify();
    }

    fn open_vods_from_menu(&mut self, login: &str, cx: &mut Context<Self>) {
        self.close_follow_menu(cx);
        self.follow_hover = None;
        self.close_follow_card(cx);
        self.open_vods_for(login.to_string(), cx);
    }

    fn toggle_favorite(&mut self, login: &str, cx: &mut Context<Self>) {
        let key = spectate_store::channel_key(login);
        if !self.settings.favorite_channels.remove(&key) {
            self.settings.favorite_channels.insert(key);
        }
        self.close_follow_menu(cx);
        self.sort_followed();
        self.persist_settings("favourites");
        cx.notify();
    }

    fn sort_followed(&mut self) {
        sort_followed_channels(&self.settings.favorite_channels, &mut self.followed);
    }

    fn open_follow_card(&mut self, channel: &FollowedChannel, y: f32, cx: &mut Context<Self>) {
        self.close_follow_card(cx);

        let width = FOLLOW_CARD_WIDTH;
        let image_height = FOLLOW_CARD_IMAGE_HEIGHT;
        let card_height = FOLLOW_CARD_HEIGHT;
        let window_top = f32::from(self.window_bounds.origin.y);
        let floor = window_top + TOP_BAR_HEIGHT + 8.0;
        let ceiling =
            (window_top + f32::from(self.window_bounds.size.height) - card_height - 8.0).max(floor);
        let top = (window_top + y - image_height * 0.35).clamp(floor, ceiling);
        let left = f32::from(self.window_bounds.origin.x) + self.sidebar_width() + 4.0;
        let bounds = Bounds {
            origin: point(px(left), px(top)),
            size: size(px(width), px(card_height)),
        };

        let preview = channel
            .thumbnail_url
            .as_deref()
            .map(|url| preview_key(&preview_url(url)))
            .and_then(|key| self.images.get(&key).cloned());
        let card_channel = channel.clone();

        let origin = self.window_bounds.origin;
        let display_id = cx
            .displays()
            .into_iter()
            .find(|display| {
                let display_bounds = display.bounds();
                origin.x >= display_bounds.origin.x
                    && origin.x < display_bounds.origin.x + display_bounds.size.width
                    && origin.y >= display_bounds.origin.y
                    && origin.y < display_bounds.origin.y + display_bounds.size.height
            })
            .map(|display| display.id());

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            window_decorations: Some(WindowDecorations::Client),
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };

        let previous_foreground = win32::foreground_window();
        let opened = cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = win32::window_handle(window) {
                win32::make_preview_window(hwnd);
            }
            window.set_window_title("Spectate preview");
            cx.new(|_| FollowCardView {
                channel: card_channel,
                preview,
            })
        });

        match opened {
            Ok(handle) => {
                if let Some(previous) = previous_foreground {
                    win32::restore_foreground_window(previous);
                }
                if let Some(hwnd) = handle
                    .update(cx, |_, window, _| win32::window_handle(window))
                    .ok()
                    .flatten()
                {
                    win32::raise_preview_window(hwnd);
                }
                tracing::debug!(login = %channel.login, left, top, "preview window opened");
                self.follow_card = Some(handle);
            }
            Err(err) => tracing::warn!(error = %err, "could not open the preview window"),
        }
    }

    fn close_follow_card(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.follow_card.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    /// Stack a card for each channel that just came up. A channel that is
    /// already on screen keeps its card and its timer.
    fn announce_live(&mut self, logins: &[String], cx: &mut Context<Self>) {
        let now = Instant::now();
        let mut added = false;
        for login in logins {
            added |= self.toasts.push(login, now);
        }
        if !added {
            return;
        }
        self.start_live_toast_clock(cx);
        self.sync_live_toasts(cx);
    }

    /// Watch the channel on a card and drop the card. Both the card and its
    /// watch control reach this, and the second call in one press finds the
    /// card gone.
    fn watch_live_toast(&mut self, login: &str, cx: &mut Context<Self>) {
        if !self.toasts.dismiss(login) {
            return;
        }
        self.queue_toast_sync(cx);
        let channel = self
            .followed
            .iter()
            .find(|channel| channel.login.eq_ignore_ascii_case(login))
            .map(|channel| channel.login.clone())
            .unwrap_or_else(|| login.to_string());
        self.watch_channel(channel, cx);
    }

    fn dismiss_live_toast(&mut self, login: &str, cx: &mut Context<Self>) {
        if self.toasts.dismiss(login) {
            self.queue_toast_sync(cx);
        }
    }

    /// Pause the timer while the pointer rests on a card, so a viewer who is
    /// reading it does not lose it.
    fn hover_live_toast(&mut self, login: &str, hovered: bool) {
        self.toasts.hover(login, hovered, Instant::now());
    }

    /// A change made in the card window cannot remove that window while it is
    /// the one updating, so the app applies it on the next task.
    fn queue_toast_sync(&mut self, cx: &mut Context<Self>) {
        self.toast_sync_generation += 1;
        let generation = self.toast_sync_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1))
                .await;
            this.update(cx, |app, cx| {
                if app.toast_sync_generation == generation {
                    app.sync_live_toasts(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Drop cards past their deadline, and hide or show the stack when the
    /// window went fullscreen or came back.
    fn tick_live_toasts(&mut self, cx: &mut Context<Self>) {
        if self.toasts.tick(Instant::now()) {
            self.sync_live_toasts(cx);
        }
        if self.video_fills_window() != self.toast_suppressed {
            self.sync_live_toasts(cx);
        }
    }

    fn start_live_toast_clock(&mut self, cx: &mut Context<Self>) {
        if self.toast_clock_running {
            return;
        }
        self.toast_clock_running = true;
        self.toast_clock_generation += 1;
        let generation = self.toast_clock_generation;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TOAST_TICK).await;
                let keep = this
                    .update(cx, |app, cx| {
                        if app.toast_clock_generation != generation {
                            return false;
                        }
                        app.tick_live_toasts(cx);
                        if app.toasts.is_empty() {
                            app.toast_clock_running = false;
                            return false;
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// Show the stack over the player bar, or close it when there is nothing
    /// to show. A new count reopens the window at the new height, because the
    /// empty part of a taller window would swallow presses meant for the video.
    fn sync_live_toasts(&mut self, cx: &mut Context<Self>) {
        self.toast_suppressed = self.video_fills_window();
        if self.toasts.is_empty() || self.toast_suppressed {
            self.close_live_toasts(cx);
            return;
        }

        let count = self.toasts.len();
        let cards: Vec<ToastCard> = self
            .toasts
            .logins()
            .map(|login| {
                let channel = self
                    .followed
                    .iter()
                    .find(|channel| channel.login.eq_ignore_ascii_case(login));
                ToastCard {
                    login: login.to_string(),
                    name: channel
                        .map(|channel| channel.name.clone())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| login.to_string()),
                    game: channel
                        .and_then(|channel| channel.game.clone())
                        .filter(|game| !game.is_empty()),
                }
            })
            .collect();

        if self.toast_window_count == count
            && let Some(handle) = self.toast_window.as_ref()
        {
            let raised = handle.update(cx, |view, window, cx| {
                if view.sync(cards) {
                    cx.notify();
                }
                win32::window_handle(window)
            });
            if let Ok(Some(hwnd)) = raised {
                win32::raise_preview_window(hwnd);
            }
            return;
        }

        self.close_live_toasts(cx);
        let bounds = self.toast_stack_bounds(count);
        let origin = self.window_bounds.origin;
        let display_id = cx
            .displays()
            .into_iter()
            .find(|display| {
                let display_bounds = display.bounds();
                origin.x >= display_bounds.origin.x
                    && origin.x < display_bounds.origin.x + display_bounds.size.width
                    && origin.y >= display_bounds.origin.y
                    && origin.y < display_bounds.origin.y + display_bounds.size.height
            })
            .map(|display| display.id());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            window_decorations: Some(WindowDecorations::Client),
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };
        let app = cx.entity();
        let previous_foreground = win32::foreground_window();
        let opened = cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = win32::window_handle(window) {
                win32::make_preview_window(hwnd);
            }
            window.set_window_title("Spectate live");
            cx.new(|_| LiveToastView { cards, app })
        });

        match opened {
            Ok(handle) => {
                if let Some(previous) = previous_foreground {
                    win32::restore_foreground_window(previous);
                }
                if let Some(hwnd) = handle
                    .update(cx, |_, window, _| win32::window_handle(window))
                    .ok()
                    .flatten()
                {
                    win32::raise_preview_window(hwnd);
                }
                self.toast_window = Some(handle);
                self.toast_window_count = count;
            }
            Err(err) => tracing::warn!(error = %err, "could not open the live toast window"),
        }
    }

    fn close_live_toasts(&mut self, cx: &mut Context<Self>) {
        self.toast_window_count = 0;
        if let Some(handle) = self.toast_window.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    /// The stack sits over the video pane, above the player bar and the bars
    /// under it, inset from the pane's right edge.
    fn toast_stack_bounds(&self, count: usize) -> Bounds<Pixels> {
        let width = f32::from(self.window_bounds.size.width);
        let height = f32::from(self.window_bounds.size.height);
        let stack = count as f32 * TOAST_HEIGHT + (count.saturating_sub(1)) as f32 * TOAST_GAP;
        let right = f32::from(self.window_bounds.origin.x) + width
            - self.right_panel_width_for(width)
            - TOAST_MARGIN;
        let bar =
            self.channel_bar_height_for(height) + self.tags_height_for(height) + PLAYER_BAR_HEIGHT;
        let bottom = f32::from(self.window_bounds.origin.y) + height - bar - TOAST_MARGIN;
        let top = (bottom - stack).max(f32::from(self.window_bounds.origin.y));
        Bounds {
            origin: point(px(right - TOAST_WIDTH), px(top)),
            size: size(px(TOAST_WIDTH), px(stack)),
        }
    }

    fn hover_chat_emote(
        &mut self,
        emote: Emote,
        hovered: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !hovered {
            if self
                .emote_hover
                .as_ref()
                .is_some_and(|hover| hover.emote.id == emote.id)
            {
                self.close_emote_card(cx);
                self.emote_hover = None;
                cx.notify();
            }
            return;
        }

        if !emote.seven_tv
            || self
                .emote_hover
                .as_ref()
                .is_some_and(|hover| hover.emote.id == emote.id)
        {
            return;
        }

        self.close_emote_card(cx);
        self.ensure_emote_card_image(&emote, cx);
        self.emote_hover = Some(EmoteHover {
            emote,
            point: window.mouse_position(),
            since: Instant::now(),
            shown: false,
        });
        cx.notify();
    }

    fn close_emote_card(&mut self, cx: &mut Context<Self>) {
        let card_id = self
            .emote_hover
            .as_ref()
            .map(|hover| hover.emote.id.clone());
        if let Some(card_id) = card_id {
            // A pending card load still holds the fallback chain, so leaving
            // and returning before it fails does not drop the 1x/static
            // retries. The successful or exhausted chain clears the state.
            let key = emote_card_key(&card_id);
            if !self.image_is_pending(&key) {
                self.emote_card_fallbacks.remove(&card_id);
            }
        }
        if let Some(handle) = self.emote_card.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn open_emote_card(&mut self, cx: &mut Context<Self>) {
        let Some(hover) = self.emote_hover.as_mut() else {
            return;
        };
        hover.shown = true;
        let emote = hover.emote.clone();
        let anchor = hover.point;

        let width = EMOTE_CARD_WIDTH;
        let height = EMOTE_CARD_HEIGHT;
        let origin = self.window_bounds.origin;
        let mut left = f32::from(origin.x) + f32::from(anchor.x) - width * 0.5;
        let mut top = f32::from(origin.y) + f32::from(anchor.y) - height - 14.0;

        let display = cx.displays().into_iter().find(|display| {
            let bounds = display.bounds();
            origin.x >= bounds.origin.x
                && origin.x < bounds.origin.x + bounds.size.width
                && origin.y >= bounds.origin.y
                && origin.y < bounds.origin.y + bounds.size.height
        });
        let display_id = display.as_ref().map(|display| display.id());
        let display_bounds = display.map(|display| display.bounds());

        if let Some(bounds) = display_bounds {
            let min_left = f32::from(bounds.origin.x) + 8.0;
            let max_left = f32::from(bounds.origin.x) + f32::from(bounds.size.width) - width - 8.0;
            left = left.clamp(min_left, max_left.max(min_left));
            let min_top = f32::from(bounds.origin.y) + 8.0;
            if top < min_top {
                top = f32::from(origin.y) + f32::from(anchor.y) + 18.0;
            }
            let max_top = f32::from(bounds.origin.y) + f32::from(bounds.size.height) - height - 8.0;
            top = top.min(max_top.max(min_top)).max(min_top);
        }

        let emote_id = emote.id.clone();
        let image = self.images.get(&emote_card_key(&emote.id)).cloned();
        let mut owner = emote.owner.clone();
        if owner.is_none() {
            owner = self.emote_owners.get(&emote.id).cloned().flatten();
        }
        if emote.owner.is_none() && !self.emote_owners.contains_key(&emote.id) {
            self.emote_owners.insert(emote.id.clone(), None);
            let emote_id = emote.id.clone();
            cx.spawn(async move |this, cx| {
                let fetch_id = emote_id.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { SevenTv::new().emote_owner(&fetch_id) })
                    .await;

                this.update(cx, |this, cx| {
                    let owner = result.ok().flatten();
                    this.emote_owners.insert(emote_id.clone(), owner.clone());
                    if let Some(handle) = this.emote_card.as_ref() {
                        let _ = handle.update(cx, |view, _, cx| {
                            if view.id == emote_id {
                                view.owner = owner.clone();
                                cx.notify();
                            }
                        });
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }

        let name = emote.name.clone();
        let bounds = Bounds {
            origin: point(px(left), px(top)),
            size: size(px(width), px(height)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            window_decorations: Some(WindowDecorations::Client),
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };

        let previous_foreground = win32::foreground_window();
        let opened = cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = win32::window_handle(window) {
                win32::make_preview_window(hwnd);
            }
            window.set_window_title("Spectate emote");
            cx.new(|_| EmoteCardView {
                id: emote_id.clone(),
                name,
                owner,
                image,
                total: None,
                started: Instant::now(),
                frame_due: None,
                global: emote.global,
            })
        });

        match opened {
            Ok(handle) => {
                if let Some(previous) = previous_foreground {
                    win32::restore_foreground_window(previous);
                }
                if let Some(hwnd) = handle
                    .update(cx, |_, window, _| win32::window_handle(window))
                    .ok()
                    .flatten()
                {
                    win32::raise_preview_window(hwnd);
                }
                self.emote_card = Some(handle);
            }
            Err(err) => tracing::warn!(error = %err, "could not open the emote card"),
        }
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let paused = self
            .mpv
            .as_ref()
            .and_then(|mpv| mpv.stats().paused)
            .unwrap_or(false);
        if let Some(mpv) = self.mpv.as_mut()
            && let Err(err) = mpv.set_paused(toggled_pause(paused))
        {
            tracing::warn!(error = %err, "could not toggle pause");
        }
        cx.notify();
    }

    /// Start the next sleep duration, or turn the timer off after 90 minutes.
    /// A manual pause does not cancel it; only the deadline, this button, or a
    /// channel switch clears it.
    fn cycle_sleep_timer(&mut self, cx: &mut Context<Self>) {
        if self.mpv.is_none() {
            return;
        }
        self.sleep_timer.cycle(Instant::now());
        self.status = match self.sleep_timer.minutes_left(Instant::now()) {
            Some(minutes) => SharedString::from(format!(
                "Sleep timer set for {minutes} minutes. Playback then pauses and the stream stays connected."
            )),
            None => SharedString::from("Sleep timer off."),
        };
        self.status_is_error = false;
        cx.notify();
    }

    fn cancel_sleep_timer(&mut self, cx: &mut Context<Self>) {
        self.sleep_timer.cancel();
        self.status = SharedString::from("Sleep timer off.");
        self.status_is_error = false;
        cx.notify();
    }

    /// Tell the viewer once that space pauses and resumes. The status line is
    /// the only hint surface the shell has, so the note reuses it. It lives in
    /// the channel bar, a sibling of the sidebar, so a rail cannot hide it.
    fn note_space_pause(&mut self, cx: &mut Context<Self>) {
        if self.settings.space_pause_hint_seen {
            return;
        }
        self.settings.space_pause_hint_seen = true;
        self.persist_settings("space pause hint");
        self.status = SharedString::from("Space pauses and resumes playback.");
        self.status_is_error = false;
        cx.notify();
    }

    /// Re-resolve the channel instead of seeking a live HLS playlist by
    /// percent. An open-ended live playlist has no reliable duration, and a
    /// long pause can outlive the URL from the original resolve. The resolver
    /// returns a fresh edge, and start_chat keeps the same channel connected.
    fn go_live(&mut self, cx: &mut Context<Self>) {
        if self.current_vod.is_some() {
            return;
        }
        self.close_channel_search(cx);
        let Some((channel, fallback)) = self
            .session
            .as_ref()
            .map(|session| (session.channel.clone(), session.normal_url.clone()))
        else {
            return;
        };
        self.status = SharedString::from("Returning to live...");
        self.status_is_error = false;
        self.live_behind = None;
        self.start_resolve_with_fallback(channel, Some(fallback), cx);
        cx.notify();
    }

    /// Return to the live edge inside the playlist mpv already has. Nothing is
    /// re-resolved, no playlist is fetched, and chat keeps running. The seek
    /// goes to the end of the seekable range, or forward by the offset the
    /// rewind control recorded when mpv cannot report a range.
    fn jump_to_live(&mut self, cx: &mut Context<Self>) {
        if self.current_vod.is_some() || self.session.is_none() {
            return;
        }
        let stats = self.mpv.as_ref().map(|mpv| mpv.stats()).unwrap_or_default();
        let behind = self.live_behind;
        if live_edge::delay(stats.duration, stats.time_pos).is_none() && behind.is_none() {
            if stats.duration.is_some() && stats.time_pos.is_some() {
                // Measured, and the viewer is already at the edge.
                return;
            }
            // No range to measure or seek inside, so the reload is the only
            // way back. This is the one place the old path stays.
            self.go_live(cx);
            return;
        }
        let result = match self.mpv.as_mut() {
            Some(mpv) => match (live_edge::target(stats.duration), behind) {
                (Some(target), _) => Some(mpv.seek(target)),
                (None, Some(behind)) => Some(mpv.seek_relative(behind)),
                (None, None) => None,
            },
            None => None,
        };
        match result {
            Some(Ok(())) => {
                self.live_behind = None;
                self.status = SharedString::from("Back at the live edge.");
                self.status_is_error = false;
                cx.notify();
            }
            Some(Err(err)) => {
                // A range the playlist cannot seek inside is the one case for
                // the full reload: a fresh resolve lands on the newest segment.
                tracing::warn!(error = %err, "could not seek to the live edge; reloading");
                self.live_behind = None;
                self.go_live(cx);
            }
            None => {}
        }
    }

    /// Hide the video window and drop its decoding, or restore both without
    /// restarting the stream. Chat and the player bar stay in place.
    fn apply_audio_only(&mut self, audio_only: bool) {
        if let Some(mpv) = self.mpv.as_mut()
            && let Err(err) = mpv.set_audio_only(audio_only)
        {
            tracing::warn!(error = %err, "could not change audio-only mode");
        }
        if !audio_only && self.video_ready {
            // Video comes back on the frame mpv already has; it sends no new
            // playback restart for it.
            self.video_started = true;
        }
        self.show_video(!audio_only);
    }

    /// Step back inside the proxy's DVR window on live. The proxy playlist has
    /// no program date time, so this is a relative mpv seek, not a timestamp.
    fn live_seek_back(&mut self, cx: &mut Context<Self>) {
        if self.current_vod.is_some() {
            return;
        }
        let Some(behind) = live_seek_target(
            self.proxy_seekable,
            self.live_behind,
            self.proxy_window_seconds,
        ) else {
            self.status = SharedString::from(if self.proxy_seekable {
                "This is the oldest point you can rewind to."
            } else {
                "Rewind is not ready yet. It fills as the stream plays."
            });
            self.status_is_error = false;
            cx.notify();
            return;
        };
        let result = self.mpv.as_mut().map(|mpv| mpv.seek_relative(-10.0));
        match result {
            Some(Ok(())) => {
                self.live_behind = Some(behind);
                self.status = SharedString::from("Playing behind live.");
                self.status_is_error = false;
            }
            Some(Err(err)) => {
                tracing::warn!(error = %err, "could not step back in the proxy window");
                self.status = SharedString::from("Could not step back. Try again.");
                self.status_is_error = true;
            }
            None => {}
        }
        cx.notify();
    }

    /// The player bar sits on the bottom of the video pane, and the seek track
    /// is its first row. The preview window is placed just above that row.
    fn seek_track_top(&self, window: &Window) -> f32 {
        let fill = self.fill_progress();
        let bottom = self.bottom_margin(fill);
        f32::from(window.bounds().size.height) - bottom + 10.0
    }

    fn close_scrub_preview(&mut self, cx: &mut Context<Self>) {
        self.scrub_hover = None;
        self.scrub_hwnd = None;
        self.scrub_intent_at = None;
        self.scrub_intent_generation = self.scrub_intent_generation.wrapping_add(1);
        if let Some(handle) = self.scrub_preview.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn update_scrub_preview(&mut self, pointer_x: f32, window: &Window, cx: &mut Context<Self>) {
        let Some(time) = self.seek_preview_at(pointer_x, window) else {
            return;
        };
        let Some(video_id) = self.current_vod.as_ref().map(|vod| vod.id.clone()) else {
            return;
        };
        let Some(storyboard) = self.storyboard.as_ref() else {
            return;
        };
        let Some(tile) = storyboard.tile_at(time) else {
            return;
        };
        let Some(url) = storyboard.images.get(tile.image).cloned() else {
            return;
        };
        let (cols, rows, tile_width, tile_height) = (
            storyboard.cols,
            storyboard.rows,
            storyboard.tile_width,
            storyboard.tile_height,
        );

        let image_key = format!("storyboard:{video_id}:{}", tile.image);
        let image = self.images.get(&image_key).cloned();
        self.ensure_image(image_key.clone(), url.to_string(), cx);
        let muted = self
            .session
            .as_ref()
            .and_then(|session| muted_range_at(&session.muted, time));
        self.scrub_hover = Some(ScrubHover {
            time,
            tile,
            image_key,
            muted,
        });

        let origin = window.bounds().origin;
        let display = cx.displays().into_iter().find(|display| {
            let bounds = display.bounds();
            origin.x >= bounds.origin.x
                && origin.x < bounds.origin.x + bounds.size.width
                && origin.y >= bounds.origin.y
                && origin.y < bounds.origin.y + bounds.size.height
        });
        let display_id = display.as_ref().map(|display| display.id());
        let display_bounds = display.map(|display| display.bounds());

        let pane_left = f32::from(origin.x)
            + if self.video_fills_window() {
                0.0
            } else {
                self.sidebar_width_for(f32::from(window.bounds().size.width))
            };
        let pane_right = pane_left + self.video_pane_width(window);

        let mut left = f32::from(origin.x) + pointer_x - SCRUB_PREVIEW_WIDTH * 0.5;
        left = left.clamp(
            pane_left + 4.0,
            (pane_right - SCRUB_PREVIEW_WIDTH - 4.0).max(pane_left + 4.0),
        );
        let mut top =
            f32::from(origin.y) + self.seek_track_top(window) - SCRUB_PREVIEW_HEIGHT - 6.0;
        if let Some(display) = display_bounds {
            let min_left = f32::from(display.origin.x) + 6.0;
            let max_left = f32::from(display.origin.x) + f32::from(display.size.width)
                - SCRUB_PREVIEW_WIDTH
                - 6.0;
            left = left.clamp(min_left, max_left.max(min_left));
            top = top.max(f32::from(display.origin.y) + 6.0);
        }

        if let Some(handle) = self.scrub_preview.as_ref() {
            let _ = handle.update(cx, |view, _, cx| {
                view.image = image;
                view.sprite_width = cols as f32 * tile_width;
                view.sprite_height = rows as f32 * tile_height;
                view.tile = tile;
                view.time = time;
                view.muted = muted;
                cx.notify();
            });
            if let Some(hwnd) = self.scrub_hwnd {
                // SetWindowPos takes physical pixels; GPUI bounds are logical.
                let scale = window.scale_factor();
                win32::move_window(
                    hwnd,
                    (left * scale).round() as i32,
                    (top * scale).round() as i32,
                );
            }
            return;
        }

        let bounds = Bounds {
            origin: point(px(left), px(top)),
            size: size(px(SCRUB_PREVIEW_WIDTH), px(SCRUB_PREVIEW_HEIGHT)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            window_decorations: Some(WindowDecorations::Client),
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };

        let sprite_width = cols as f32 * tile_width;
        let sprite_height = rows as f32 * tile_height;
        let previous_foreground = win32::foreground_window();
        let opened = cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = win32::window_handle(window) {
                win32::make_preview_window(hwnd);
            }
            window.set_window_title("Spectate preview");
            cx.new(|_| ScrubPreviewView {
                image,
                sprite_width,
                sprite_height,
                tile,
                time,
                muted,
            })
        });

        match opened {
            Ok(handle) => {
                if let Some(previous) = previous_foreground {
                    win32::restore_foreground_window(previous);
                }
                let hwnd = handle
                    .update(cx, |_, window, _| win32::window_handle(window))
                    .ok()
                    .flatten();
                if let Some(hwnd) = hwnd {
                    win32::raise_preview_window(hwnd);
                }
                self.scrub_hwnd = hwnd;
                self.scrub_preview = Some(handle);
            }
            Err(err) => tracing::warn!(error = %err, "could not open the preview window"),
        }
    }

    /// The popup renders on its own window, so an image that was still loading
    /// when it opened is wired in once the fetch finishes.
    fn sync_scrub_preview(&mut self, cx: &mut Context<Self>) {
        if self.current_vod.is_none() || self.scrub_hover.is_none() {
            if self.scrub_preview.is_some() {
                self.close_scrub_preview(cx);
            }
            return;
        }

        let Some(hover) = self.scrub_hover.as_ref() else {
            return;
        };
        let Some(image) = self.images.get(&hover.image_key).cloned() else {
            return;
        };
        let Some(handle) = self.scrub_preview.as_ref() else {
            return;
        };
        let tile = hover.tile;
        let time = hover.time;
        let muted = hover.muted;

        let _ = handle.update(cx, |view, _, cx| {
            view.muted = muted;
            if view.image.is_none() {
                view.image = Some(image);
                view.tile = tile;
                view.time = time;
                cx.notify();
            }
        });
    }

    fn hovered_preview(&self) -> Option<(String, String)> {
        let hover = self.follow_hover.as_ref()?;
        if !hover.shown {
            return None;
        }
        let channel = self
            .followed
            .iter()
            .find(|channel| channel.login == hover.login && channel.live)?;
        let url = preview_url(channel.thumbnail_url.as_deref()?);
        Some((preview_key(&url), url))
    }

    fn quality_for(&self, channel: &str) -> Option<String> {
        start_quality(self.settings.remember_quality, &self.settings, channel).map(str::to_string)
    }

    /// Whether the drawer's automatic row means what is playing: no hand pick
    /// this session and no saved rendition this stream offers.
    fn quality_auto(&self) -> bool {
        let Some(session) = self.session.as_ref() else {
            return true;
        };
        let offered: Vec<String> = session
            .quality_chips()
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        quality_auto(
            self.quality_pinned,
            self.quality_for(&session.channel).as_deref(),
            &offered,
        )
    }

    fn remember_channel_quality(&mut self, channel: &str, quality: &str) {
        self.settings.remember_quality(channel, quality);
    }

    /// The drawer's first row: go back to the app's own pick and drop the
    /// channel's saved rendition. A VOD pick is not a channel preference, so a
    /// VOD clears nothing, the same rule `should_remember_quality` states.
    fn choose_best_available(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let channel = session.channel.clone();
        let vod = session.vod;
        let current = session.selected.clone();
        let Some(best) =
            spectate_twitch::pick_variant(&session.master, None).map(|variant| variant.id.clone())
        else {
            return;
        };

        self.quality_pinned = false;
        self.adaptive_note = None;
        self.adaptive.reset();
        if !vod {
            self.settings.forget_quality(&channel);
            self.persist_settings("quality");
        }
        if best != current {
            self.apply_quality(best, false, cx);
        } else {
            self.set_quality_open(false, cx);
            cx.notify();
        }
    }

    /// Restores this channel's own volume and mute when it has them; otherwise
    /// the global audio state applies. The channel choice wins.
    fn apply_channel_volume(&mut self, channel: &str) {
        let channel_prefs = self
            .settings
            .channel_prefs
            .get(&spectate_store::channel_key(channel))
            .cloned();
        let resolved = resolve_audio(
            self.settings.sane_volume(),
            self.settings.muted,
            self.last_volume,
            channel_prefs,
        );
        self.muted = resolved.muted;
        self.last_volume = resolved.last_volume;
    }

    fn vod_resume_position(&self, vod: &Vod) -> Option<f64> {
        if self.vod_start_over.as_deref() == Some(vod.id.as_str()) {
            return None;
        }
        resume_position(
            vod.length_seconds,
            self.settings.vod_positions.get(&vod.id).copied(),
            self.settings.vod_resume,
        )
    }

    fn save_vod_position(&mut self) {
        if !self.video_ready {
            return;
        }
        let Some(vod) = self.current_vod.as_ref() else {
            return;
        };
        let video_id = vod.id.clone();
        let duration = vod.length_seconds as f64;
        let Some(position) = self.mpv.as_ref().and_then(|mpv| mpv.stats().time_pos) else {
            return;
        };
        if !position.is_finite() {
            return;
        }

        let changed = if position < 1.0 || (duration > 0.0 && position >= duration - 10.0) {
            self.settings.vod_positions.remove(&video_id).is_some()
        } else {
            let previous = self.settings.vod_positions.get(&video_id).copied();
            if previous.is_some_and(|previous| (previous - position).abs() < 1.0) {
                false
            } else {
                self.settings.set_vod_position(&video_id, position);
                true
            }
        };

        if changed {
            self.persist_settings("VOD position");
        }
    }

    fn begin_session(&mut self, resolved: Resolved, vod: Option<Vod>, cx: &mut Context<Self>) {
        // A session change owns its proxy and ad poll; the old ones stop with
        // the old stream.
        if let Some(cancel) = self.ad_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        if let Some(cancel) = self.vod_info_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.drop_proxy(cx);
        self.recover_at = None;
        let channel = resolved.channel.clone();
        let selected = resolved.selected.clone();
        let is_vod = vod.is_some();
        let web_session = resolved.web_session;
        tracing::info!(
            channel = %channel,
            variant = %selected.id,
            resolution = ?selected.resolution,
            web_session,
            vod = is_vod,
            "playback session starting"
        );
        let resume_at = vod.as_ref().and_then(|vod| self.vod_resume_position(vod));
        self.vod_start_over = None;
        self.apply_channel_volume(&channel);
        if let Some(vod) = vod.as_ref() {
            remember_vod(
                &mut self.settings.vod_history,
                VodHistoryEntry {
                    id: vod.id.clone(),
                    channel: channel.clone(),
                    title: vod.title.clone(),
                    length_seconds: vod.length_seconds,
                    published_at: vod.published_at.clone(),
                    thumbnail_url: vod.thumbnail_url.clone(),
                    game: vod.game.clone(),
                },
            );
            self.persist_settings("watch history");
        }
        self.close_scrub_preview(cx);
        let removed = self.images.remove_prefix("storyboard:");
        self.release_images(removed);
        self.deferred_images
            .retain(|(key, _)| !key.starts_with("storyboard:"));
        self.storyboard = None;
        self.current_vod = vod;
        self.pending_seek = resume_at;
        self.last_vod_save = Instant::now();

        // The resolved rendition is not a viewer choice. Persisting it here
        // would overwrite a saved 2K or 720p preference with the fallback the
        // resolver happened to pick.

        // The Audio rendition is the only audio-only switch now, so the mode
        // follows the rendition this session starts on. A channel whose saved
        // quality is a video one gets its video window back.
        let audio_only = audio_only_for(&selected.id);
        if self.settings.audio_only != audio_only {
            self.settings.audio_only = audio_only;
            self.persist_settings("audio only");
        }

        let generation = self
            .session
            .as_ref()
            .map(|session| session.ad_generation)
            .unwrap_or(0)
            + 1;
        let channel_id = resolved.info.channel_id.clone();
        // mpv is handed the proxy's loopback master, never the Twitch URL.
        let proxy_url = if is_vod {
            None
        } else {
            self.start_hls_proxy(&resolved)
        };

        self.session = Some(PlaybackSession {
            channel: channel.clone(),
            master: resolved.master,
            master_text: resolved.master_text,
            selected: selected.id.clone(),
            normal_url: selected.url.clone(),
            clean_backup: false,
            clean_attempt: 0,
            in_break: false,
            low_quality: false,
            clean_pending: false,
            clean_retry_at: None,
            ad_generation: generation,
            ad_errors: 0,
            vod: is_vod,
            muted: Vec::new(),
            web_session,
            quality_chips: QualityChips::default(),
        });

        if !is_vod {
            self.vod_speed = 1.0;
        }
        let first_url = proxy_url.as_ref().unwrap_or(&selected.url);
        self.start_playback(first_url, &channel, cx);
        if is_vod {
            self.stop_chat(cx);
            self.vod_channel_id = channel_id.clone();
            if self.settings.vod_chat {
                self.start_vod_replay(cx);
            } else {
                self.chat_status = SharedString::from("VOD chat replay is off.");
            }
            self.set_vods_open(false);
            self.fit_video();

            // The seek bar is useful without mute metadata, so this runs after
            // playback starts and never blocks the VOD from opening.
            if let Some(video_id) = self.current_vod.as_ref().map(|vod| vod.id.clone()) {
                let generation = self.resolve_generation;
                let selected_id = video_id.clone();
                if let Some(cancel) = self.vod_info_cancel.take() {
                    cancel.store(true, Ordering::Release);
                }
                let cancel = Arc::new(AtomicBool::new(false));
                self.vod_info_cancel = Some(cancel.clone());
                cx.spawn(async move |this, cx| {
                    let muted_client = Client::for_metadata().with_cancel(cancel.clone());
                    let storyboard_client = Client::for_metadata().with_cancel(cancel);
                    let muted_id = video_id.clone();
                    let storyboard_id = video_id;
                    let muted = cx.background_executor().spawn(async move {
                        muted_client.vod_muted_segments(&muted_id)
                    });
                    let storyboard = cx.background_executor().spawn(async move {
                        storyboard_client.vod_storyboard(&storyboard_id)
                    });
                    let result = (muted.await, storyboard.await);

                    this.update(cx, |this, cx| {
                        if this.resolve_generation != generation {
                            return;
                        }
                        let (muted, storyboard) = result;
                        let still_playing = this
                            .current_vod
                            .as_ref()
                            .is_some_and(|vod| vod.id == selected_id);
                        if still_playing {
                            match storyboard {
                                Ok(storyboard) => {
                                    tracing::info!(
                                        sheets = storyboard.images.len(),
                                        "VOD storyboard loaded"
                                    );
                                    this.storyboard = Some(storyboard);
                                }
                                Err(err) => {
                                    tracing::warn!(error = %err, "could not load the VOD storyboard");
                                }
                            }
                        }
                        if let Some(session) = this.session.as_mut() {
                            match muted {
                                Ok(segments) => {
                                    let muted = merge_muted(&segments);
                                    tracing::info!(
                                        segments = segments.len(),
                                        stretches = muted.len(),
                                        "VOD muted ranges loaded"
                                    );
                                    session.muted = muted;
                                }
                                Err(err) => {
                                    tracing::warn!(error = %err, "could not load VOD muted ranges");
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        } else {
            self.start_chat(&channel, cx);
            if let Some(channel_id) = channel_id {
                self.start_seven_tv(channel_id, cx);
            }
            // The proxy splices the break itself; the direct path keeps the
            // poll-and-reload fallback. A fixture has no break to poll for, so
            // the smoke run keeps its work on loopback.
            #[cfg(debug_assertions)]
            let poll_ads = self.proxy.is_none() && crate::fixture::playlist_url().is_none();
            #[cfg(not(debug_assertions))]
            let poll_ads = self.proxy.is_none();
            if poll_ads {
                self.watch_ads(cx);
            }
        }
    }

    /// Start the local HLS proxy for a freshly resolved live session. It runs
    /// by default in release builds and follows the setting in any build.
    fn start_hls_proxy(&mut self, resolved: &Resolved) -> Option<Url> {
        self.start_hls_proxy_with(
            &resolved.channel,
            &resolved.master_text,
            &resolved.master,
            &resolved.selected,
        )
    }

    fn start_hls_proxy_with(
        &mut self,
        channel: &str,
        master_text: &str,
        master: &MasterPlaylist,
        selected: &Variant,
    ) -> Option<Url> {
        if !hls_proxy_enabled(&self.settings) {
            return None;
        }

        let index = master
            .variants
            .iter()
            .position(|variant| variant.id == selected.id)
            .unwrap_or(0);
        let config = ProxyConfig::live(
            channel.to_string(),
            index,
            selected.clone(),
            selected.url.clone(),
            master_text.to_string(),
            self.auth
                .as_ref()
                .map(|auth| (auth.token.clone(), is_web_login(&auth.client_id))),
        );
        // The debug self check injects one fault. An ordinary launch never
        // sets it, and a release build does not have the field.
        #[cfg(debug_assertions)]
        let config = {
            let mut config = config;
            config.fault_after = self.proxy_fault.take();
            config
        };

        match Proxy::start(config) {
            Ok(proxy) => {
                let url = proxy.playlist_url().clone();
                tracing::info!(
                    channel = %channel,
                    variant = %selected.id,
                    "local HLS proxy started"
                );
                self.proxy = Some(proxy);
                self.proxy_shown = Some((false, false));
                self.proxy_seekable = false;
                self.proxy_window_seconds = 0.0;
                Some(url)
            }
            Err(err) => {
                // A proxy failure must not take playback down: the direct
                // URL remains a working fallback.
                tracing::warn!(error = %err, "local HLS proxy failed; streaming directly");
                None
            }
        }
    }

    /// Mirror the proxy's break state into the status bar, and fall back to
    /// the direct stream when the proxy gives up. Returns true when the shown
    /// state changed.
    fn update_proxy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proxy) = self.proxy.as_ref() else {
            return false;
        };
        let status = proxy.status();
        let window_changed = self.proxy_seekable != status.window.seekable
            || self.proxy_window_seconds != status.window.seconds;
        self.proxy_seekable = status.window.seekable;
        self.proxy_window_seconds = status.window.seconds;

        if let Some(fatal) = status.fatal.clone() {
            tracing::warn!(error = %fatal, "local HLS proxy stopped; streaming directly");
            self.drop_proxy(cx);
            // The direct start below is this attempt. A ladder retry that was
            // already queued would fire a moment later and resolve over it, so
            // it goes the way `retry_failure` clears one before its attempt.
            self.recover_at = None;
            let Some((url, channel)) = self
                .session
                .as_ref()
                .map(|session| (session.normal_url.clone(), session.channel.clone()))
            else {
                return false;
            };
            self.start_playback(&url, &channel, cx);
            self.watch_ads(cx);
            // The switch runs here so a playing stream is not left on a dead
            // proxy. The action stays up for a picture that did not follow it.
            let notice = failure::proxy_stopped(true);
            self.status = SharedString::from(notice.display());
            self.status_is_error = false;
            self.failure = Some(notice);
            return true;
        }

        let shown = (status.in_break, status.preview);
        if self.proxy_shown == Some(shown) {
            return window_changed;
        }
        self.proxy_shown = Some(shown);
        self.status = if status.in_break && status.preview {
            SharedString::from("Ad break. Full quality unavailable; playing a low-quality preview.")
        } else if status.in_break {
            SharedString::from("Ad break. Playing a clean stream through the break.")
        } else {
            SharedString::from("Ad break over.")
        };
        self.status_is_error = false;
        true
    }

    /// Arm the watchdog that recovers a load which never reaches FileLoaded.
    /// Every load path calls this, so a new load cannot drift.
    fn arm_load_watchdog(&mut self) {
        self.loading = true;
        self.loading_since = Some(Instant::now());
    }

    fn start_playback(&mut self, url: &Url, channel: &str, cx: &mut Context<Self>) {
        self.playing_channel = Some(channel.to_string());
        self.failure = None;
        self.status = if self.current_vod.is_some() {
            SharedString::from("Tuning VOD...")
        } else {
            SharedString::from(format!("Tuning {channel}..."))
        };
        self.status_is_error = false;
        self.video_ready = false;
        self.video_started = false;
        self.arm_load_watchdog();
        self.muted_skip_at = None;
        self.live_behind = None;
        self.adaptive.reset();
        self.adaptive_note = None;
        self.quality_pinned = false;
        self.quality_ceiling = None;
        self.show_video(false);

        if self.hwnd.is_none() {
            self.status = SharedString::from("Could not show the video. Restart Spectate.");
            self.status_is_error = true;
            self.loading = false;
            self.loading_since = None;
            cx.notify();
            return;
        }

        let Some(video) = self.ensure_video_window() else {
            self.status = SharedString::from("Could not show the video. Restart Spectate.");
            self.status_is_error = true;
            self.loading = false;
            self.loading_since = None;
            cx.notify();
            return;
        };

        // The host stays hidden until mpv reports its first frame. Shown
        // before that, it carries mpv's output window with nothing in it, and
        // an unpainted window is a hole onto the desktop.
        self.fit_video();

        // MPV startup connects to named pipes and can wait seconds. Keep the
        // native host setup here, but start the process on a worker and carry
        // a generation so a late start cannot replace a newer request.
        self.playback_generation += 1;
        let generation = self.playback_generation;
        if let Some(cancel) = self.playback_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.playback_cancel = Some(cancel.clone());

        if let Some(mpv) = self.mpv.take() {
            self.retire_mpv(mpv, cx);
        }
        self.muted_badge = false;

        let options = playback_options(self.mpv_path.clone(), video as u64, &self.settings);
        let url = url.clone();
        let volume = if self.muted {
            0.0
        } else {
            self.last_volume.max(1.0)
        };
        let speed = if self.current_vod.is_some() {
            self.vod_speed
        } else {
            1.0
        };

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut mpv = Mpv::spawn_cancellable(options, cancel)?;
                    mpv.load(&url, false)?;
                    if let Err(err) = mpv.set_volume(volume) {
                        tracing::warn!(error = %err, "could not restore volume");
                    }
                    if let Err(err) = mpv.set_speed(speed) {
                        tracing::warn!(error = %err, "could not restore speed");
                    }
                    Ok::<Mpv, spectate_player::Error>(mpv)
                })
                .await;

            this.update(cx, |this, cx| {
                this.finish_playback_start(generation, result, cx)
            })
            .ok();
        })
        .detach();

        cx.notify();
    }

    fn finish_playback_start(
        &mut self,
        generation: u64,
        result: Result<Mpv, spectate_player::Error>,
        cx: &mut Context<Self>,
    ) {
        if self.playback_generation != generation {
            if let Ok(mpv) = result {
                self.retire_mpv(mpv, cx);
            }
            return;
        }

        match result {
            Ok(mpv) => {
                self.mpv = Some(mpv);
                self.playback_cancel = None;
                self.video_fitted = false;
                self.video_fit = None;
                self.apply_audio_only(self.settings.audio_only);
                self.fit_video();
            }
            Err(spectate_player::Error::Cancelled) => {}
            Err(err) => {
                tracing::error!(error = %err, "could not start mpv");
                self.playback_cancel = None;
                self.loading = false;
                self.loading_since = None;
                self.show_video(false);
                self.status_is_error = true;
                let notice = if self.session.as_ref().is_some_and(|session| !session.vod) {
                    let delay = self.recovery_backoff.next_delay();
                    self.recovery_attempt = self.recovery_backoff.attempt();
                    self.recovery_delay = delay;
                    self.recover_at = Some(Instant::now() + delay);
                    failure::with_retry(failure::player_stopped(), delay.as_secs())
                } else {
                    failure::player_stopped()
                };
                self.status = SharedString::from(notice.display());
                self.failure = Some(notice);
            }
        }

        cx.notify();
    }

    /// Child kill and wait are bounded but can still block; retire a replaced
    /// player on the background pool rather than on the UI thread.
    fn retire_mpv(&self, mpv: Mpv, cx: &mut Context<Self>) {
        cx.background_executor()
            .spawn(async move { drop(mpv) })
            .detach();
    }

    fn stop_playback(&mut self, cx: &mut Context<Self>) {
        self.save_vod_position();
        self.playback_generation += 1;
        if let Some(cancel) = self.playback_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        if let Some(cancel) = self.ad_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        if let Some(cancel) = self.vods_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        if let Some(cancel) = self.vod_info_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.drop_proxy(cx);
        if let Some(mpv) = self.mpv.take() {
            self.retire_mpv(mpv, cx);
            tracing::info!("playback stopped");
        }
        if let Some(video) = self.video_hwnd {
            win32::clear_video_frame(video);
        }
        self.reload_window = None;
        if self.vod_replay.take().is_some() {
            self.clear_chat_rows(cx);
            self.chat_status = SharedString::from("Chat offline");
            self.reset_chat_follow();
        }

        self.playing_channel = None;
        self.current_vod = None;
        self.close_quality_now();
        self.seek_preview = None;
        self.pending_seek = None;
        self.muted_badge = false;
        self.storyboard = None;
        self.scrub_hover = None;
        self.scrub_hwnd = None;
        let removed = self.images.remove_prefix("storyboard:");
        self.release_images(removed);
        self.deferred_images
            .retain(|(key, _)| !key.starts_with("storyboard:"));
        self.video_fitted = false;
        self.video_fit = None;
        self.video_ready = false;
        self.video_started = false;
        self.loading = false;
        self.loading_since = None;
        self.show_video(false);
    }

    fn load_url(
        &mut self,
        url: &Url,
        label: &str,
        start_paused: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(mpv) = self.mpv.as_mut() {
            match mpv.load(url, start_paused) {
                Ok(()) => {
                    // The new file tears the old output window down. Keep the
                    // host hidden until the new frame is up.
                    self.video_started = false;
                    self.video_ready = false;
                    self.show_video(false);
                    self.arm_load_watchdog();
                    self.status = SharedString::from(label.to_string());
                    self.status_is_error = false;
                    cx.notify();
                    true
                }
                Err(err) => {
                    tracing::warn!(error = %err, "could not switch playlist");
                    self.status = SharedString::from("Could not switch streams. Try again.");
                    self.status_is_error = true;
                    cx.notify();
                    false
                }
            }
        } else if let Some(channel) = self.playing_channel.clone() {
            self.start_playback(url, &channel, cx);
            true
        } else {
            false
        }
    }

    fn ensure_video_window(&mut self) -> Option<isize> {
        if let Some(video) = self.video_hwnd {
            return Some(video);
        }

        let owner = self.hwnd?;
        let video = win32::create_video_window(owner)?;
        tracing::info!(video, owner, "video window created");
        self.video_hwnd = Some(video);
        self.video_fit = None;
        self.fit_video();
        Some(video)
    }

    /// Bring the host back once mpv has a frame. A host shown before that
    /// carries mpv's output window with nothing in it, and an unpainted window
    /// is a hole onto the desktop.
    fn show_video_first_frame(&mut self) {
        if self.settings.audio_only {
            return;
        }
        let was_visible = self.video_visible;
        self.video_started = true;
        self.fit_video();
        self.show_video(true);
        if !was_visible
            && self.video_visible
            && let Some(video) = self.video_hwnd
        {
            // A same-size show can leave mpv's output unpainted.
            win32::refresh_video_window(video);
        }
    }

    fn show_video(&mut self, show: bool) {
        // Nothing to show before mpv's first frame.
        if show && !self.video_started {
            return;
        }
        // The sheet has to cover the app, and the video is its own window above
        // the shell. A playback restart behind the sheet stays hidden until it
        // closes.
        if show && self.settings_open {
            return;
        }
        // The login panel is drawn inside the shell, so the video window above
        // the shell would cover it. A playback restart behind the panel stays
        // hidden; close_login's restore_video brings the frame back, and it
        // needs video_started, which the first-frame path sets first.
        if show && self.login_open {
            return;
        }
        // The shortcut panel is drawn inside the shell too. A load that
        // finishes while it is up must not put the video back over it.
        if show && (self.shortcuts_open || self.switcher_open) {
            return;
        }
        // A wake retry can start while the app is minimized. The video window
        // waits for its owner, the same way the poll keeps it hidden there.
        if show && self.hwnd.is_some_and(win32::is_window_minimized) {
            return;
        }
        if self.video_visible == show {
            return;
        }
        self.video_visible = show;

        if let (Some(owner), Some(video)) = (self.hwnd, self.video_hwnd) {
            // A hide with no end of file is either the owner minimized or a
            // sheet or audio-only switch. Naming the minimize case keeps the
            // two apart in the log.
            let minimized = win32::is_window_minimized(owner);
            win32::show_video_window(owner, video, show);
            tracing::info!(show, minimized, "video window visibility");
        }
    }

    /// mpv keeps its last fifty messages in memory. When a live file ends on
    /// its own, that tail is the only record of why ffmpeg stopped: a failed
    /// playlist reload, an upstream status, or a real end of stream.
    /// Take a copy of the last frame mpv is showing before the player is
    /// replaced. mpv holds its own last frame after an `end-file` (keep-open),
    /// so there is a picture to take; the host window paints it from the kill
    /// until the next load starts.
    fn capture_hold_frame(&mut self) {
        let (Some(mpv), Some(video)) = (self.mpv.as_mut(), self.video_hwnd) else {
            return;
        };
        let path = hold_frame_path();
        if let Err(err) = mpv.screenshot_to_file(&path) {
            tracing::warn!(error = %err, "could not ask mpv for the last frame");
            return;
        }

        // mpv writes the file and then replies, but that reply is drained on
        // the control thread, so watch the file instead of waiting there. A
        // slow decode must not block the event loop.
        std::thread::spawn(move || {
            for _ in 0..40 {
                if let Ok(frame) = image::open(&path) {
                    let frame = frame.to_rgba8();
                    win32::hold_video_frame(video, frame.as_raw(), frame.width(), frame.height());
                    tracing::info!(
                        width = frame.width(),
                        height = frame.height(),
                        "holding the last frame through the reconnect"
                    );
                    let _ = std::fs::remove_file(&path);
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let _ = std::fs::remove_file(&path);
            tracing::warn!("mpv wrote no frame to hold");
        });
    }

    /// Reload the same proxy playlist after a live end of file. A local read
    /// failure is not the stream ending, and the proxy still holds its window,
    /// so asking it again is cheaper than resolving the channel and starting a
    /// new proxy. The full recovery is the fallback after two failures in
    /// thirty seconds, which also covers a proxy session that really is dead.
    fn reload_in_place(&mut self) -> bool {
        let Some(proxy) = self.proxy.as_ref() else {
            return false;
        };
        if proxy.status().fatal.is_some() {
            return false;
        }

        let Some(next) = next_reload(self.reload_window, Instant::now()) else {
            return false;
        };

        let url = proxy.playlist_url().clone();
        let Some(mpv) = self.mpv.as_mut() else {
            return false;
        };
        if let Err(err) = mpv.load(&url, false) {
            tracing::warn!(error = %err, "could not reload the proxy playlist");
            return false;
        }

        self.video_started = false;
        self.video_ready = false;
        self.show_video(false);
        self.arm_load_watchdog();
        self.reload_window = Some(next);
        tracing::info!(attempt = next.1, "reloading the same proxy playlist");
        true
    }

    /// Put the app in its offline state: no player, no ladder, no retries. The
    /// caller sets the notice that names the channel.
    fn stop_offline(&mut self, cx: &mut Context<Self>) {
        self.recover_at = None;
        self.recovery_backoff.reset();
        self.recovery_attempt = 0;
        self.recovery_delay = Duration::ZERO;
        self.recovering = false;
        live_end_reset(&mut self.live_end_retries);
        // The channel is gone, so the player goes too. Left running it reports
        // the same end again, and every report would ask Twitch once more.
        self.stop_playback(cx);
        self.show_video(false);
    }

    /// A live file that ends on its own is a dropped stream, not the end of
    /// the broadcast. Keep the last frame up, reload the cheap local proxy
    /// first, then recover the channel. The retries stop after
    /// `LIVE_END_RETRIES`, so a stream that never comes back shows the error
    /// state instead of a frozen frame.
    fn live_end(&mut self, reason: &str, cx: &mut Context<Self>) {
        if !next_live_end_attempt(&mut self.live_end_retries) {
            tracing::warn!(
                attempts = self.live_end_retries,
                "live stream did not come back; stopping the reconnect"
            );
            self.recover_at = None;
            // Stop the player too. A dead stream that keeps its file open
            // reports the end again, which would re-enter this branch every
            // few seconds and read as a retry loop.
            self.stop_playback(cx);
            self.video_ready = false;
            self.video_started = false;
            self.show_video(false);
            let notice = failure::stream_did_not_start();
            self.status = SharedString::from(notice.display());
            self.status_is_error = true;
            self.failure = Some(notice);
            return;
        }

        tracing::warn!(
            attempt = self.live_end_retries,
            reason = %reason,
            "live stream ended; reconnecting"
        );
        if reason == "eof" {
            self.log_mpv_tail(reason);
        }
        self.video_ready = false;
        self.capture_hold_frame();
        if self.reload_in_place() {
            self.status = SharedString::from("Reloading...");
            self.status_is_error = false;
            return;
        }
        self.status = if reason == "eof" {
            SharedString::from("Reconnecting...")
        } else {
            SharedString::from(format!("Reconnecting after {reason}..."))
        };
        self.status_is_error = false;
        self.schedule_recovery(cx);
    }

    fn log_mpv_tail(&self, reason: &str) {
        let Some(mpv) = self.mpv.as_ref() else {
            return;
        };
        let lines = mpv.recent_log();
        tracing::warn!(reason = %reason, lines = lines.len(), "mpv log at end of file");
        for line in lines {
            tracing::warn!(mpv = %line, "mpv log");
        }
    }

    fn fit_video(&mut self) {
        let (Some(owner), Some(video)) = (self.hwnd, self.video_hwnd) else {
            return;
        };

        let fill = self.fill_progress();
        let visible = 1.0 - fill;
        let width = f32::from(self.window_bounds.size.width);
        let left = (self.sidebar_width_for(width) * visible).round();
        let top = (TOP_BAR_HEIGHT * visible).round();
        let right = if self.fullscreen {
            self.right_panel_width_for(width).round()
        } else {
            (self.right_panel_width_for(width) * visible).round()
        };
        let bottom = self.bottom_margin(fill);

        let fit = VideoFit {
            dpi: win32::window_dpi(owner),
            window_x: f32::from(self.window_bounds.origin.x),
            window_y: f32::from(self.window_bounds.origin.y),
            window_width: width,
            window_height: f32::from(self.window_bounds.size.height),
            left,
            top,
            right,
            bottom,
        };
        if self.video_fit == Some(fit) {
            return;
        }

        if let Some(rect) = win32::fit_video_window(owner, video, left, top, right, bottom) {
            if !self.video_fitted {
                tracing::info!(
                    x = rect.x,
                    y = rect.y,
                    width = rect.width,
                    height = rect.height,
                    visible = rect.visible,
                    no_activate = rect.no_activate,
                    "video window fitted"
                );
            }
            self.video_fitted = true;
            self.video_fit = Some(fit);
        }
    }

    /// A pointer that crosses straight to another monitor never sends the
    /// row's hover-off, so the poll closes every pointer preview once the
    /// native cursor is outside the app client.
    fn close_pointer_previews(&mut self, cx: &mut Context<Self>) -> bool {
        let inside = match self.hwnd {
            Some(hwnd) => win32::cursor_in_client(hwnd),
            None => true,
        };
        if inside {
            return false;
        }

        let mut changed = false;
        if self.follow_hover.take().is_some() || self.follow_card.is_some() {
            self.close_follow_card(cx);
            changed = true;
        }
        if self.emote_hover.is_some() || self.emote_card.is_some() {
            self.close_emote_card(cx);
            self.emote_hover = None;
            changed = true;
        }
        if self.scrub_hover.take().is_some() || self.scrub_preview.is_some() {
            self.close_scrub_preview(cx);
            changed = true;
        }
        changed
    }

    fn poll_background(&mut self, cx: &mut Context<Self>) {
        // Debug hook for the quit path: start a channel with SPECTATE_AUTOPLAY
        // and set SPECTATE_DEBUG_QUIT_MS to quit mid-playback, then check that
        // no mpv child outlived the process.
        #[cfg(debug_assertions)]
        if let Some(ms) = std::env::var("SPECTATE_DEBUG_QUIT_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            && self.boot_at.elapsed() >= Duration::from_millis(ms)
        {
            tracing::info!(ms, "debug quit hook fired");
            cx.quit();
            return;
        }

        // A daylight saving change while Spectate runs must not shift chat
        // times until the next launch, so the clock offset follows the poll.
        self.local_utc_offset = win32::local_utc_offset_seconds();

        // A dead proxy restarts mpv on the direct stream, so settle that before
        // reading events from the player it replaced.
        let mut notify = self.update_proxy(cx);

        // file-loaded can arrive before mpv reports estimated-vf-fps. The first
        // playback started line then has no rate; log it once when it arrives.
        if self.fps_log_pending
            && let Some(fps) = self.mpv.as_ref().and_then(|mpv| mpv.stats().fps)
        {
            tracing::info!(
                channel = self.playing_channel.as_deref().unwrap_or("?"),
                fps,
                "playback frame rate"
            );
            self.fps_log_pending = false;
        }

        if self.recover_at.is_some_and(|at| Instant::now() >= at) {
            self.recover_due(cx);
            notify = true;
        }

        // The deadline check clears the timer, so it can fire once. A manual
        // pause is not a cancel, so it still fires while playback is paused and
        // leaves an already paused player alone.
        let paused = self
            .mpv
            .as_ref()
            .and_then(|mpv| mpv.stats().paused)
            .unwrap_or(false);
        if let Some(pause_now) =
            sleep_timer::pause_due(&mut self.sleep_timer, Instant::now(), paused)
        {
            if pause_now
                && let Some(mpv) = self.mpv.as_mut()
                && let Err(err) = mpv.set_paused(true)
            {
                tracing::warn!(error = %err, "could not pause for the sleep timer");
            }
            self.status = SharedString::from(
                "Sleep timer ended. Playback is paused and the stream stays connected.",
            );
            self.status_is_error = false;
            notify = true;
        }

        // The countdown label counts whole minutes, so repaint only when the
        // text changes.
        let sleep_label = self.sleep_timer.label(Instant::now());
        if sleep_label != self.sleep_label {
            self.sleep_label = sleep_label;
            notify = true;
        }

        // mpv can exit without an end-file event. Without this check the shell
        // keeps saying playing over a black surface forever.
        if self.mpv.as_mut().is_some_and(|mpv| !mpv.is_running()) {
            if let Some(mpv) = self.mpv.take() {
                self.retire_mpv(mpv, cx);
            }
            self.loading = false;
            self.loading_since = None;
            self.video_ready = false;
            self.video_started = false;
            self.show_video(false);
            if self.session.as_ref().is_some_and(|session| session.vod) {
                self.status =
                    SharedString::from("The VOD stopped. Open it again to keep watching.");
                self.status_is_error = true;
                self.session = None;
                self.stop_playback(cx);
                self.stop_chat(cx);
            } else {
                self.status = SharedString::from("The player stopped.");
                self.status_is_error = true;
                self.schedule_recovery(cx);
            }
            notify = true;
        }

        // mpv can outlive its pipes. With --keep-open it holds the last frame
        // and sends nothing: no end-file arrives, the stats freeze, and this
        // probe is the only thing that notices. Take the frame for the host
        // first, the way an end of file does, so the reconnect is a freeze
        // rather than a black gap. The stale player stays until the resolve
        // replaces it, which is also what keeps that frame up.
        if self.video_ready && self.mpv.as_ref().is_some_and(|mpv| !mpv.is_healthy()) {
            tracing::warn!("the player stopped reporting; recovering");
            self.loading = false;
            self.loading_since = None;
            self.video_ready = false;
            self.video_started = false;

            if self.session.as_ref().is_some_and(|session| session.vod) {
                if let Some(mpv) = self.mpv.take() {
                    self.retire_mpv(mpv, cx);
                }
                self.show_video(false);
                self.status =
                    SharedString::from("The VOD stopped. Open it again to keep watching.");
                self.status_is_error = true;
                self.session = None;
                self.stop_playback(cx);
                self.stop_chat(cx);
            } else {
                self.log_mpv_tail("player stopped reporting");
                self.capture_hold_frame();
                self.status = SharedString::from("The player stopped.");
                self.status_is_error = true;
                self.schedule_recovery(cx);
            }
            notify = true;
        }

        // A system resume and a network return are the two cases where the app
        // can see why the stream stopped, so it retries once by itself.
        if win32::take_resume() {
            self.wake_retry(wake::Wake::Resume, cx);
            notify = true;
        }
        if self
            .wake
            .probe_due(Instant::now(), self.wake_probe_wanted())
        {
            match self.wake_probe_target() {
                Some((host, port)) => {
                    cx.spawn(async move |this, cx| {
                        let up = cx
                            .background_executor()
                            .spawn(async move { wake::reachable(&host, port) })
                            .await;
                        this.update(cx, |this, cx| {
                            if this.wake.probed(up) {
                                this.wake_retry(wake::Wake::NetworkBack, cx);
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                // No URL to probe: clear the mark so a later tick can try.
                None => {
                    let online = self.wake.online();
                    self.wake.probed(online);
                }
            }
        }

        // A failed 7TV lookup is retried on a stable chat socket. Without
        // this, one 7TV outage would leave the channel with no 7TV emotes
        // until the viewer rejoined.
        if self.seven_tv_channel_id.is_none()
            && self
                .seven_tv_retry_at
                .is_some_and(|at| at <= Instant::now())
            && let Some(id) = self
                .chat_room_id
                .clone()
                .or_else(|| self.vod_channel_id.clone())
        {
            self.start_seven_tv(id, cx);
            notify = true;
        }

        // A failed chat connect is retried while the session is live, so one
        // transient socket failure does not cost the whole channel.
        if self.chat.is_none()
            && self.session.as_ref().is_some_and(|session| !session.vod)
            && self.chat_retry_at.is_none_or(|at| at <= Instant::now())
            && let Some(channel) = self.chat_channel.clone()
        {
            self.start_chat(&channel, cx);
            notify = true;
        }

        // The recovery ladder resets only after the stream has played long
        // enough to count as a real recovery. A resolve that opens and drops
        // inside the window is a failed attempt, not a success.
        if self.video_ready {
            if self
                .loaded_at
                .is_some_and(|at| playback_is_healthy(at.elapsed()))
            {
                self.loaded_at = None;
                self.recovery_backoff.reset();
                live_end_reset(&mut self.live_end_retries);
            }
        } else {
            self.loaded_at = None;
        }

        notify |= self.adaptive_quality(cx);
        notify |= self.close_pointer_previews(cx);
        notify |= std::mem::take(&mut self.chat_images_dirty);
        self.load_requested_images(cx);
        #[cfg(debug_assertions)]
        proxy_check::tick(self, cx);

        let mut events = Vec::new();
        if let Some(mpv) = self.mpv.as_ref() {
            while let Some(event) = mpv.try_event() {
                events.push(event);
            }
        }

        let mut chat_events = Vec::new();
        if let Some(chat) = self.chat.as_ref() {
            while let Some(event) = chat.try_recv() {
                chat_events.push(event);
            }
        }

        let follow_offset = self.follow_scroll.0.borrow().base_handle.offset();
        if self.follow_scroll_at != Some(follow_offset) {
            self.follow_scroll_at = Some(follow_offset);
            if self.follow_hover.take().is_some() {
                self.close_follow_card(cx);
                notify = true;
            }
            if self.follow_menu {
                self.close_follow_menu(cx);
                notify = true;
            }
        }

        // The chat follows the newest message until a wheel scroll up pauses
        // it. While it follows, content above the newest row growing as images
        // load is pinned again here. A wheel scroll back to the bottom resumes
        // the follow; new messages on their own do not.
        if self.chat_visible_for(f32::from(self.window_bounds.size.width)) {
            let at_bottom = self.chat_at_bottom();
            if self.chat_follow && !at_bottom {
                self.chat_follow = false;
                self.chat_unread = 0;
                if self.emote_hover.is_some() {
                    self.close_emote_card(cx);
                    self.emote_hover = None;
                }
                notify = true;
            } else if !self.chat_follow && at_bottom {
                self.reset_chat_follow();
                notify = true;
            }
        } else if self.emote_hover.is_some() || self.emote_card.is_some() {
            self.close_emote_card(cx);
            self.emote_hover = None;
            notify = true;
        }
        if self
            .emote_hover
            .as_ref()
            .is_some_and(|hover| !hover.shown && hover.since.elapsed() >= EMOTE_CARD_DELAY)
        {
            self.open_emote_card(cx);
            notify = true;
        }

        let promote = !self.follow_menu
            && self
                .follow_hover
                .as_ref()
                .is_some_and(|hover| !hover.shown && hover.since.elapsed() >= FOLLOW_CARD_DELAY);
        if promote {
            let hover = self.follow_hover.as_mut().map(|hover| {
                hover.shown = true;
                (hover.login.clone(), hover.y)
            });
            if let Some((login, y)) = hover {
                if let Some((key, url)) = self.hovered_preview() {
                    self.ensure_image(key, url, cx);
                }
                if let Some(channel) = self
                    .followed
                    .iter()
                    .find(|channel| channel.login == login && channel.live)
                    .cloned()
                {
                    self.open_follow_card(&channel, y, cx);
                }
            }
            notify = true;
        } else if let Some(handle) = self.follow_card.as_ref()
            && let Some((key, _)) = self.hovered_preview()
            && let Some(image) = self.images.get(&key).cloned()
        {
            let _ = handle.update(cx, |view, _, cx| {
                if view.preview.is_none() {
                    view.preview = Some(image);
                    cx.notify();
                }
            });
        }

        if self.video_fills_window()
            && self.controls_visible
            && self.last_mouse_move.elapsed() >= CONTROLS_IDLE
        {
            self.set_controls_visible(false, cx);
            notify = true;
        }

        // Keep the video visible while Spectate is in the background. The
        // owned window is only hidden while its owner is minimized.
        if let (Some(owner), Some(video)) = (self.hwnd, self.video_hwnd) {
            let minimized = win32::is_window_minimized(owner);
            if minimized && self.video_visible {
                self.show_video(false);
                notify = true;
            } else if !minimized
                && !self.login_open
                && self.video_started
                && !self.video_visible
                && !self.settings.audio_only
            {
                self.fit_video();
                self.show_video(true);
                win32::refresh_video_window(video);
                notify = true;
            }
        }

        for event in events {
            match host_change(&event) {
                HostChange::Hide => {
                    self.video_started = false;
                    self.show_video(false);
                }
                HostChange::Show => self.show_video_first_frame(),
                HostChange::Keep => {}
            }
            match event {
                Event::FileLoaded => {
                    self.loading = false;
                    self.loading_since = None;
                    // A load is not a recovery yet. The ladder resets in the
                    // background poll once the stream has actually played.
                    self.loaded_at = Some(Instant::now());
                    self.recover_at = None;
                    let stats = self.mpv.as_ref().map(|mpv| mpv.stats()).unwrap_or_default();
                    self.fps_log_pending = stats.fps.is_none();
                    // A successful load clears the identity block's status line;
                    // the player bar and Stats carry the decoded resolution.
                    let preview = self
                        .session
                        .as_ref()
                        .is_some_and(|session| session.low_quality);
                    self.failure = None;
                    self.status = playback_status(preview);
                    self.status_is_error = false;

                    tracing::info!(
                        channel = self.playing_channel.as_deref().unwrap_or("?"),
                        width = ?stats.width,
                        height = ?stats.height,
                        fps = ?stats.fps,
                        codec = ?stats.video_codec,
                        bitrate = ?stats.video_bitrate_kbps,
                        chat_rows = self.chat_rows.len(),
                        chat_channels = self.chat_history.channels(),
                        "playback started"
                    );
                    if std::mem::take(&mut self.recovery_resume_pending) {
                        tracing::warn!(
                            channel = self.playing_channel.as_deref().unwrap_or("?"),
                            "playback resumed after recovery"
                        );
                    }

                    self.reload_window = None;
                    self.video_ready = true;
                    self.last_vod_save = Instant::now();
                    self.fit_video();
                    if let Some(seconds) = self.pending_seek.take() {
                        // A resume is a seek like any other, so it lands inside
                        // the VOD through the same clamp.
                        tracing::info!(seconds, "resuming VOD");
                        self.commit_seek(seconds, cx);
                    }
                    notify = true;
                }
                Event::PlaybackRestart => {
                    // mpv starts playback only after the first frame is
                    // rendered, so the host has a picture to show now.
                    self.show_video_first_frame();
                    if let Some(video) = self.video_hwnd {
                        win32::clear_video_frame(video);
                    }
                    notify = true;
                }
                Event::EndFile { reason } => {
                    if self.loading && (reason == "stop" || reason == "eof") {
                        continue;
                    }

                    self.loading = false;
                    self.loading_since = None;
                    self.video_ready = false;
                    self.video_started = false;

                    if reason != "stop" && reason != "quit" {
                        tracing::warn!(reason = %reason, "mpv ended the file");
                        if self.session.as_ref().is_some_and(|session| session.vod) {
                            self.show_video(false);
                            if reason == "eof"
                                && let Some(vod) = self.current_vod.as_ref()
                                && self.settings.vod_positions.remove(&vod.id).is_some()
                            {
                                self.persist_settings("VOD finished");
                            }
                            self.session = None;
                            self.stop_playback(cx);
                            self.stop_chat(cx);
                            self.status = SharedString::from("VOD ended.");
                            self.status_is_error = false;
                        } else {
                            self.live_end(&reason, cx);
                        }
                    } else {
                        self.show_video(false);
                    }
                    notify = true;
                }
                Event::PropertyChange { name, value } => {
                    // mpv with keep-open holds the file open and sends no
                    // end-file, so this property is the only live end signal.
                    if live_end_reached(
                        &name,
                        value.as_bool() == Some(true),
                        self.session.as_ref().is_some_and(|session| session.vod),
                        self.loading,
                        self.video_ready,
                    ) {
                        self.live_end("eof", cx);
                        notify = true;
                    }
                    // A clock that moves means a frame is up. This covers a
                    // player that sends no playback restart.
                    if name == "time-pos" && self.video_ready && !self.video_started {
                        self.show_video_first_frame();
                    }
                    if name == "pause"
                        || name == "volume"
                        || self.stats_open
                        || ((name == "time-pos" || name == "duration")
                            && self.current_vod.is_some())
                    {
                        notify = true;
                    }
                }
                Event::Reply { error, .. } => {
                    if error != "success" {
                        tracing::debug!(error = %error, "mpv reply");
                    }
                }
                // The player keeps the ring buffer these events fill, so the
                // last fifty lines are already in hand when a file ends.
                Event::LogMessage { .. } => {}
                Event::Other(name) => {
                    tracing::debug!(event = %name, "mpv event");
                }
            }
        }

        for event in chat_events {
            match event {
                ChatEvent::Connected => {
                    self.chat_status = SharedString::from("Connected");
                    self.chat_retry_at = None;
                    self.chat_dropped = 0;
                    notify = true;
                }
                ChatEvent::Disconnected(reason) => {
                    tracing::debug!(reason = %reason, "chat disconnected");
                    let dropped = std::mem::take(&mut self.chat_dropped);
                    self.chat_status = if dropped > 0 {
                        SharedString::from(format!(
                            "{dropped} message{} not sent. Reconnecting now.",
                            if dropped == 1 { "" } else { "s" }
                        ))
                    } else {
                        SharedString::from("Chat disconnected. Reconnecting now.")
                    };
                    notify = true;
                }
                ChatEvent::RoomId(id) => {
                    if self.chat_room_id.as_deref() != Some(id.as_str()) {
                        self.chat_room_id = Some(id.clone());
                        self.start_seven_tv(id, cx);
                        notify = true;
                    }
                }
                ChatEvent::RoomModes(modes) => {
                    if self.chat_modes != modes {
                        self.chat_modes = modes;
                        notify = true;
                    }
                }
                ChatEvent::Message(message) => {
                    self.push_chat_message(message, cx);
                    #[cfg(debug_assertions)]
                    self.inject_fake_input(cx);
                    notify = true;
                }
                ChatEvent::Raid(raid) => {
                    self.push_chat_raid(raid, cx);
                    notify = true;
                }
                ChatEvent::SendDropped(count) => {
                    // The socket went away before these were written. Remove
                    // their local echoes and say so, rather than leaving text
                    // on screen that Twitch never received. The following
                    // `Disconnected` event repeats the count, because it
                    // normally rewrites this status.
                    self.chat_dropped = count;
                    let mut dropped = Vec::new();
                    for _ in 0..count {
                        if let Some(id) = self.chat_pending.pop_back() {
                            dropped.push(id);
                        }
                    }
                    for id in dropped {
                        self.remove_chat_message(&id, cx);
                    }
                    if count > 0 {
                        self.chat_status = SharedString::from(format!(
                            "{count} message{} not sent. Reconnecting now.",
                            if count == 1 { "" } else { "s" }
                        ));
                    }
                    notify = true;
                }
                ChatEvent::ClearMessage(id) => {
                    if let Some(id) = id {
                        self.remove_chat_message(&id, cx);
                    }
                    notify = true;
                }
                ChatEvent::ClearChat(target) => {
                    match target {
                        // A timeout clears that viewer's retained lines.
                        Some(login) => {
                            let ids: Vec<String> = self
                                .chat_rows
                                .iter()
                                .filter_map(|row| row.message())
                                .filter(|message| message.author.name.eq_ignore_ascii_case(&login))
                                .map(|message| message.id.clone())
                                .collect();
                            for id in ids {
                                self.remove_chat_message(&id, cx);
                            }
                        }
                        // A room clear removes everything on screen.
                        None => self.clear_chat_rows(cx),
                    }
                    notify = true;
                }
                ChatEvent::Notice { message_id, text } => {
                    let rejected = message_id.as_deref().is_some_and(rejected_send_notice);
                    if rejected && let Some(id) = take_rejected_echo(&mut self.chat_pending) {
                        self.remove_chat_message(&id, cx);
                    }
                    self.chat_status = SharedString::from(format!("Twitch: {text}"));
                    notify = true;
                }
            }
        }

        // A stream that never reaches `FileLoaded` would otherwise sit on
        // "Tuning" forever, including an `eof` that arrives while loading.
        if self.loading
            && self
                .loading_since
                .is_some_and(|at| at.elapsed() >= Duration::from_secs(15))
        {
            self.loading = false;
            self.loading_since = None;
            if load_timeout_recovers(self.session.as_ref().is_some_and(|session| session.vod)) {
                let notice = failure::stream_did_not_start();
                self.status = SharedString::from(notice.display());
                self.status_is_error = true;
                self.failure = Some(notice);
                // Every other failure waits on the ladder. A load that never
                // arrives is another failed attempt, not an immediate retry.
                self.schedule_recovery(cx);
            } else {
                let notice = failure::player_stopped();
                self.status = SharedString::from(notice.display());
                self.status_is_error = true;
                self.failure = Some(notice);
            }
            notify = true;
        }

        if self.mpv.is_some() && !self.video_fitted {
            self.fit_video();
        }

        if self.current_vod.is_some() && self.last_vod_save.elapsed() >= Duration::from_secs(5) {
            self.save_vod_position();
            self.last_vod_save = Instant::now();
        }

        if self.settings.vod_skip_muted
            && self.current_vod.is_some()
            && self.video_ready
            && self.pending_seek.is_none()
            && self
                .muted_skip_at
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
            && let Some(stats) = self.mpv.as_ref().map(|mpv| mpv.stats())
            && !stats.paused.unwrap_or(false)
            && let Some(position) = stats.time_pos
            && let Some(end) = self
                .session
                .as_ref()
                .and_then(|session| muted_end_after(&session.muted, position))
        {
            let target = end + 0.25;
            if let Some(mpv) = self.mpv.as_mut() {
                match mpv.seek(target) {
                    Ok(()) => {
                        tracing::info!(from = position, to = target, "skipped muted VOD range")
                    }
                    Err(err) => tracing::warn!(error = %err, "could not skip muted VOD range"),
                }
            }
            self.muted_skip_at = Some(Instant::now());
            notify = true;
        }

        if self.take_seven_tv_update(cx) {
            notify = true;
        }

        if self.poll_vod_replay(cx) {
            notify = true;
        }

        // The composer's cooldown label ticks once a second. Slow mode has no
        // other timer, so repaint when the whole second on screen changes.
        let seconds = self.chat_send_wait(Instant::now()).map_or(0, wait_seconds);
        if seconds != self.chat_wait_seconds {
            self.chat_wait_seconds = seconds;
            notify = true;
        }

        self.sync_muted_badge();
        self.sync_scrub_preview(cx);
        self.flush_settings_if_idle(cx);

        if notify {
            cx.notify();
        }
    }

    /// Run a recovery whose timer has expired. It must not vanish because it
    /// cannot run this tick: the attempt is either taken, left to a resolve
    /// already in flight, put back on the ladder, or retired outright.
    fn recover_due(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.recover_at else {
            return;
        };
        if Instant::now() < at {
            return;
        }
        self.recover_at = None;

        let live = self.session.as_ref().is_some_and(|session| !session.vod);
        let vod = self.session.as_ref().is_some_and(|session| session.vod);
        let channel_known = self.session.is_some() || self.playing_channel.is_some();

        match recovery_step(self.recovering, live, vod, channel_known) {
            RecoveryStep::Run => {
                let channel = self.current_channel().unwrap_or_else(|| "?".to_string());
                tracing::warn!(
                    channel = %channel,
                    attempt = self.recovery_attempt,
                    delay_seconds = self.recovery_delay.as_secs(),
                    "playback recovery attempt"
                );
                self.recover(cx)
            }
            // The resolve in flight schedules its own retry if it fails.
            RecoveryStep::Wait => {}
            RecoveryStep::Retry => self.schedule_recovery(cx),
            RecoveryStep::Retire => {
                self.recovery_backoff.reset();
                if self.session.is_none() {
                    self.status = SharedString::from("Playback stopped.");
                    self.status_is_error = false;
                }
            }
        }
        cx.notify();
    }

    /// Schedule the next attempt instead of resolving on the same tick. A
    /// stream that resolves and then dies immediately would otherwise loop at
    /// one second forever; the ladder only resets after `FileLoaded`.
    fn schedule_recovery(&mut self, cx: &mut Context<Self>) {
        if self.recovering
            || self.recover_at.is_some()
            || self.session.as_ref().is_some_and(|session| session.vod)
        {
            return;
        }

        let delay = self.recovery_backoff.next_delay();
        self.recovery_attempt = self.recovery_backoff.attempt();
        self.recovery_delay = delay;
        self.recover_at = Some(Instant::now() + delay);
        if let Some(notice) = self.failure.as_ref() {
            let notice = failure::with_retry(notice.clone(), delay.as_secs());
            self.status = SharedString::from(notice.display());
            self.failure = Some(notice);
        } else {
            self.status =
                SharedString::from(format!("{} Retrying in {}s.", self.status, delay.as_secs()));
        }
        cx.notify();
    }

    fn recover(&mut self, cx: &mut Context<Self>) {
        if self.recovering || self.session.as_ref().is_some_and(|session| session.vod) {
            return;
        }
        let Some(channel) = self.session.as_ref().map(|session| session.channel.clone()) else {
            return;
        };

        self.recovering = true;
        self.recover_at = None;
        self.recovery_resume_pending = true;
        if let Some(notice) = self.failure.as_mut() {
            notice.clear_retry();
        }
        self.status = SharedString::from("Reconnecting...");
        self.status_is_error = false;
        self.start_resolve(channel, cx);
    }

    /// The channel the viewer is on, even when a failed resolve left no
    /// session. A retry starts from this and never from an empty field.
    fn current_channel(&self) -> Option<String> {
        self.session
            .as_ref()
            .map(|session| session.channel.clone())
            .or_else(|| self.playing_channel.clone())
            .or_else(|| spectate_twitch::normalize_channel(&self.settings.channel).ok())
    }

    /// Run the action a failure offers. One press is one attempt: the retry is
    /// refused while a resolve runs, and none of these paths touches chat.
    fn run_failure_action(
        &mut self,
        action: failure::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            failure::Action::Retry => self.retry_failure(cx),
            failure::Action::OpenInBrowser => {
                if let Some(channel) = self.current_channel() {
                    win32::open_url(&format!("https://www.twitch.tv/{channel}"));
                }
            }
            failure::Action::DirectPath => self.use_direct_path(cx),
            failure::Action::SignIn => self.open_settings(SettingsSection::Account, window, cx),
        }
        cx.notify();
    }

    /// Try the same channel once. A VOD reopens itself, because a live resolve
    /// cannot bring a VOD back. The line says it is trying while the attempt
    /// runs, and a second press during it does nothing.
    fn retry_failure(&mut self, cx: &mut Context<Self>) {
        if self.recovering {
            return;
        }
        if let Some(vod) = self.current_vod.clone() {
            self.failure = None;
            self.start_vod(vod, cx);
            return;
        }
        let Some(channel) = self.current_channel() else {
            return;
        };
        let notice = failure::trying(&channel);
        self.status = SharedString::from(notice.display());
        self.status_is_error = false;
        self.failure = Some(notice);
        self.recovering = true;
        self.recover_at = None;
        self.recovery_resume_pending = true;
        self.start_resolve(channel, cx);
        cx.notify();
    }

    /// Leave the failed proxy behind and play the direct stream. The URL comes
    /// from the session, so the channel and the chat stay where they are.
    fn use_direct_path(&mut self, cx: &mut Context<Self>) {
        let Some((url, channel)) = self
            .session
            .as_ref()
            .map(|session| (session.normal_url.clone(), session.channel.clone()))
        else {
            let notice = failure::proxy_stopped(false);
            self.status = SharedString::from(notice.display());
            self.status_is_error = true;
            self.failure = Some(notice);
            cx.notify();
            return;
        };
        self.failure = None;
        self.status = SharedString::from("Trying the direct stream...");
        self.status_is_error = false;
        self.recover_at = None;
        self.recovering = false;
        self.recovery_resume_pending = false;
        self.recovery_backoff.reset();
        if let Some(cancel) = self.resolve_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.resolve_generation = self.resolve_generation.wrapping_add(1);
        self.start_playback(&url, &channel, cx);
        self.watch_ads(cx);
        cx.notify();
    }

    /// Try a stopped live stream once more after a system resume or a network
    /// return. The resolve asks Twitch for a fresh playback token, so a URL
    /// that expired while the machine slept is not reused. One attempt per
    /// wake: a failure reports plainly and leaves Watch ready.
    fn wake_retry(&mut self, wake: wake::Wake, cx: &mut Context<Self>) {
        let playing = wake::was_playing(
            self.session.as_ref().is_some_and(|session| !session.vod),
            self.playing_channel.is_some(),
            self.video_ready,
            self.mpv.as_ref().and_then(|mpv| mpv.stats().paused) == Some(true),
        );
        let busy = self.recovering || self.playback_cancel.is_some() || self.loading;
        if wake::wake_step(playing, busy) == wake::WakeStep::Idle {
            return;
        }
        let Some(channel) = self.session.as_ref().map(|session| session.channel.clone()) else {
            return;
        };

        // A pending ladder attempt is replaced, not joined, so only one
        // attempt can run.
        self.recover_at = None;
        self.recover(cx);
        if !self.recovering {
            return;
        }
        self.wake_retry = true;
        self.status = SharedString::from(match wake {
            wake::Wake::Resume => format!("Back from sleep. Reconnecting {channel}..."),
            wake::Wake::NetworkBack => "The network is back. Reconnecting...".to_string(),
        });
        self.status_is_error = false;
        cx.notify();
    }

    /// A stopped live session is the only state a probe helps. While the
    /// picture plays, or a player starts, there is nothing to wait for.
    fn wake_probe_wanted(&self) -> bool {
        self.session.as_ref().is_some_and(|session| !session.vod)
            && !self.video_ready
            && !self.loading
            && self.playback_cancel.is_none()
            && !self.recovering
    }

    /// The host the last stream played from. Reachability of that host is what
    /// a recovery needs, and the session keeps its URL while it retries.
    fn wake_probe_target(&self) -> Option<(String, u16)> {
        let url = &self.session.as_ref()?.normal_url;
        Some((url.host_str()?.to_string(), url.port_or_known_default()?))
    }

    fn reconnect_chat(&mut self, cx: &mut Context<Self>) {
        if let Some(channel) = self.chat_channel.clone() {
            self.stop_chat(cx);
            self.start_chat(&channel, cx);
        }
    }

    fn start_chat(&mut self, channel: &str, cx: &mut Context<Self>) {
        if self.chat_channel.as_deref() == Some(channel) && self.chat.is_some() {
            return;
        }

        // A retry on the same channel keeps the retained rows and emotes. Only
        // a real channel change clears them.
        if self.chat.is_some() || self.chat_channel.as_deref() != Some(channel) {
            self.stop_chat(cx);
        }
        self.chat_channel = Some(channel.to_string());
        self.chat_status = SharedString::from("Connecting...");

        // The rows this channel had when it was last left come back through
        // the same append path as live ones, so they get the same fragments,
        // images, and row look. Nothing is fetched: the gap is only what
        // arrived while the channel was closed.
        let restored = self.chat_history.take(channel);
        if !restored.is_empty() {
            for row in restored {
                match row {
                    ChatRow::Message(message) => self.push_chat_message(message, cx),
                    ChatRow::Raid(raid) => self.push_chat_raid(raid, cx),
                }
            }
            self.reset_chat_follow();
            self.scroll_chat_to_bottom();
        }

        let credentials =
            self.auth
                .as_ref()
                .filter(|auth| auth.can_chat)
                .map(|auth| ChatCredentials {
                    login: auth.login.clone(),
                    token: auth.token.as_str().to_string(),
                });
        match ChatConnection::connect(channel, credentials) {
            Ok(chat) => {
                self.chat = Some(chat);
                self.chat_retry_at = None;
            }
            Err(err) => {
                // One failed socket must not cost the whole session. The next
                // update tick tries again once this pause has passed.
                let delay = Duration::from_secs(5);
                self.chat_retry_at = Some(Instant::now() + delay);
                tracing::warn!(error = %err, "chat connect failed");
                self.chat_status = SharedString::from(format!(
                    "Chat did not connect. Retrying in {}s.",
                    delay.as_secs()
                ));
            }
        }

        cx.notify();
    }

    /// Clears the retained chat and everything the rows owned: resolved
    /// fragments, image reference counts, queued downloads, and the list's
    /// item count. Callers set the status and notify.
    fn clear_chat_rows(&mut self, cx: &mut Context<Self>) {
        self.chat_focused = None;
        self.close_chat_menu(cx);
        self.chat_rows.clear();
        self.chat_fragments.clear();
        self.chat_image_refs.clear();
        self.chat_frame_timings
            .retain(|key, _| !key.starts_with("emote:"));
        // The echo id counter keeps running: a restored local echo keeps its
        // id across a channel switch, so a new echo must not reuse it.
        self.chat_pending.clear();
        self.chat_list.reset(0);
        self.chat_images_dirty = false;
        self.image_requests
            .borrow_mut()
            .retain(|(key, _)| !key.starts_with("emote:"));
        let removed = self.images.remove_prefix("emote:");
        self.release_images(removed);
        self.deferred_images
            .retain(|(key, _)| !key.starts_with("emote:"));
    }

    fn stop_chat(&mut self, cx: &mut Context<Self>) {
        clear_emote_owners(&mut self.emote_owners);
        if let Some(cancel) = self.seven_tv_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        // The rows go to the per-channel buffer before the switch clears them,
        // so a return to this channel lists them again. An empty list leaves no
        // entry, which is what a cleared chat should do.
        if let Some(channel) = self.chat_channel.as_deref() {
            let rows: Vec<ChatRow> = self.chat_rows.iter().cloned().collect();
            self.chat_history.store(channel, rows);
        }
        self.chat = None;
        self.chat_channel = None;
        self.chat_retry_at = None;
        self.chat_dropped = 0;
        self.chat_status = SharedString::from("Chat offline");
        self.clear_chat_rows(cx);
        self.chat_room_id = None;
        self.chat_modes = RoomModes::default();
        self.chat_slow_at = None;
        self.chat_wait_seconds = 0;
        self.seven_tv_channel_id = None;
        self.seven_tv_retry_at = None;
        self.ffz_channel = EmoteSet::default();
        self.bttv_channel = EmoteSet::default();
        self.seven_tv_generation += 1;
        self.seven_tv_events = None;
        self.seven_tv_channel = EmoteSet::default();
        self.seven_tv_global = EmoteSet::default();
        self.close_channel_search(cx);
        self.close_emote_card(cx);
        self.emote_hover = None;
        self.vod_replay = None;
        self.reset_chat_follow();
    }

    /// Keep the newest text and the caret in the composer's window. The offset
    /// goes past the end and the next paint clamps it to the real right edge.
    fn keep_chat_composer_in_view(&self) {
        self.chat_composer_scroll
            .set_offset(point(px(-1_000_000.0), px(0.0)));
    }

    fn on_chat_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && keystroke.key.eq_ignore_ascii_case("v")
        {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
                && self.chat_composer.input(&text)
            {
                self.keep_chat_composer_in_view();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        if keystroke.key.eq_ignore_ascii_case("f11") {
            self.toggle_fullscreen(window, cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key.eq_ignore_ascii_case("f12") {
            self.toggle_fill_window(window, cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key.eq_ignore_ascii_case("f1") {
            self.open_shortcuts(window, cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key.eq_ignore_ascii_case("enter") {
            self.send_chat(cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key.eq_ignore_ascii_case("escape") {
            self.chat_composer.clear();
            self.focus_handle.focus(window);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if keystroke.key.eq_ignore_ascii_case("backspace") {
            if self.chat_composer.backspace() {
                self.keep_chat_composer_in_view();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if keystroke.modifiers.control || keystroke.modifiers.alt || keystroke.modifiers.platform {
            return;
        }
        if let Some(text) = keystroke.key_char.as_deref()
            && self.chat_composer.input(text)
        {
            self.keep_chat_composer_in_view();
            cx.notify();
        }
        cx.stop_propagation();
    }

    /// How long the composer has to wait before a send can leave. Slow mode
    /// and the local 20-in-30s budget both hold it.
    fn chat_send_wait(&mut self, now: Instant) -> Option<Duration> {
        let budget = self.chat_budget.remaining(now);
        send_wait(self.chat_slow_at, self.chat_modes.slow_seconds, budget, now)
    }

    fn send_chat(&mut self, cx: &mut Context<Self>) {
        let text = self.chat_composer.text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        if self.chat_modes.emote_only
            && !emotes_only(&text, &self.seven_tv_channel, &self.seven_tv_global)
        {
            self.chat_status = SharedString::from("Emote-only room. Send emotes only.");
            cx.notify();
            return;
        }
        let now = Instant::now();
        if let Some(wait) = self.chat_send_wait(now) {
            self.chat_status = SharedString::from(format!(
                "Wait {}s before sending again.",
                wait_seconds(wait)
            ));
            cx.notify();
            return;
        }
        let sent = self.chat.as_ref().is_some_and(|chat| chat.send(&text));
        if sent {
            self.chat_budget.mark(now);
            self.chat_slow_at = Some(now);
            self.chat_composer.clear();
            self.chat_status = SharedString::from("Connected");
            let Some(auth) = self.auth.as_ref() else {
                return;
            };
            let name = if auth.display_name.is_empty() {
                auth.login.clone()
            } else {
                auth.display_name.clone()
            };
            let message = ChatMessage {
                id: format!("local:{}", self.chat_sequence),
                author: spectate_chat::Author {
                    name,
                    login: auth.login.clone(),
                    color: None,
                    badges: Vec::new(),
                },
                text,
                emotes: Vec::new(),
                sent_at: unix_now().map(|seconds| seconds * 1_000),
            };
            self.chat_pending.push_back(message.id.clone());
            while self.chat_pending.len() > CHAT_PENDING_LIMIT {
                self.chat_pending.pop_front();
            }
            self.push_chat_message(message, cx);
        } else {
            self.chat_status =
                SharedString::from("Message not sent. Chat is offline and reconnecting.");
        }
        cx.notify();
    }

    fn toggle_chat_highlight(&mut self, author: &str, cx: &mut Context<Self>) {
        self.chat_highlight.toggle_user(author);
        cx.notify();
    }

    fn clear_chat_highlight(&mut self, cx: &mut Context<Self>) {
        self.chat_highlight.clear();
        cx.notify();
    }

    /// Start replaying the open VOD's chat. The first page follows the real
    /// playback position, so a resumed VOD starts in the right chat.
    fn start_vod_replay(&mut self, cx: &mut Context<Self>) {
        let Some(video_id) = self.current_vod.as_ref().map(|vod| vod.id.clone()) else {
            return;
        };
        if self
            .vod_replay
            .as_ref()
            .is_some_and(|replay| replay.video_id == video_id)
        {
            return;
        }
        let length = self
            .current_vod
            .as_ref()
            .map_or(0.0, |vod| vod.length_seconds as f64);

        // A VOD token carries no channel id. The first replay page carries
        // the channel, so it starts the sets; this cached id only avoids
        // another lookup when the replay is toggled back on.
        if let Some(channel_id) = self.vod_channel_id.clone() {
            self.start_seven_tv(channel_id, cx);
        }

        self.clear_chat_rows(cx);
        self.reset_chat_follow();
        self.scroll_chat_to_bottom();
        self.chat_status = SharedString::from("Replay");
        self.vod_replay = Some(VodReplay {
            video_id,
            queue: VecDeque::new(),
            last_offset: 0.0,
            start_offset: 0.0,
            length,
            previous_ids: BTreeSet::new(),
            position: 0.0,
            started: false,
            fetching: false,
            exhausted: false,
            errors: 0,
            empty_probes: 0,
            retry_at: None,
            generation: 0,
        });
        cx.notify();
    }

    fn stop_vod_replay(&mut self) {
        self.vod_replay = None;
    }

    /// Delivers the replay comments the playhead has passed and keeps the
    /// queue ahead of it. A jump of a few seconds is a seek, so the queue and
    /// the in-flight page are dropped.
    fn poll_vod_replay(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.settings.vod_chat || self.current_vod.is_none() {
            return false;
        }
        let Some(position) = self.mpv.as_ref().and_then(|mpv| mpv.stats().time_pos) else {
            return false;
        };
        if !position.is_finite() {
            return false;
        }
        let Some(replay) = self.vod_replay.as_mut() else {
            return false;
        };

        let reset = replay_needs_reset(replay.started, position, replay.position);
        if reset {
            replay.started = true;
            replay.position = position;
            replay.generation += 1;
            replay.queue.clear();
            replay.last_offset = position;
            replay.start_offset = position;
            replay.previous_ids.clear();
            replay.exhausted = false;
            replay.errors = 0;
            replay.empty_probes = 0;
            replay.retry_at = None;
            replay.fetching = false;
        } else {
            replay.position = position;
        }

        let mut delivered = Vec::new();
        while replay
            .queue
            .front()
            .is_some_and(|message| message.offset <= position + 0.4)
        {
            if let Some(message) = replay.queue.pop_front() {
                delivered.push(message);
            }
        }

        let need_more = replay.queue.len() < REPLAY_QUEUE_MIN
            && replay_fetch_allowed(replay.fetching, replay.exhausted)
            && replay.retry_at.is_none_or(|at| at <= Instant::now());
        let next_offset = replay.last_offset.floor() as u64;

        let pushed = !delivered.is_empty();
        for message in delivered {
            self.push_chat_message(message.message, cx);
        }
        if reset {
            self.request_replay_page(position.floor() as u64, cx);
        } else if need_more {
            self.request_replay_page(next_offset, cx);
        }

        pushed
    }

    fn request_replay_page(&mut self, offset: u64, cx: &mut Context<Self>) {
        let Some(replay) = self.vod_replay.as_mut() else {
            return;
        };
        if !replay_fetch_allowed(replay.fetching, replay.exhausted) {
            return;
        }
        let video_id = replay.video_id.clone();
        let generation = replay.generation;
        let client = self.replay_client.clone();
        replay.fetching = true;

        cx.spawn(async move |this, cx| {
            let fetch_id = video_id.clone();
            let result = cx
                .background_executor()
                .spawn(async move { client.fetch(&fetch_id, offset) })
                .await;

            this.update(cx, |this, cx| {
                this.handle_replay_page(generation, video_id, result, cx)
            })
            .ok();
        })
        .detach();
    }

    fn handle_replay_page(
        &mut self,
        generation: u64,
        video_id: String,
        result: Result<spectate_chat::ReplayPage, spectate_chat::Error>,
        cx: &mut Context<Self>,
    ) {
        let Some(replay) = self.vod_replay.as_mut() else {
            return;
        };
        if replay.generation != generation || replay.video_id != video_id {
            return;
        }

        replay.fetching = false;
        let mut page_channel_id = None;
        match result {
            Ok(page) => {
                let spectate_chat::ReplayPage {
                    channel_id,
                    messages,
                } = page;
                page_channel_id = channel_id;
                let count = messages.len();
                let page_last = messages
                    .iter()
                    .map(|message| message.offset)
                    .fold(replay.last_offset, f64::max);
                let mut ids = BTreeSet::new();
                let mut fresh = 0;
                for message in messages {
                    ids.insert(message.message.id.clone());
                    if replay.previous_ids.contains(&message.message.id)
                        || message.offset + 5.0 < replay.start_offset
                    {
                        continue;
                    }
                    fresh += 1;
                    replay.queue.push_back(message);
                }
                if !ids.is_empty() {
                    replay.previous_ids = ids;
                }
                replay.errors = 0;
                replay.last_offset = next_page_offset(replay.last_offset, page_last, fresh);
                if count == 0 {
                    // A quiet stretch or a VOD whose chat starts late is not
                    // the end; probe forward until the VOD's length. A VOD
                    // with chat disabled would otherwise be probed for hours.
                    replay.empty_probes = replay.empty_probes.saturating_add(1);
                    if replay.empty_probes >= REPLAY_EMPTY_PROBES {
                        replay.exhausted = true;
                        replay.retry_at = None;
                    } else if let Some(next) = probe_page_offset(replay.last_offset, replay.length)
                    {
                        replay.last_offset = next;
                        replay.retry_at = Some(Instant::now() + Duration::from_secs(2));
                    } else {
                        replay.exhausted = true;
                        replay.retry_at = None;
                    }
                } else {
                    replay.exhausted = false;
                    replay.empty_probes = 0;
                    replay.retry_at = None;
                }
                tracing::debug!(count, "VOD chat page loaded");
            }
            Err(err) => {
                let near_end = replay.length > 0.0 && replay.last_offset + 30.0 >= replay.length;
                let at_start = (replay.position - replay.last_offset).abs() < 0.01;
                match replay_retry(replay.errors, at_start, replay.last_offset, near_end) {
                    // Twitch can reject the very end of a VOD even though a
                    // nearby page works, so the one retry steps back there.
                    ReplayRetry::StepBack => {
                        replay.errors = 1;
                        replay.last_offset -= 60.0;
                        replay.retry_at = Some(Instant::now() + Duration::from_secs(5));
                    }
                    ReplayRetry::Stop => {
                        replay.exhausted = true;
                        replay.retry_at = None;
                    }
                    ReplayRetry::Retry => {
                        replay.errors += 1;
                        replay.retry_at = Some(Instant::now() + Duration::from_secs(10));
                    }
                    ReplayRetry::SkipAhead => {
                        replay.errors = 0;
                        replay.last_offset += 60.0;
                        replay.retry_at = Some(Instant::now() + Duration::from_secs(10));
                    }
                }
                tracing::warn!(error = %err, "could not load VOD chat");
            }
        }

        if let Some(channel_id) = page_channel_id {
            self.vod_channel_id = Some(channel_id.clone());
            self.start_seven_tv(channel_id, cx);
        }

        if self.poll_vod_replay(cx) {
            cx.notify();
        }
    }

    fn remove_chat_message(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(index) = self
            .chat_rows
            .iter()
            .position(|row| row.message().is_some_and(|message| message.id == id))
        else {
            return;
        };
        let removed = self.chat_rows.remove(index);
        if let Some(message) = removed.as_ref().and_then(ChatRow::message) {
            self.release_chat_message(message);
        }
        let count = self.chat_list.item_count();
        self.chat_list
            .splice(index..index.saturating_add(1).min(count), 0);
        cx.notify();
    }

    /// Add the debug-only mention row and live card, once, when the viewer set
    /// `SPECTATE_FAKE_MENTION` or `SPECTATE_FAKE_TOAST`. The first live chat
    /// message is the hook: the chat list and the window are laid out by then,
    /// so a card opens where it normally would. An unset variable adds
    /// nothing, and a release build does not compile this.
    #[cfg(debug_assertions)]
    fn inject_fake_input(&mut self, cx: &mut Context<Self>) {
        if self.fake_input_done {
            return;
        }
        self.fake_input_done = true;
        let viewer = self.auth.as_ref().map(|auth| auth.login.clone());

        if let Some(login) = crate::fake_input::mention_login() {
            match &viewer {
                Some(viewer) => {
                    let message = ChatMessage {
                        id: format!("fake-mention:{}", self.chat_sequence),
                        author: spectate_chat::Author {
                            name: login.clone(),
                            login: login.clone(),
                            color: None,
                            badges: Vec::new(),
                        },
                        text: format!("@{viewer} debug mention input"),
                        emotes: Vec::new(),
                        sent_at: unix_now().map(|seconds| seconds * 1_000),
                    };
                    self.push_chat_message(message, cx);
                    self.scroll_chat_to_bottom();
                    tracing::info!(login = %login, "fake mention row added");
                }
                None => tracing::warn!("SPECTATE_FAKE_MENTION needs a signed-in viewer"),
            }
        }

        if let Some(login) = crate::fake_input::toast_login() {
            self.announce_live(std::slice::from_ref(&login), cx);
            tracing::info!(login = %login, "fake live card added");
        }
    }

    fn push_chat_message(&mut self, message: ChatMessage, cx: &mut Context<Self>) {
        if self.chat_fragments.contains_key(&message.id) {
            return;
        }
        self.cache_chat_message(&message, cx);
        self.push_chat_row(ChatRow::Message(message), cx);
    }

    /// A raid joins the same list as a message, but it owns no fragments and no
    /// emote images, so it skips the message caches.
    fn push_chat_raid(&mut self, raid: RaidNotice, cx: &mut Context<Self>) {
        self.push_chat_row(ChatRow::Raid(raid), cx);
    }

    fn push_chat_row(&mut self, row: ChatRow, cx: &mut Context<Self>) {
        if !self.chat_at_bottom() {
            self.chat_follow = false;
        }
        self.chat_sequence = self.chat_sequence.wrapping_add(1);
        // Leave room before the append so the list splice removes the front
        // rows it actually no longer has.
        self.trim_chat_to(CHAT_LIMIT.saturating_sub(1), cx);
        self.chat_rows.push_back(row);
        let count = self.chat_list.item_count();
        self.chat_list.splice(count..count, 1);
        if self.chat_rows.len() == 1 {
            tracing::info!("chat message received");
        }
        if !self.chat_follow {
            self.chat_unread = self.chat_unread.saturating_add(1);
        }
    }

    /// Pins the chat to the newest message again, for the return button and a
    /// scroll that reached the bottom.
    fn follow_chat(&mut self, cx: &mut Context<Self>) {
        self.reset_chat_follow();
        self.trim_chat(cx);
        self.scroll_chat_to_bottom();
        cx.notify();
    }

    /// Puts the chat back on the newest message with nothing counted or
    /// pending. A paused chat keeps its own state until one of the resume
    /// paths calls this.
    fn reset_chat_follow(&mut self) {
        self.chat_follow = true;
        self.chat_unread = 0;
    }

    fn scroll_chat_to_bottom(&self) {
        let count = self.chat_list.item_count();
        if count > 0 {
            // Bottom alignment treats an item index at the end as pinned. The
            // reveal helper stores a normal offset and would leave the list
            // stuck there when the next message arrives.
            self.chat_list.scroll_to(ListOffset {
                item_ix: count,
                offset_in_item: px(0.0),
            });
        }
    }

    /// Whether the list is pinned to the bottom. Bottom alignment keeps the
    /// logical top at the item count while pinned and below it once scrolled.
    fn chat_at_bottom(&self) -> bool {
        chat_is_at_bottom(
            self.chat_list.logical_scroll_top().item_ix,
            self.chat_list.item_count(),
        )
    }

    /// Drops the oldest chat rows beyond `CHAT_LIMIT` and moves the list
    /// state's front with them, so the scroll offset stays on the same rows.
    fn trim_chat(&mut self, cx: &mut Context<Self>) {
        self.trim_chat_to(CHAT_LIMIT, cx);
    }

    fn trim_chat_to(&mut self, limit: usize, _cx: &mut Context<Self>) {
        let mut removed = 0;
        while self.chat_rows.len() > limit {
            let Some(row) = self.chat_rows.pop_front() else {
                break;
            };
            if let Some(message) = row.message() {
                self.release_chat_message(message);
            }
            removed += 1;
        }
        if removed > 0 {
            let count = self.chat_list.item_count();
            self.chat_list.splice(0..removed.min(count), 0);
        }
    }

    /// Resolve a message once and own its emote images for as long as the
    /// row is retained. Rendering reads the fragments from this cache.
    fn cache_chat_message(&mut self, message: &ChatMessage, _cx: &mut Context<Self>) {
        let parts: Vec<ChatPart> = resolve(
            &message.text,
            &message.emotes,
            &self.seven_tv_channel,
            &self.seven_tv_global,
        )
        .into_iter()
        .map(chat_part)
        .collect();
        for part in &parts {
            if let ChatPart::Emote { key, .. } = part {
                *self.chat_image_refs.entry(key.to_string()).or_default() += 1;
            }
        }
        self.chat_fragments.insert(message.id.clone(), parts);
    }

    fn release_chat_message(&mut self, message: &ChatMessage) {
        let fragments = self.chat_fragments.remove(&message.id);
        let keys: Vec<String> = fragments
            .unwrap_or_default()
            .into_iter()
            .filter_map(|part| match part {
                ChatPart::Emote { key, .. } => Some(key.to_string()),
                ChatPart::Text(_) => None,
            })
            .collect();
        for key in keys {
            let Some(count) = self.chat_image_refs.get_mut(&key) else {
                continue;
            };
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.chat_image_refs.remove(&key);
                self.chat_frame_timings.remove(&key);
                self.image_requests
                    .borrow_mut()
                    .retain(|(requested, _)| requested != &key);
                self.deferred_images
                    .retain(|(deferred, _)| deferred != &key);
                let removed = self.images.remove(&key);
                self.release_images(removed);
            }
        }
    }

    fn start_seven_tv(&mut self, channel_id: String, cx: &mut Context<Self>) {
        if self.seven_tv_channel_id.as_deref() == Some(channel_id.as_str()) {
            return;
        }
        self.seven_tv_generation += 1;
        let generation = self.seven_tv_generation;
        self.seven_tv_retry_at = None;
        self.seven_tv_events = None;
        if let Some(cancel) = self.seven_tv_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.seven_tv_cancel = Some(cancel.clone());
        self.seven_tv_channel = EmoteSet::default();
        self.seven_tv_global = EmoteSet::default();
        let loaded_channel = channel_id.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // Six independent requests: one slow provider must not
                    // hold up the other five, and one failure is local.
                    std::thread::scope(|scope| {
                        let seven_channel = scope.spawn(|| {
                            SevenTv::new()
                                .with_cancel(cancel.clone())
                                .channel_set(&channel_id)
                        });
                        let seven_global =
                            scope.spawn(|| SevenTv::new().with_cancel(cancel.clone()).global_set());
                        let ffz_channel = scope.spawn(|| {
                            Ffz::new()
                                .with_cancel(cancel.clone())
                                .channel_set(&channel_id)
                        });
                        let ffz_global =
                            scope.spawn(|| Ffz::new().with_cancel(cancel.clone()).global_set());
                        let bttv_channel = scope.spawn(|| {
                            Bttv::new()
                                .with_cancel(cancel.clone())
                                .channel_set(&channel_id)
                        });
                        let bttv_global =
                            scope.spawn(|| Bttv::new().with_cancel(cancel.clone()).global_set());
                        let panic =
                            || spectate_chat::Error::Http("emote fetch panicked".to_string());
                        (
                            seven_channel.join().unwrap_or_else(|_| Err(panic())),
                            seven_global.join().unwrap_or_else(|_| Err(panic())),
                            ffz_channel.join().unwrap_or_else(|_| Err(panic())),
                            ffz_global.join().unwrap_or_else(|_| Err(panic())),
                            bttv_channel.join().unwrap_or_else(|_| Err(panic())),
                            bttv_global.join().unwrap_or_else(|_| Err(panic())),
                        )
                    })
                })
                .await;

            this.update(cx, |this, cx| {
                if this.seven_tv_generation != generation {
                    return;
                }

                let mut ffz = EmoteSet::default();
                let mut bttv = EmoteSet::default();
                let mut global = EmoteSet::default();
                for (set, label, target) in [
                    (result.2, "FFZ channel", &mut ffz),
                    (result.4, "BTTV channel", &mut bttv),
                ] {
                    match set {
                        Ok(set) => {
                            tracing::info!(emotes = set.len(), %label, "channel emotes loaded");
                            *target = set;
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, %label, "could not load channel emotes");
                        }
                    }
                }
                let seven = match result.0 {
                    Ok(loaded) => {
                        tracing::info!(emotes = loaded.set.len(), "7TV channel emotes loaded");
                        // The id is set only after a successful lookup, so a
                        // failed 7TV load is retried instead of being cached
                        // as "this channel has no 7TV" for the whole session.
                        this.seven_tv_channel_id = Some(loaded_channel.clone());
                        // The set id is what the EventAPI subscribes to, so an
                        // emote change made mid-stream arrives without a rejoin.
                        if let Some(set_id) = loaded.id {
                            this.seven_tv_events = SevenTvEvents::watch(&set_id);
                        }
                        loaded.set
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "could not load 7TV channel emotes");
                        // The chat socket may stay up for hours, so a failed
                        // lookup needs its own retry timer, not just a rejoin.
                        this.seven_tv_retry_at = Some(Instant::now() + Duration::from_secs(60));
                        EmoteSet::default()
                    }
                };
                this.ffz_channel = ffz;
                this.bttv_channel = bttv;
                let channel =
                    spectate_chat::merge_sets(&this.ffz_channel, &this.bttv_channel, &seven);

                for (set, label) in [
                    (result.3, "FFZ global"),
                    (result.5, "BTTV global"),
                    (result.1, "7TV global"),
                ] {
                    match set {
                        Ok(set) => {
                            tracing::info!(emotes = set.len(), %label, "global emotes loaded");
                            for emote in set.iter() {
                                global.insert(emote.clone());
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, %label, "could not load global emotes");
                        }
                    }
                }
                this.seven_tv_channel = channel;
                this.seven_tv_global = global;

                this.queue_all_emote_images(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A live set change swaps the resolved set and re-resolves the retained
    /// rows, the same way a channel switch does.
    fn take_seven_tv_update(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(set) = self
            .seven_tv_events
            .as_ref()
            .and_then(SevenTvEvents::take_update)
        else {
            return false;
        };

        tracing::info!(emotes = set.len(), "7TV emote set changed");
        // The live update carries only the 7TV set. Re-merge it over the FFZ
        // and BTTV sets loaded at join, or a 7TV edit would delete them.
        self.seven_tv_channel =
            spectate_chat::merge_sets(&self.ffz_channel, &self.bttv_channel, &set);
        self.queue_all_emote_images(cx);
        true
    }

    /// A set change invalidates every resolved row. Drop the old images and
    /// resolve the retained rows once, not on every following paint.
    fn queue_all_emote_images(&mut self, cx: &mut Context<Self>) {
        let removed = self.images.remove_prefix("emote:");
        self.release_images(removed);
        self.image_requests
            .borrow_mut()
            .retain(|(key, _)| !key.starts_with("emote:"));
        self.deferred_images
            .retain(|(key, _)| !key.starts_with("emote:"));
        self.chat_fragments.clear();
        self.chat_image_refs.clear();
        self.chat_frame_timings
            .retain(|key, _| !key.starts_with("emote:"));
        let messages: Vec<ChatMessage> = self
            .chat_rows
            .iter()
            .filter_map(|row| row.message().cloned())
            .collect();
        for message in messages {
            self.cache_chat_message(&message, cx);
        }
    }

    /// One retained chat row. The list calls this only for visible rows and
    /// the overdraw, so offscreen messages have no layout, paint, or animation
    /// work.
    fn render_chat_row(
        &self,
        index: usize,
        chat_width: f32,
        phase: Duration,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.chat_rows.get(index) else {
            return div().into_any_element();
        };
        let sequence = self
            .chat_sequence
            .saturating_sub(self.chat_rows.len() as u64)
            .saturating_add(index as u64);
        let message = match row {
            ChatRow::Message(message) => message,
            ChatRow::Raid(raid) => return self.render_raid_row(raid, sequence, chat_width, cx),
        };
        let mut emote_ordinal = 0usize;
        let density = self.chat_density;
        let mut row = div()
            .id(SharedString::from(format!("chat-row:{sequence}")))
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(2.0))
            .px(px(8.0))
            .py(px(density.row_padding()))
            .w(px((chat_width - 18.0).max(1.0)))
            .overflow_hidden()
            .pb(px(CHAT_ROW_GAP))
            .text_size(px(density.font_size()))
            .line_height(px(density.line_height()));
        let focused = self.chat_focused.as_deref() == Some(message.id.as_str());
        let focus_id = message.id.clone();
        let menu_message = message.clone();
        row = row
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.chat_focused.as_deref() != Some(focus_id.as_str()) {
                    this.chat_focused = Some(focus_id.clone());
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_chat_menu(
                        menu_message.clone(),
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        window,
                        cx,
                    );
                }),
            );
        let viewer = self.auth.as_ref();
        let own_row = viewer.is_some_and(|auth| is_own_author(&message.author.login, &auth.login));
        let mentioned = !own_row
            && viewer.is_some_and(|auth| spectate_chat::mentions(&message.text, &auth.login));
        // The surface this row is painted on, so the author name can be kept
        // readable against it. A clicked row keeps a surface until another one
        // takes it, so the copy target stays visible. The viewer's own rows
        // keep the same stripe.
        let row_background = if self.chat_highlight.matches(message) || own_row {
            SELECTED
        } else if focused {
            HOVER
        } else if mentioned {
            MENTION_TINT
        } else if sequence % 2 == 1 {
            CHAT_ALT
        } else {
            PANEL
        };
        if row_background != PANEL {
            row = row.bg(rgb(row_background));
        }
        if row_background == MENTION_TINT {
            row = row.border_l_2().border_color(rgb(ACCENT));
        }

        for badge in &message.author.badges {
            if let Some(label) = badge_label(&badge.name) {
                row = row.child(
                    div()
                        .px(px(3.0))
                        .py(px(1.0))
                        .rounded(px(2.0))
                        .bg(rgb(RAISED))
                        .text_size(px(8.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(MUTED))
                        .child(label),
                );
            }
        }

        // The send time is the server's, not the arrival time: a slow paint
        // or a reconnect cannot relabel a message.
        if let Some(clock) = chat_send_time(
            self.settings.chat_timestamps,
            message.sent_at,
            self.local_utc_offset,
        ) {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(px((density.font_size() - 1.5).max(8.0)))
                    .text_color(rgb(DIM))
                    .child(SharedString::from(clock)),
            );
        }

        let color = message
            .author
            .color
            .as_deref()
            .and_then(|color| self.author_colors.get(color, row_background))
            .unwrap_or(TEXT);
        let author = message.author.name.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!("chat-author:{sequence}")))
                .cursor_pointer()
                .text_color(rgb(color))
                .font_weight(FontWeight::BOLD)
                .hover(|style| style.text_color(rgb(TEXT)))
                .child(SharedString::from(format!("{}:", message.author.name)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toggle_chat_highlight(&author, cx);
                })),
        );

        let built;
        let parts: &[ChatPart] = match self.chat_fragments.get(&message.id) {
            Some(parts) => parts.as_slice(),
            None => {
                built = resolve(
                    &message.text,
                    &message.emotes,
                    &self.seven_tv_channel,
                    &self.seven_tv_global,
                )
                .into_iter()
                .map(chat_part)
                .collect::<Vec<ChatPart>>();
                built.as_slice()
            }
        };
        let mut previous_emote = false;
        let mut link_ordinal = 0usize;
        // The row width without its 8px side padding. A text span capped here
        // gets a definite width to wrap inside, so a URL or a long word breaks
        // in the column instead of running under the panel border.
        let text_max = px((chat_width - 34.0).max(1.0));
        let text_span = |text: &str, color: u32| {
            div()
                .flex_shrink()
                .min_w(px(0.0))
                .max_w(text_max)
                .text_color(rgb(color))
                .child(SharedString::from(text.to_string()))
        };
        for part in parts {
            match part {
                ChatPart::Text(text) => {
                    previous_emote = false;
                    for run in split_links(text) {
                        match run {
                            LinkRun::Text(text) => {
                                // Another user naming the viewer gets the name
                                // in the accent colour. The rest of the line
                                // keeps the normal text colour.
                                let login = viewer
                                    .filter(|_| !own_row)
                                    .map(|auth| auth.login.as_str())
                                    .filter(|login| !login.is_empty());
                                let ranges = login
                                    .map(|login| mention_ranges(text, login))
                                    .unwrap_or_default();
                                if ranges.is_empty() {
                                    row = row.child(text_span(text, TEXT));
                                } else {
                                    let mut cursor = 0;
                                    for range in ranges {
                                        if cursor < range.start {
                                            row = row
                                                .child(text_span(&text[cursor..range.start], TEXT));
                                        }
                                        row = row.child(text_span(
                                            &text[range.start..range.end],
                                            ACCENT,
                                        ));
                                        cursor = range.end;
                                    }
                                    if cursor < text.len() {
                                        row = row.child(text_span(&text[cursor..], TEXT));
                                    }
                                }
                            }
                            LinkRun::Link(url) => {
                                // A click opens the link and stops there: the
                                // row has no selection of its own, and the
                                // channel stays as it is.
                                let ordinal = link_ordinal;
                                link_ordinal += 1;
                                let opened = url.to_string();
                                row = row.child(
                                    text_span(url, LINK)
                                        .id(SharedString::from(format!(
                                            "chat-link:{sequence}:{ordinal}"
                                        )))
                                        .cursor_pointer()
                                        .underline()
                                        .hover(|style| style.text_color(rgb(TEXT)))
                                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            if !win32::open_url(&opened) {
                                                tracing::warn!("could not open a chat link");
                                            }
                                        })),
                                );
                            }
                        }
                    }
                }
                ChatPart::Emote { emote, key } => {
                    let key: &str = key;
                    let emote_size = density.emote_size();
                    let zero_width_offset = if emote.zero_width && previous_emote {
                        -(emote_size - 4.0)
                    } else {
                        0.0
                    };
                    previous_emote = true;

                    let width = (emote_size * emote.width as f32 / emote.height.max(1) as f32)
                        .clamp(10.0, 96.0);
                    let hovered_emote = emote.clone();
                    let ordinal = emote_ordinal;
                    emote_ordinal += 1;
                    self.images.protect(key);
                    let image = self.images.peek(key).cloned();
                    if image.is_none()
                        && (!self.images.settled(key) || self.images.retry_ready(key))
                    {
                        self.request_chat_image(key.to_string(), emote.url.clone());
                    }
                    let pending =
                        image.is_none() && !self.images.settled(key) && self.image_is_pending(key);
                    let mut slot = div()
                        .ml(px(zero_width_offset))
                        .w(px(width))
                        .h(px(emote_size))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .id(SharedString::from(format!(
                            "emote-hover:{sequence}:{ordinal}:{}",
                            emote.id
                        )))
                        .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                            this.hover_chat_emote(hovered_emote.clone(), *hovered, window, cx)
                        }));

                    if let Some(image) = image {
                        if image.frame_count() <= 1 {
                            // A still emote is a normal image element. The
                            // animation canvas is only for multi-frame images.
                            slot = slot.child(
                                img(ImageSource::Render(image.clone()))
                                    .object_fit(ObjectFit::Contain)
                                    .w_full()
                                    .h_full(),
                            );
                        } else {
                            // Paint every copy from the chat's one clock.
                            // GPUI's img owns a private clock per element, so
                            // duplicates would start at different frames.
                            let timing =
                                self.chat_frame_timings
                                    .get(key)
                                    .cloned()
                                    .unwrap_or_else(|| {
                                        Arc::new(FrameTiming::new(image.frame_count(), |index| {
                                            Duration::from(image.delay(index))
                                        }))
                                    });
                            let frame = timing.frame_at(phase);
                            // Wake on this frame's deadline instead of asking
                            // for every display frame while the row is visible.
                            if let Some(remaining) = timing.next_delay(phase) {
                                self.schedule_emote_frame(self.chat_epoch + phase + remaining, cx);
                            }
                            let painted = image.clone();
                            slot = slot.child(
                                canvas(
                                    move |_, _, _| frame,
                                    move |bounds, frame, window, _| {
                                        let _ = window.paint_image(
                                            bounds,
                                            Corners::default(),
                                            painted.clone(),
                                            frame,
                                            false,
                                        );
                                    },
                                )
                                .w_full()
                                .h_full(),
                            );
                        }
                    } else if pending {
                        // Keep the reserved width so rows do not jump, but
                        // show the emote name instead of an anonymous gray
                        // block while the image downloads.
                        slot = slot.child(
                            div()
                                .w_full()
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .overflow_hidden()
                                .text_size(px(9.0))
                                .text_color(rgb(DIM))
                                .child(SharedString::from(emote.name.clone())),
                        );
                    } else {
                        slot = slot.child(
                            div()
                                .w_full()
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .overflow_hidden()
                                .text_size(px(9.0))
                                .text_color(rgb(DIM))
                                .child(SharedString::from(emote.name.clone())),
                        );
                    }
                    row = row.child(slot);
                }
            }
        }

        row.into_any_element()
    }

    /// A raid is not a message, so it paints on its own surface and shows one
    /// control instead of a body that can be focused or copied.
    fn render_raid_row(
        &self,
        raid: &RaidNotice,
        sequence: u64,
        chat_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let density = self.chat_density;
        let color = raid
            .color
            .as_deref()
            .and_then(|color| self.author_colors.get(color, RAISED))
            .unwrap_or(TEXT);
        let text_max = px((chat_width - 34.0).max(1.0));
        let login = raid.login.clone();

        div()
            .id(SharedString::from(format!("chat-raid:{sequence}")))
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(density.row_padding()))
            .w(px((chat_width - 18.0).max(1.0)))
            .overflow_hidden()
            .pb(px(CHAT_ROW_GAP))
            .text_size(px(density.font_size()))
            .line_height(px(density.line_height()))
            .bg(rgb(RAISED))
            .child(
                div()
                    .flex_shrink()
                    .min_w(px(0.0))
                    .max_w(text_max)
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(color))
                    .child(SharedString::from(raid.display_name.clone())),
            )
            .child(
                div()
                    .flex_shrink()
                    .min_w(px(0.0))
                    .max_w(text_max)
                    .text_color(rgb(TEXT))
                    .child(SharedString::from(raid.text())),
            )
            .child(
                div()
                    .id(SharedString::from(format!("chat-raid-open:{sequence}")))
                    .flex_none()
                    .cursor_pointer()
                    .text_color(rgb(ACCENT_ON_DARK))
                    .hover(|style| style.text_color(rgb(TEXT)))
                    .child(SharedString::from("Open channel"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.watch_channel(login.clone(), cx)
                    })),
            )
            .into_any_element()
    }

    /// Load the larger card image when a 7TV emote is hovered. The card opens
    /// on the poll tick after the hover delay, so the download is already running.
    fn ensure_emote_card_image(&mut self, emote: &spectate_chat::Emote, cx: &mut Context<Self>) {
        let Some(url) = emote.preview_url.clone() else {
            return;
        };
        let key = emote_card_key(&emote.id);
        if !emote.preview_fallbacks.is_empty()
            && self.images.peek(&key).is_none()
            && !self.emote_card_fallbacks.contains_key(&emote.id)
        {
            self.emote_card_fallbacks.insert(
                emote.id.clone(),
                VecDeque::from(emote.preview_fallbacks.clone()),
            );
        }
        self.ensure_image(key, url, cx);
    }

    /// Try the next smaller card image after a failed or rejected load. The
    /// chain is 2x GIF, 1x GIF, then the static 4x WebP. It stops once the
    /// chain is empty, so a genuinely broken card does not retry in a loop.
    fn retry_emote_card_fallback(&mut self, key: String, card_id: &str, cx: &mut Context<Self>) {
        let fallback = self
            .emote_card_fallbacks
            .get_mut(card_id)
            .and_then(VecDeque::pop_front);
        let Some(fallback) = fallback else {
            self.emote_card_fallbacks.remove(card_id);
            return;
        };
        tracing::debug!(card = card_id, url = %fallback, "retrying the emote card with a smaller image");
        let removed = self.images.remove(&key);
        self.release_images(removed);
        self.ensure_image(key, fallback, cx);
    }

    /// Whether an image is downloading or waiting for a decode slot.
    fn image_is_pending(&self, key: &str) -> bool {
        self.images.is_loading(key)
            || self
                .deferred_images
                .iter()
                .any(|(deferred, _)| deferred == key)
            || self
                .image_requests
                .borrow()
                .iter()
                .any(|(requested, _)| requested == key)
    }

    /// A visible row asks for its image on the next load pass. The row is only
    /// laid out when it is visible or in the list overdraw, so offscreen
    /// history never queues a download and an LRU-evicted row reloads.
    fn request_chat_image(&self, key: String, url: String) {
        if url.is_empty()
            || !self.images.can_accept_visible()
            || self.images.peek(&key).is_some()
            || self.images.is_loading(&key)
            || self
                .deferred_images
                .iter()
                .any(|(deferred, _)| deferred == &key)
            || (self.images.settled(&key) && !self.images.retry_ready(&key))
        {
            return;
        }
        let mut requests = self.image_requests.borrow_mut();
        if requests.iter().any(|(requested, _)| requested == &key)
            || requests.len() >= DEFERRED_IMAGES_LIMIT
        {
            return;
        }
        // Paint walks the visible rows from the top, so the newest row at the
        // bottom requests last. Push it to the front to load what the user is
        // watching before older visible rows above it.
        requests.push_front((key, url));
    }

    fn load_requested_images(&mut self, cx: &mut Context<Self>) {
        loop {
            if self.image_loads.is_full() {
                break;
            }
            let Some((key, url)) = self.image_requests.borrow_mut().pop_front() else {
                break;
            };
            self.ensure_image(key, url, cx);
        }
    }

    /// Wake the shell when the chat's animated emotes change frame. A paint
    /// that asked for the display's next frame kept the whole shell at the
    /// monitor's rate for one emote at six frames a second.
    fn schedule_emote_frame(&self, due: Instant, cx: &mut Context<Self>) {
        let now = Instant::now();
        // A pending wake that still lies ahead of this deadline covers it.
        if let Some(pending) = self.emote_frame_due.get()
            && pending > now
            && pending <= due
        {
            return;
        }
        self.emote_frame_due.set(Some(due));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(due.saturating_duration_since(Instant::now()))
                .await;
            this.update(cx, |this, cx| {
                if this.emote_frame_due.get() != Some(due) {
                    return;
                }
                this.emote_frame_due.set(None);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn ensure_image(&mut self, key: String, url: String, cx: &mut Context<Self>) {
        if url.is_empty() {
            return;
        }
        // Check the cache and in-flight set before the slot limit. A cached
        // image must not reserve a deferred slot, and a repeat render of a
        // queued key must not add a second entry.
        if self.images.get(&key).is_some() || self.images.is_loading(&key) {
            return;
        }
        if self.image_loads.is_full() || self.deferred_images.len() >= DEFERRED_IMAGES_LIMIT {
            if !self
                .deferred_images
                .iter()
                .any(|(deferred, _)| deferred == &key)
            {
                // A hover card is already waiting on this image, so it goes
                // ahead of the chat backlog. A full queue drops the oldest
                // chat key; that emote loads again when it is visible.
                if emote_card_id(&key).is_some() {
                    self.deferred_images.push_front((key, url));
                    self.deferred_images.truncate(DEFERRED_IMAGES_LIMIT);
                } else if self.deferred_images.len() < DEFERRED_IMAGES_LIMIT {
                    self.deferred_images.push_back((key, url));
                }
            }
            return;
        }
        if !self.images.begin_load(key.clone()) {
            return;
        }
        if !self.image_loads.acquire() {
            // The slot check above makes this unreachable on the UI thread. A
            // reservation without a slot would still keep the key loading
            // forever, so give it back.
            let _ = self.images.remove(&key);
            return;
        }
        let max_dimension = if key.starts_with("storyboard:") {
            crate::image_decode::MAX_STORYBOARD_DIMENSION
        } else {
            crate::image_decode::MAX_DIMENSION
        };
        let card_id = emote_card_id(&key).map(str::to_owned);

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    spectate_chat::download_limited(&url, crate::image_decode::MAX_INPUT_BYTES)
                        .map_err(|err| err.to_string())
                        .and_then(|bytes| {
                            crate::image_decode::decode_image_with_dimension(&bytes, max_dimension)
                        })
                })
                .await;

            this.update(cx, |this, cx| {
                this.image_loads.release();
                let card = card_id.is_some();
                let visible_chat =
                    !card && key.starts_with("emote:") && this.images.is_protected(&key);
                match result {
                    Ok(decoded) => {
                        if key.starts_with("emote:") && !card {
                            let timing = FrameTiming::new(decoded.image.frame_count(), |index| {
                                Duration::from(decoded.image.delay(index))
                            });
                            this.chat_frame_timings
                                .insert(key.clone(), Arc::new(timing));
                        }
                        let card_key = key.clone();
                        let removed =
                            this.images
                                .finish_load_weighted(key, decoded.image, decoded.bytes);
                        this.release_images(removed);
                        if let Some(card_id) = card_id.as_ref() {
                            // The cache can still reject the decoded image
                            // when every cached frame is visible. In that
                            // case, continue down the fallback chain instead
                            // of leaving a gray card.
                            if this.images.peek(&card_key).is_some() {
                                this.emote_card_fallbacks.remove(card_id);
                            } else {
                                this.retry_emote_card_fallback(card_key, card_id, cx);
                            }
                        }
                    }
                    Err(err) => {
                        tracing::debug!(error = %err, "could not decode an image");
                        this.images.fail_load(key.clone());
                        if let Some(card_id) = card_id.as_ref() {
                            this.retry_emote_card_fallback(key, card_id, cx);
                        }
                    }
                }
                if let Some(card_id) = card_id {
                    let image = this.images.get(&emote_card_key(&card_id)).cloned();
                    if let Some(image) = image
                        && let Some(handle) = this.emote_card.as_ref()
                    {
                        let _ = handle.update(cx, |view, _, cx| {
                            if view.id == card_id {
                                view.total = Some(frame_delays(&image));
                                view.image = Some(image);
                                view.started = Instant::now();
                                cx.notify();
                            }
                        });
                    }
                }
                this.start_deferred_image(cx);
                this.mark_boot_ready_when_avatars_settle(cx);
                if visible_chat {
                    // Replace the placeholder on the next frame, not after
                    // the poll. Set-load bursts are not visible requests.
                    cx.notify();
                } else if !card {
                    // Offscreen and avatar completions stay batched.
                    this.chat_images_dirty = true;
                }
            })
            .ok();
        })
        .detach();
    }

    fn start_deferred_image(&mut self, cx: &mut Context<Self>) {
        while !self.image_loads.is_full() {
            let Some((key, url)) = self.deferred_images.pop_front() else {
                break;
            };
            self.ensure_image(key, url, cx);
        }
    }

    /// The proxy joins its accept thread when dropped; retire it off the UI
    /// thread like the player process.
    fn drop_proxy(&mut self, cx: &mut Context<Self>) {
        if let Some(proxy) = self.proxy.take() {
            cx.background_executor()
                .spawn(async move { drop(proxy) })
                .detach();
        }
        self.proxy_shown = None;
        self.proxy_seekable = false;
        self.proxy_window_seconds = 0.0;
    }

    fn watch_ads(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if session.vod {
            return;
        }
        let generation = session.ad_generation;
        if let Some(cancel) = self.ad_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.ad_cancel = Some(cancel.clone());

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;

                let Some((current, url)) = this.update(cx, |this, _| this.ad_url()).ok().flatten()
                else {
                    break;
                };
                if current != generation {
                    break;
                }

                let request_cancel = cancel.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        Client::for_metadata()
                            .with_cancel(request_cancel)
                            .media_playlist(&url)
                    })
                    .await;

                let keep = this
                    .update(cx, |this, cx| this.handle_ad_poll(generation, result, cx))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    fn ad_url(&self) -> Option<(u64, Url)> {
        let session = self.session.as_ref()?;
        Some((session.ad_generation, session.normal_url.clone()))
    }

    fn handle_ad_poll(
        &mut self,
        generation: u64,
        result: Result<MediaPlaylist, spectate_twitch::Error>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        if session.ad_generation != generation {
            return false;
        }

        match result {
            Ok(media) => {
                if let Some(session) = self.session.as_mut() {
                    session.ad_errors = 0;
                }

                if media.ends_with_ad() {
                    let start_break = !self
                        .session
                        .as_ref()
                        .is_some_and(|session| session.in_break);
                    if start_break {
                        tracing::info!("ad break detected");
                        if let Some(session) = self.session.as_mut() {
                            session.in_break = true;
                            session.clean_backup = false;
                            session.clean_pending = false;
                            session.clean_retry_at = None;
                        }
                        self.status =
                            SharedString::from("Ad break. Finding a clean full-quality stream...");
                        self.status_is_error = false;
                        cx.notify();
                    }

                    // Once a clean backup is playing, polling the original
                    // list must not open another session every second. Wait
                    // for this break to end, or try to upgrade a preview.
                    if self.session.as_ref().is_some_and(|session| {
                        needs_clean_backup(session.clean_backup, session.low_quality)
                    }) {
                        self.start_clean(generation, cx);
                    }
                    return true;
                }

                let (was_in_break, had_clean_backup) = self
                    .session
                    .as_mut()
                    .map(|session| {
                        let was = session.in_break;
                        session.in_break = false;
                        session.clean_attempt += 1;
                        session.clean_pending = false;
                        session.clean_retry_at = None;
                        session.low_quality = false;
                        let had_clean_backup = session.clean_backup;
                        session.clean_backup = false;
                        (was, had_clean_backup)
                    })
                    .unwrap_or((false, false));
                if was_in_break {
                    let normal_url = self.session.as_ref().and_then(|session| {
                        break_return_url(&session.normal_url, had_clean_backup)
                    });
                    if let Some(url) = normal_url {
                        tracing::info!("ad break over; returning to the original stream");
                        self.status = SharedString::from(
                            "Ad break over. Returning to the original stream...",
                        );
                        self.status_is_error = false;
                        self.load_url(
                            &url,
                            "Ad break over. Returning to the original stream...",
                            false,
                            cx,
                        );
                    } else {
                        tracing::info!("ad break over");
                        self.status = SharedString::from("Ad break over.");
                        self.status_is_error = false;
                        cx.notify();
                    }
                    return true;
                }

                true
            }
            // A cancelled poll was replaced on purpose, usually by a break or
            // a session change. It is not a failure, and counting it would walk
            // the error budget into a recovery that nobody asked for.
            Err(spectate_twitch::Error::Cancelled) => {
                tracing::debug!("ad playlist poll cancelled");
                true
            }
            Err(err) => {
                let message = err.to_string();
                tracing::warn!(error = %message, "ad playlist poll failed");

                let fatal = err.is_fatal_playlist();
                let clean_backup = self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.clean_backup);
                // A clean backup has its own token, so a normal-list failure
                // does not count against the ladder that decides recovery.
                let errors = if clean_backup {
                    self.session
                        .as_ref()
                        .map(|session| session.ad_errors)
                        .unwrap_or(0)
                } else {
                    self.session
                        .as_mut()
                        .map(|session| {
                            session.ad_errors += 1;
                            session.ad_errors
                        })
                        .unwrap_or(0)
                };

                if normal_failure(clean_backup, fatal, errors) == NormalFailure::Recover {
                    self.recover(cx);
                    return false;
                }
                if clean_backup {
                    tracing::info!("keeping the clean backup through the normal-list failure");
                }
                true
            }
        }
    }

    fn start_clean(&mut self, generation: u64, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if session.clean_pending {
            return;
        }
        if session
            .clean_retry_at
            .is_some_and(|retry| Instant::now() < retry)
        {
            return;
        }

        let Some(wanted) = session
            .master
            .variants
            .iter()
            .find(|variant| variant.id == session.selected)
            .cloned()
            .or_else(|| session.master.variants.first().cloned())
        else {
            return;
        };
        let channel = session.channel.clone();
        let preview_active = session.low_quality;
        let attempt = if let Some(session) = self.session.as_mut() {
            session.clean_pending = true;
            session.clean_retry_at = None;
            session.clean_attempt += 1;
            session.clean_attempt
        } else {
            return;
        };

        self.status = SharedString::from(if preview_active {
            "Ad break. Trying to restore full quality..."
        } else {
            "Ad break. Looking for a full-quality stream."
        });
        let auth = self.auth.as_ref().map(|auth| auth.token.clone());
        let web_login = self
            .auth
            .as_ref()
            .is_some_and(|auth| is_web_login(&auth.client_id));
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = playback_client(auth, web_login);
                    let mut last_error = None;

                    for player_type in [
                        spectate_twitch::PlayerType::Popout,
                        spectate_twitch::PlayerType::MobileWeb,
                        spectate_twitch::PlayerType::Embed,
                    ] {
                        let resolved = match client.resolve_backup(
                            &channel,
                            &wanted,
                            player_type,
                        ) {
                            Ok(resolved) => resolved,
                            Err(err) => {
                                last_error = Some(err);
                                continue;
                            }
                        };

                        if resolved.selected.resolution != wanted.resolution {
                            tracing::debug!(
                                ?player_type,
                                wanted = ?wanted.resolution,
                                got = ?resolved.selected.resolution,
                                "backup session has a different rendition"
                            );
                            continue;
                        }

                        match client.media_playlist(&resolved.selected.url) {
                            Ok(media) if media.has_clean_tail() => {
                                tracing::info!(
                                    ?player_type,
                                    variant = %resolved.selected.id,
                                    "clean full-quality backup session found"
                                );
                                return Ok((resolved, false));
                            }
                            Ok(_) => {
                                tracing::info!(?player_type, "backup session has an ad at its tail");
                            }
                            Err(err) => {
                                tracing::debug!(?player_type, error = %err, "backup playlist failed");
                                last_error = Some(err);
                            }
                        }
                    }

                    if preview_active {
                        return Err(last_error.unwrap_or_else(|| {
                            spectate_twitch::Error::Twitch(
                                "no clean full-quality session was available".to_string(),
                            )
                        }));
                    }

                    // Every full-quality session can carry the same channel-wide
                    // break. The picture-by-picture list is the last resort:
                    // lower resolution, but clean. Keep retrying the full lists
                    // while this plays.
                    match client.resolve_clean(&channel, &wanted) {
                        Ok(resolved) => {
                            let preview = resolved.selected.resolution != wanted.resolution;
                            match client.media_playlist(&resolved.selected.url) {
                                Ok(media) if media.has_clean_tail() => {
                                    tracing::info!(
                                        variant = %resolved.selected.id,
                                        resolution = ?resolved.selected.resolution,
                                        preview,
                                        "clean preview session found"
                                    );
                                    return Ok((resolved, preview));
                                }
                                Ok(_) => {
                                    tracing::info!("preview session has an ad at its tail");
                                    last_error = Some(spectate_twitch::Error::Twitch(
                                        "the preview list was also in an ad".to_string(),
                                    ));
                                }
                                Err(err) => {
                                    tracing::debug!(error = %err, "preview playlist failed");
                                    last_error = Some(err);
                                }
                            }
                        }
                        Err(err) => {
                            tracing::debug!(error = %err, "preview session failed to resolve");
                            last_error = Some(err);
                        }
                    }

                    Err(last_error.unwrap_or_else(|| {
                        spectate_twitch::Error::Twitch(
                            "no clean full-quality or preview session was available".to_string(),
                        )
                    }))
                })
                .await;

            this.update(cx, |this, cx| {
                this.handle_clean_resolve(generation, attempt, result, cx);
            })
            .ok();
        })
        .detach();
    }

    fn handle_clean_resolve(
        &mut self,
        generation: u64,
        attempt: u64,
        result: Result<(Resolved, bool), spectate_twitch::Error>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if !clean_result_is_current(
            session.ad_generation,
            generation,
            session.clean_attempt,
            attempt,
            session.in_break,
        ) {
            return;
        }
        session.clean_pending = false;

        match result {
            Ok((resolved, preview)) => {
                let url = resolved.selected.url.clone();
                session.clean_retry_at = None;

                if preview {
                    let was_preview = session.low_quality;
                    session.low_quality = true;
                    session.clean_retry_at = Some(Instant::now() + Duration::from_secs(5));
                    let label = variant_label(&resolved.selected);
                    self.status = SharedString::from(format!(
                        "Ad break. Full quality unavailable; playing {label} preview."
                    ));
                    tracing::info!(
                        variant = %resolved.selected.id,
                        resolution = ?resolved.selected.resolution,
                        "clean preview resolved"
                    );
                    // A preview that is already playing is the fallback; do
                    // not reload it on every upgrade attempt.
                    let loaded = if !was_preview {
                        self.load_url(
                            &url,
                            "Ad break. Switching to a low-quality preview...",
                            false,
                            cx,
                        )
                    } else {
                        true
                    };
                    if loaded {
                        self.status_is_error = false;
                    }
                    if let Some(session) = self.session.as_mut() {
                        session.clean_backup = true;
                    }
                } else {
                    tracing::info!(
                        variant = %resolved.selected.id,
                        "clean full-quality backup resolved"
                    );
                    // The original list is still the poll target. Keep the
                    // original master, selection, and web session too, so the
                    // return path restores the exact stream the viewer left.
                    // The break flag stays until that list reports a clean
                    // tail.
                    session.low_quality = false;
                    // The playing URL changes under the picker; close it so a
                    // stale click cannot switch renditions mid-break.
                    self.close_quality_now();
                    self.status = SharedString::from("Ad break. Switched to a clean stream.");
                    let loaded =
                        self.load_url(&url, "Ad break. Switched to a clean stream...", false, cx);
                    if loaded && let Some(session) = self.session.as_mut() {
                        session.clean_backup = true;
                        self.status_is_error = false;
                    }
                }
            }
            Err(err) => {
                session.clean_retry_at = Some(Instant::now() + Duration::from_secs(5));
                self.status = SharedString::from("Ad break. Still waiting for a clean stream.");
                self.status_is_error = false;
                tracing::warn!(error = %err, "could not resolve a clean stream");
            }
        }

        cx.notify();
    }

    /// The rendition chips, shared by the channel bar drawer and the Playback
    /// section of the settings sheet. A rendition pick pins it and is saved;
    /// the Best available row goes back to the app's own pick and clears it.
    fn quality_chip_list(
        &mut self,
        id_prefix: &'static str,
        show_label: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut chips = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
        if show_label {
            chips = chips.child(
                div()
                    .flex_none()
                    .text_size(px(9.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(DIM))
                    .child("QUALITY"),
            );
        }
        let chips_list = self.session.as_ref().map(PlaybackSession::quality_chips);
        let auto_selected = self.quality_auto();
        // The automatic row leads the list, so a chip's index is also the row
        // the keyboard cursor names. With nothing playing there is nothing to
        // pick, so the settings list shows no chip at all.
        let mut rows: Vec<(&str, &str)> = Vec::new();
        if self.session.is_some() {
            rows.push((
                quality_drawer::BEST_AVAILABLE,
                quality_drawer::BEST_AVAILABLE_LABEL,
            ));
        }
        rows.extend(chips_list.iter().flat_map(|chips| {
            chips
                .iter()
                .map(|(id, label)| (id.as_str(), label.as_str()))
        }));
        while self.quality_focus.len() < rows.len() {
            self.quality_focus.push(cx.focus_handle());
        }
        let selected = self
            .session
            .as_ref()
            .map(|session| session.selected.clone())
            .unwrap_or_default();
        for (index, (variant_id, label)) in rows.into_iter().enumerate() {
            let is_selected = chip_selected(
                auto_selected,
                index == 0,
                quality_drawer::is_current(variant_id, Some(selected.as_str())),
            );
            let variant_id = variant_id.to_string();
            let chip_id = SharedString::from(format!("{id_prefix}-{variant_id}"));
            let chip_focus = self.quality_focus[index].clone();
            let auto_row = index == 0;
            let picked = variant_id.clone();
            let mut chip = div()
                .id(chip_id)
                .track_focus(&chip_focus)
                .focus(focus::style)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if auto_row {
                        this.choose_best_available(cx);
                    } else {
                        this.select_quality(picked.clone(), cx);
                    }
                }))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5.0))
                .h(px(26.0))
                .px(px(9.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(rgb(if is_selected { ACCENT_RING } else { BORDER }))
                .bg(if is_selected {
                    rgba(ACCENT_SELECTION)
                } else {
                    rgb(RAISED)
                })
                .text_size(px(10.5))
                .text_color(rgb(if is_selected { TEXT } else { MUTED }))
                .hover(move |style| {
                    style
                        .bg(if is_selected {
                            rgb(ACCENT_HOVER)
                        } else {
                            rgb(HOVER)
                        })
                        .text_color(rgb(TEXT))
                })
                .active(move |style| {
                    style.bg(if is_selected {
                        rgb(ACCENT_ACTIVE)
                    } else {
                        rgb(RAISED)
                    })
                });
            // The dot's slot is laid out either way, so picking a rendition
            // does not widen the chip and reflow the wrapped row.
            chip = chip.child(
                div()
                    .w(px(4.0))
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .bg(if is_selected {
                        rgb(ACCENT_RING)
                    } else {
                        rgba(0x00000000)
                    }),
            );
            chips = chips.child(chip.child(SharedString::from(label.to_string())));
        }
        chips
    }

    /// A rendition picked by hand replaces the automatic one and stays picked:
    /// the adaptive step never argues with it.
    fn select_quality(&mut self, id: String, cx: &mut Context<Self>) {
        self.quality_pinned = true;
        self.adaptive_note = None;
        self.adaptive.reset();
        self.apply_quality(id, true, cx);
    }

    /// Switch renditions. `remember` saves the choice; an automatic step
    /// leaves the viewer's saved quality and channel preference alone.
    fn apply_quality(&mut self, id: String, remember: bool, cx: &mut Context<Self>) {
        // A new rendition is a new playback choice. It replaces a queued
        // recovery and invalidates a resolve that is still in flight.
        self.recover_at = None;
        self.recovering = false;
        self.recovery_resume_pending = false;
        self.recovery_backoff.reset();
        if let Some(cancel) = self.resolve_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.resolve_generation = self.resolve_generation.wrapping_add(1);

        let had_proxy = self.proxy.is_some();
        let vod_playing = self.session.as_ref().is_some_and(|session| session.vod);
        // A VOD starts a fresh media playlist at zero, so keep the playhead
        // where it was before the switch.
        let resume_at = if vod_playing {
            self.mpv
                .as_ref()
                .and_then(|mpv| mpv.stats().time_pos)
                .or_else(|| {
                    self.current_vod
                        .as_ref()
                        .and_then(|vod| self.settings.vod_positions.get(&vod.id).copied())
                })
                .filter(|position| position.is_finite() && *position >= 0.0)
        } else {
            None
        };
        let paused = vod_playing
            && self
                .mpv
                .as_ref()
                .and_then(|mpv| mpv.stats().paused)
                .unwrap_or(false);
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let Some(variant) = session
            .master
            .variants
            .iter()
            .find(|variant| variant.id == id)
            .cloned()
        else {
            return;
        };

        let channel = session.channel.clone();
        let vod = session.vod;
        let master = session.master.clone();
        let master_text = session.master_text.clone();
        let previous_selected = session.selected.clone();
        let previous_url = session.normal_url.clone();
        session.selected = variant.id.clone();
        session.normal_url = variant.url.clone();
        session.clean_backup = false;
        session.in_break = false;
        session.low_quality = false;
        session.clean_pending = false;
        session.clean_retry_at = None;
        session.ad_generation += 1;
        session.ad_errors = 0;

        self.pending_seek = if vod { resume_at } else { None };
        if !vod {
            // A new proxy starts at the live edge, so the old DVR offset no
            // longer describes this playback.
            self.live_behind = None;
        }
        // A VOD rendition is not this channel's live preference. Saving it
        // here would silently change the quality the next live join picks.
        if should_remember_quality(remember, vod) {
            self.remember_channel_quality(&channel, &variant.id);
            self.persist_settings("quality");
        }
        // The Audio rendition is the only audio-only switch now, so it also
        // drives the saved mode the player bar used to hold. Picking a video
        // rendition brings the video window back.
        let audio_only = audio_only_for(&variant.id);
        if self.settings.audio_only != audio_only {
            self.settings.audio_only = audio_only;
            self.apply_audio_only(audio_only);
            if !audio_only {
                self.fit_video();
            }
            self.persist_settings("audio only");
        }
        self.set_quality_open(false, cx);

        // A proxy serves one rendition, so a quality change starts a new one.
        let proxy_url = if had_proxy {
            self.drop_proxy(cx);
            self.start_hls_proxy_with(&channel, &master_text, &master, &variant)
        } else {
            None
        };
        let url = proxy_url.as_ref().unwrap_or(&variant.url);

        let loaded = if self.mpv.is_some() {
            self.load_url(
                url,
                &format!("Switching to {}...", variant_label(&variant)),
                paused,
                cx,
            )
        } else {
            self.start_playback(url, &channel, cx);
            true
        };
        if !loaded {
            // The player still has the previous stream. Put the session state
            // back before recovering, so the chips and mpv cannot disagree.
            if let Some(session) = self.session.as_mut() {
                session.selected = previous_selected;
                session.normal_url = previous_url;
            }
            if vod {
                self.status =
                    SharedString::from("Could not switch the VOD quality. Pick another quality.");
                self.status_is_error = true;
            } else {
                self.recover(cx);
            }
        } else if !vod && self.proxy.is_none() {
            self.watch_ads(cx);
        }
        cx.notify();
    }

    /// Live playback with no break session swapping underneath is the only
    /// case adaptive stepping touches. A switch during a break would restart
    /// the proxy mid-splice, and a VOD has its own picker.
    fn adaptive_applies(&self) -> bool {
        // A viewer who rewound is not watching the live edge, and a step would
        // restart the proxy at it.
        self.live_behind.is_none()
            && self.session.as_ref().is_some_and(|session| {
                !session.vod && !session.in_break && !session.clean_backup && !session.low_quality
            })
    }

    /// The rendition one step below or above the current one, bounded by the
    /// rendition this playback started on.
    fn quality_step_target(&self, step: adaptive::Step) -> Option<String> {
        let session = self.session.as_ref()?;
        let current = session
            .master
            .variants
            .iter()
            .find(|variant| variant.id == session.selected)?;
        let current_rank = quality_rank(current);
        let ceiling = self
            .quality_ceiling
            .as_ref()
            .and_then(|id| {
                session
                    .master
                    .variants
                    .iter()
                    .find(|variant| &variant.id == id)
            })
            .map(quality_rank);

        let target = match step {
            adaptive::Step::Down => session
                .master
                .variants
                .iter()
                .filter(|variant| variant.id != "audio_only")
                .filter(|variant| quality_rank(variant) < current_rank)
                .max_by_key(|variant| quality_rank(variant)),
            adaptive::Step::Up => session
                .master
                .variants
                .iter()
                .filter(|variant| variant.id != "audio_only")
                .filter(|variant| quality_rank(variant) > current_rank)
                .filter(|variant| ceiling.is_none_or(|ceiling| quality_rank(variant) <= ceiling))
                .min_by_key(|variant| quality_rank(variant)),
        }?;

        Some(target.id.clone())
    }

    /// Step one rendition while mpv reports sustained frame drops, and step
    /// back once playback has been clean long enough. The viewer's own pick
    /// wins over both. Returns true when a step changed the stream.
    fn adaptive_quality(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.adaptive_applies() {
            return false;
        }
        let Some(stats) = self.mpv.as_ref().map(|mpv| mpv.stats()) else {
            return false;
        };
        // A paused player decodes nothing, so its clean counters say nothing
        // about a stream nobody is watching.
        if stats.paused.unwrap_or(false) {
            return false;
        }
        // The rendition this playback started on is the highest a step up may
        // reach, so an automatic step never outbids the viewer's preference.
        if self.quality_ceiling.is_none() {
            self.quality_ceiling = self
                .session
                .as_ref()
                .map(|session| session.selected.clone());
        }

        let dropped = stats.dropped_frames.unwrap_or(0) + stats.decoder_dropped_frames.unwrap_or(0);
        let limits = adaptive::Limits {
            pinned: self.quality_pinned,
            at_floor: self.quality_step_target(adaptive::Step::Down).is_none(),
            at_ceiling: self.quality_step_target(adaptive::Step::Up).is_none(),
        };
        let Some(step) = self
            .adaptive
            .sample(self.adaptive_clock.elapsed(), dropped, limits)
        else {
            return false;
        };
        let Some(target) = self.quality_step_target(step) else {
            return false;
        };
        let label = self
            .session
            .as_ref()
            .and_then(|session| {
                session
                    .master
                    .variants
                    .iter()
                    .find(|variant| variant.id == target)
            })
            .map(variant_short_label)
            .unwrap_or_else(|| target.clone());
        self.adaptive_note = Some(SharedString::from(match step {
            adaptive::Step::Down => format!("stepped down to {label}: dropped frames"),
            adaptive::Step::Up => format!("stepped up to {label}: stream recovered"),
        }));
        tracing::info!(step = ?step, variant = %target, "adaptive quality step");
        self.apply_quality(target, false, cx);
        true
    }

    fn set_volume(&mut self, target: f32, cx: &mut Context<Self>) {
        let target = target.clamp(0.0, MAX_VOLUME);
        if target > 0.0 {
            self.last_volume = target;
        }
        self.muted = target <= 0.0;

        // A saved channel choice must not leak into the global fallback. When
        // no channel is active, the global setting is the only place to write.
        if let Some(channel) = self.playing_channel.clone() {
            let prefs = self.settings.channel_prefs_mut(&channel);
            prefs.muted = Some(self.muted);
            if target > 0.0 {
                prefs.volume = Some(target);
            }
        } else {
            if target > 0.0 {
                self.settings.volume = target;
            }
            self.settings.muted = self.muted;
        }

        if let Some(mpv) = self.mpv.as_mut()
            && let Err(err) = mpv.set_volume(target)
        {
            tracing::warn!(error = %err, "could not set volume");
        }

        self.persist_settings("volume");
        cx.notify();
    }

    fn toggle_time_display(&mut self, cx: &mut Context<Self>) {
        if self.current_vod.is_none() {
            return;
        }
        self.time_display = self.time_display.toggle();
        self.settings.time_remaining = self.time_display.is_remaining();
        self.persist_settings("time display");
        cx.notify();
    }

    /// The live chat size and the stored one are written together, so a reset
    /// or a drag can never leave the slider showing a size the chat does not
    /// render. Comparing against the stored value heals a pair that drifted.
    fn set_chat_density(&mut self, density: ChatDensity, cx: &mut Context<Self>) {
        let changed = (self.settings.chat_density - density.scale()).abs() > f32::EPSILON;
        self.chat_density = density;
        if !changed {
            return;
        }
        apply_slider_edit(&mut self.settings, SliderEdit::ChatText(density.scale()));
        self.persist_settings("chat density");
        cx.notify();
    }

    fn set_chat_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if !width.is_finite() {
            return;
        }
        let width = width.clamp(MIN_CHAT_WIDTH, MAX_CHAT_WIDTH);
        if (self.settings.chat_width - width).abs() < 0.5 {
            return;
        }
        apply_slider_edit(&mut self.settings, SliderEdit::ChatWidth(width));
        self.persist_settings("chat width");
        cx.notify();
    }

    fn set_chat_timestamps(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.chat_timestamps == on {
            return;
        }
        self.settings.chat_timestamps = on;
        self.persist_settings("chat timestamps");
        cx.notify();
    }

    /// The memory applies to the next playback that starts, so this setter
    /// never touches the stream that is playing.
    fn set_remember_quality(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.remember_quality == on {
            return;
        }
        self.settings.remember_quality = on;
        self.persist_settings("quality memory");
        cx.notify();
    }

    fn set_hardware_decode(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.hardware_decode == on {
            return;
        }
        self.settings.hardware_decode = on;
        self.persist_settings("hardware decode");
        if let Some(mpv) = self.mpv.as_mut()
            && let Err(err) = mpv.set_hardware_decode(on)
        {
            tracing::warn!(error = %err, "could not change hardware decoding");
        }
        cx.notify();
    }

    /// Restore one setting to its documented default through the same setter
    /// its row uses, so the live state, the stored file, and playback stay in
    /// step. The default itself comes from the store, not from this call site.
    fn reset_setting(&mut self, reset: SettingReset, cx: &mut Context<Self>) {
        let mut reset_to = self.settings.clone();
        reset.apply(&mut reset_to);
        match reset {
            SettingReset::ChatText => {
                self.set_chat_density(ChatDensity::new(reset_to.chat_density), cx)
            }
            SettingReset::ChatWidth => self.set_chat_width(reset_to.chat_width, cx),
            SettingReset::ChatTimestamps => self.set_chat_timestamps(reset_to.chat_timestamps, cx),
            SettingReset::HardwareDecode => self.set_hardware_decode(reset_to.hardware_decode, cx),
        }
    }

    /// Reconcile a held reset press with the pointer, so it can never outlive
    /// the button: a release on the control, a release anywhere else, and a
    /// release outside the window all arrive here as `held == false`.
    fn track_settings_reset_press(&mut self, held: bool, cx: &mut Context<Self>) {
        let press = self.settings_reset_press.after_pointer(held);
        if press != self.settings_reset_press {
            self.settings_reset_press = press;
            cx.notify();
        }
    }

    /// Apply a pointer report to the held slider. True when the report ended a
    /// press, so the caller can take the keyboard focus back with it.
    fn track_settings_slider(&mut self, pointer: SliderPointer, cx: &mut Context<Self>) -> bool {
        let next = next_slider_drag(self.settings_slider_drag, pointer);
        let ended = self.settings_slider_drag.is_some() && next.is_none();
        if next != self.settings_slider_drag {
            self.settings_slider_drag = next;
            cx.notify();
        }
        ended
    }

    /// End any held slider drag. The press's own slider, a release anywhere in
    /// the window, and a pointer move with the button up all end here, so a
    /// drag cannot outlive its button.
    fn end_settings_slider_drag(&mut self, cx: &mut Context<Self>) {
        self.track_settings_slider(SliderPointer::Release, cx);
    }

    /// End a press that came up off its track. gpui gives the frame keyboard
    /// focus on a mouse down, and that focus draws the ring, so the focus goes
    /// back to the window root: a release beside the slider must not leave a
    /// control that still looks held. The value is untouched here; it only
    /// moved while the pointer was over the track.
    fn end_settings_slider_drag_off_track(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.track_settings_slider(SliderPointer::Release, cx) {
            self.focus_handle.focus(window);
        }
    }

    fn cycle_vod_speed(&mut self, cx: &mut Context<Self>) {
        if self.current_vod.is_none() {
            return;
        }
        self.vod_speed = next_speed(self.vod_speed);
        self.status = SharedString::from(format!("VOD speed {}", compact_label(self.vod_speed)));
        self.status_is_error = false;
        if let Some(mpv) = self.mpv.as_mut()
            && let Err(err) = mpv.set_speed(self.vod_speed)
        {
            tracing::warn!(error = %err, "could not change VOD speed");
        }
        cx.notify();
    }

    /// Flip the VOD muted-range skip. The bar button and the keyboard both
    /// come through here, so the setting is written once.
    fn toggle_skip_muted(&mut self, cx: &mut Context<Self>) {
        self.settings.vod_skip_muted = !self.settings.vod_skip_muted;
        self.persist_settings("skip muted");
        self.sync_muted_badge();
        cx.notify();
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let target = if self.muted {
            self.last_volume.max(1.0)
        } else {
            0.0
        };
        self.set_volume(target, cx);
    }

    /// Show the brand-purple muted speaker over the video while the playhead
    /// is in a Twitch-muted VOD range and automatic skipping is off.
    fn sync_muted_badge(&mut self) {
        let active = !self.settings.vod_skip_muted
            && self.current_vod.is_some()
            && self.session.as_ref().is_some_and(|session| {
                self.mpv
                    .as_ref()
                    .and_then(|mpv| mpv.stats().time_pos)
                    .is_some_and(|position| muted_at(&session.muted, position))
            });
        if active == self.muted_badge {
            return;
        }
        self.muted_badge = active;
        let Some(mpv) = self.mpv.as_mut() else {
            return;
        };
        if let Err(err) = mpv.set_muted_icon(active) {
            tracing::warn!(error = %err, "could not update the muted badge");
        }
    }

    fn video_pane_width(&self, window: &Window) -> f32 {
        let total = f32::from(window.bounds().size.width);
        if self.video_fills_window() {
            if self.fullscreen {
                (total - self.right_panel_width_for(total)).max(1.0)
            } else {
                total
            }
        } else {
            (total - self.sidebar_width_for(total) - self.right_panel_width_for(total)).max(1.0)
        }
    }

    fn duration_seconds(&self) -> f64 {
        self.mpv
            .as_ref()
            .and_then(|mpv| mpv.stats().duration)
            .filter(|duration| *duration > 0.0)
            .or_else(|| {
                self.current_vod
                    .as_ref()
                    .map(|vod| vod.length_seconds as f64)
            })
            .unwrap_or(0.0)
    }

    fn seek_preview_at(&self, pointer_x: f32, window: &Window) -> Option<f64> {
        self.current_vod.as_ref()?;
        let duration = self.duration_seconds();
        if duration <= 0.0 {
            return None;
        }
        let pane_left = if self.video_fills_window() {
            0.0
        } else {
            self.sidebar_width_for(f32::from(window.bounds().size.width))
        };
        let track_width = (self.video_pane_width(window) - PLAYER_BAR_PADDING * 2.0).max(1.0);
        let fraction = seek_fraction(pointer_x, pane_left + PLAYER_BAR_PADDING, track_width);
        Some(fraction as f64 * duration)
    }

    fn commit_seek(&mut self, target: f64, cx: &mut Context<Self>) {
        self.pending_seek = None;
        let target = clamp_seek_target(target, self.duration_seconds());
        if let Some(mpv) = self.mpv.as_mut()
            && let Err(err) = mpv.seek(target)
        {
            tracing::warn!(error = %err, "could not seek VOD");
        }
        cx.notify();
    }

    fn nudge_seek(&mut self, delta: f64, cx: &mut Context<Self>) {
        let position = self
            .mpv
            .as_ref()
            .and_then(|mpv| mpv.stats().time_pos)
            .unwrap_or(0.0);
        if let Some(target) = seek_target(position, delta, self.duration_seconds()) {
            self.commit_seek(target, cx);
        }
    }

    fn render_player_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let stats = self.mpv.as_ref().map(|mpv| mpv.stats()).unwrap_or_default();
        let paused = stats.paused.unwrap_or(false);
        let muted = self.muted;
        let shown_volume = if muted {
            0.0
        } else {
            stats.volume.unwrap_or(self.last_volume)
        };
        let is_vod = self.current_vod.is_some();
        let pane_width = self.video_pane_width(window);
        let layout = player_bar_layout(pane_width);
        let full = layout == PlayerBarLayout::Full;
        let short = layout == PlayerBarLayout::Short;
        let tiny = layout == PlayerBarLayout::Tiny;
        let duration = self.duration_seconds();
        let position = self
            .seek_preview
            .or(stats.time_pos)
            .unwrap_or(0.0)
            .clamp(0.0, duration.max(0.0));
        let track_width = (pane_width - PLAYER_BAR_PADDING * 2.0).max(1.0);
        let progress = if duration > 0.0 {
            (position / duration) as f32
        } else {
            0.0
        };
        let resolution = if full {
            decoded_resolution(&stats).map(SharedString::from)
        } else {
            None
        };

        let mut rail = div()
            .absolute()
            .left(px(0.0))
            .top(px(7.0))
            .h(px(6.0))
            .w_full()
            .rounded(px(3.0))
            .bg(rgb(TRACK))
            .overflow_hidden();
        if is_vod && duration > 0.0 {
            rail = rail.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .h_full()
                    .w(px(track_width * progress))
                    .bg(rgb(TEXT)),
            );
            if let Some(session) = self.session.as_ref() {
                for segment in &session.muted {
                    let start = (segment.offset / duration).clamp(0.0, 1.0) as f32 * track_width;
                    let width = (segment.duration / duration).clamp(0.0, 1.0) as f32 * track_width;
                    if width <= 0.0 {
                        continue;
                    }
                    rail = rail.child(
                        div()
                            .absolute()
                            .left(px(start))
                            .top(px(0.0))
                            .h_full()
                            .w(px(width.max(1.0)))
                            .bg(rgb(ACCENT)),
                    );
                }
            }
        } else if !is_vod {
            rail = rail.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .h_full()
                    .w_full()
                    .bg(rgb(ACCENT_MUTED)),
            );
        }

        // Without a duration there is nothing to drag, so the handle is absent.
        let thumb = if duration > 0.0 {
            div()
                .absolute()
                .left(px((track_width * progress - 5.0).max(0.0)))
                .top(px(5.0))
                .w(px(10.0))
                .h(px(10.0))
                .rounded(px(5.0))
                .bg(rgb(TEXT))
        } else {
            div()
        };

        let seek_track = div()
            .id("player-seek")
            .relative()
            .h(px(20.0))
            .w_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.seek_preview = this.seek_preview_at(f32::from(event.position.x), window);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                let x = f32::from(event.position.x);
                let seeking = this.seek_preview.is_some();
                if !scrub_preview_on_move(event.dragging(), seeking) {
                    this.close_scrub_preview(cx);
                    cx.notify();
                    return;
                }
                if seeking {
                    this.seek_preview = this.seek_preview_at(x, window);
                    this.update_scrub_preview(x, window, cx);
                    cx.notify();
                    return;
                }
                if this.scrub_preview.is_some() {
                    this.update_scrub_preview(x, window, cx);
                    cx.notify();
                    return;
                }
                this.scrub_intent_at = Some(x);
                this.scrub_intent_generation = this.scrub_intent_generation.wrapping_add(1);
                let generation = this.scrub_intent_generation;
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(SCRUB_PREVIEW_DELAY).await;
                    this.update_in(cx, |this, window, cx| {
                        if this.scrub_intent_generation != generation {
                            return;
                        }
                        let Some(x) = this.scrub_intent_at.take() else {
                            return;
                        };
                        this.update_scrub_preview(x, window, cx);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.close_scrub_preview(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    let target = this
                        .seek_preview
                        .take()
                        .or_else(|| this.seek_preview_at(f32::from(event.position.x), window));
                    if let Some(target) = target {
                        this.commit_seek(target, cx);
                    } else {
                        cx.notify();
                    }
                }),
            )
            .child(rail)
            .child(thumb);

        let mut buttons = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(30.0))
            .w_full()
            .overflow_hidden()
            .child(
                player_icon_button(if paused { icons::PLAY } else { icons::PAUSE })
                    .id("toggle-pause")
                    .track_focus(self.player_bar_handle(PlayerBarControl::Pause))
                    .focus(focus::style)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pause(cx))),
            );
        if !is_vod {
            // The gap comes from mpv: `duration` is the end of the seekable
            // range and `time-pos` is the playhead. A paused player hides the
            // number, because it would only stand still.
            let live_delay = live_edge::delay(stats.duration, stats.time_pos);
            let shown_delay = if paused { None } else { live_delay };
            // With no range to measure the control cannot tell the edge from
            // the gap, so it stays clickable and reloads, as it used to.
            let range_known = stats.duration.is_some() && stats.time_pos.is_some();
            let can_jump = live_delay.is_some() || self.live_behind.is_some() || !range_known;
            let label = match shown_delay {
                Some(seconds) => format!("Live {seconds}s"),
                None => "Live".to_string(),
            };
            let mut live = player_button(label)
                .id("go-live")
                .track_focus(self.player_bar_handle(PlayerBarControl::GoLive))
                .focus(focus::style);
            if can_jump {
                live = live
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.jump_to_live(cx)));
            } else {
                // At the edge the control is a label: muted, a default cursor,
                // and no click. It keeps the shared hover that player_control
                // already sets, because gpui allows one hover style per element.
                live = live.text_color(rgb(MUTED)).cursor_default();
            }
            buttons = buttons.child(live);
            let seekable = self.proxy_seekable;
            if seekable {
                let back = if tiny {
                    player_icon_button(icons::REWIND)
                } else {
                    player_icon_label_button(icons::REWIND, "-10s")
                };
                buttons = buttons.child(
                    back.id("live-back")
                        .track_focus(self.player_bar_handle(PlayerBarControl::BackToLive))
                        .focus(focus::style)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.live_seek_back(cx)),
                        ),
                );
            } else if self.proxy.is_some() {
                // The proxy is up but its playlist is still filling; keep the
                // control visible so the DVR window can be found before it is
                // ready to seek.
                buttons = buttons.child(
                    player_button("DVR")
                        .id("live-back")
                        .track_focus(self.player_bar_handle(PlayerBarControl::BackToLive))
                        .focus(focus::style)
                        .bg(rgb(RAISED))
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.live_seek_back(cx)),
                        ),
                );
            }
        }

        if is_vod {
            let seek_back = if tiny {
                player_icon_button(icons::REWIND)
            } else {
                player_icon_label_button(icons::REWIND, "-10")
            };
            let seek_forward = if tiny {
                player_icon_button(icons::FORWARD)
            } else {
                player_icon_label_button(icons::FORWARD, "+10")
            };
            buttons = buttons
                .child(
                    seek_back
                        .id("seek-back")
                        .track_focus(self.player_bar_handle(PlayerBarControl::SeekBack))
                        .focus(focus::style)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.nudge_seek(-10.0, cx)),
                        ),
                )
                .child(
                    seek_forward
                        .id("seek-forward")
                        .track_focus(self.player_bar_handle(PlayerBarControl::SeekForward))
                        .focus(focus::style)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.nudge_seek(10.0, cx)),
                        ),
                );
            if !tiny {
                buttons = buttons.child(
                    player_button(compact_label(self.vod_speed))
                        .id("vod-speed")
                        .track_focus(self.player_bar_handle(PlayerBarControl::Speed))
                        .focus(focus::style)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.cycle_vod_speed(cx)),
                        ),
                );
            }

            buttons = buttons.child(
                player_button(if short { "Skip" } else { "Skip muted" })
                    .id("toggle-skip-muted")
                    .track_focus(self.player_bar_handle(PlayerBarControl::SkipMuted))
                    .focus(focus::style)
                    .bg(if self.settings.vod_skip_muted {
                        rgb(SELECTED)
                    } else {
                        rgb(RAISED)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.vod_skip_muted = !this.settings.vod_skip_muted;
                        this.persist_settings("skip muted");
                        this.sync_muted_badge();
                        cx.notify();
                    })),
            );
            buttons = buttons.child(
                player_button(if short { "Replay" } else { "Chat replay" })
                    .id("toggle-vod-chat")
                    .track_focus(self.player_bar_handle(PlayerBarControl::Replay))
                    .focus(focus::style)
                    .bg(if self.settings.vod_chat {
                        rgb(SELECTED)
                    } else {
                        rgb(RAISED)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_vod_chat(cx))),
            );
        }

        buttons = buttons.child(
            player_icon_button(volume_icon(shown_volume, muted))
                .id("toggle-mute")
                .track_focus(self.player_bar_handle(PlayerBarControl::Mute))
                .focus(focus::style)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_mute(cx))),
        );
        if !tiny {
            // The mute button still works at the narrowest width. Dropping
            // the slider and percentage keeps the fullscreen Chat button and
            // the transport controls inside the pane.
            buttons = buttons
                .child(volume_slider(
                    shown_volume,
                    self.volume_focus.clone(),
                    self.focus_handle.clone(),
                    cx,
                ))
                .child(
                    div()
                        .w(px(34.0))
                        .flex_none()
                        .text_size(px(10.0))
                        .text_color(rgb(MUTED))
                        .text_center()
                        .child(SharedString::from(format!("{shown_volume:.0}%"))),
                );
        }
        buttons = buttons.child(div().flex_1());
        if let Some(resolution) = resolution {
            buttons = buttons.child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(rgb(MUTED))
                    .child(resolution),
            );
        }
        let mut time_label = div()
            .id("time-display")
            .flex_none()
            .text_size(px(10.0))
            .text_color(if is_vod { rgb(MUTED) } else { rgb(LIVE_TEXT) })
            .child(SharedString::from(if is_vod {
                format_time_label(position, duration, self.time_display)
            } else if let Some(behind) = self.live_behind {
                format!("LIVE -{behind:.0}s")
            } else {
                "LIVE".to_string()
            }));
        if is_vod {
            time_label = time_label
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(TEXT)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_time_display(cx);
                }));
        }
        buttons = buttons.child(time_label);
        // The sleep timer cycles Off, 15, 30, 60, and 90 minutes. Off appears
        // as its own button while a timer runs so it can be cancelled at once.
        let sleep = self.sleep_timer.label(Instant::now());
        let sleep_text = match &sleep {
            Some(left) => SharedString::from(format!("Sleep {left}")),
            None => SharedString::from("Sleep"),
        };
        buttons = buttons.child(
            player_button(sleep_text)
                .id("sleep-timer")
                .track_focus(self.player_bar_handle(PlayerBarControl::Sleep))
                .focus(focus::style)
                .bg(if sleep.is_some() {
                    rgb(SELECTED)
                } else {
                    rgb(RAISED)
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cycle_sleep_timer(cx))),
        );
        if sleep.is_some() {
            buttons = buttons.child(
                player_button("Off")
                    .id("sleep-off")
                    .track_focus(self.player_bar_handle(PlayerBarControl::SleepOff))
                    .focus(focus::style)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_sleep_timer(cx)),
                    ),
            );
        }
        if !is_vod && self.proxy.is_none() && !self.settings.hls_proxy {
            // Make the missing DVR window visible without opening Stats. The
            // proxy toggle and the window length live in the settings sheet.
            buttons = buttons.child(
                div()
                    .flex_none()
                    .text_size(px(9.0))
                    .text_color(rgb(DIM))
                    .child(if tiny { "DVR" } else { "DVR off" }),
            );
        }
        buttons = buttons.child(
            (if tiny {
                player_icon_button(if self.fullscreen {
                    icons::COLLAPSE
                } else {
                    icons::EXPAND
                })
            } else {
                player_icon_label_button(
                    if self.fullscreen {
                        icons::COLLAPSE
                    } else {
                        icons::EXPAND
                    },
                    if self.fullscreen {
                        "Exit"
                    } else if full {
                        "Fullscreen"
                    } else {
                        "Full"
                    },
                )
            })
            .id("fullscreen")
            .track_focus(self.player_bar_handle(PlayerBarControl::Fullscreen))
            .focus(focus::style)
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_fullscreen(window, cx)),
            ),
        );
        if self.fullscreen && self.chat_available() {
            buttons = buttons.child(
                player_button("Chat")
                    .id("toggle-fullscreen-chat")
                    .track_focus(self.player_bar_handle(PlayerBarControl::Chat))
                    .focus(focus::style)
                    .bg(if self.fullscreen_chat {
                        rgb(SELECTED)
                    } else {
                        rgb(RAISED)
                    })
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_fullscreen_chat(cx)),
                    ),
            );
        }
        let fill_icon = if self.fill_window {
            icons::COLLAPSE
        } else {
            icons::FILL
        };
        let fill_button = match layout.fill_label(self.fill_window) {
            Some(label) => player_icon_label_button(fill_icon, label),
            None => player_icon_button(fill_icon),
        };
        buttons = buttons.child(
            fill_button
                .id("fill-window")
                .track_focus(self.player_bar_handle(PlayerBarControl::Fill))
                .focus(focus::style)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_fill_window(window, cx)
                })),
        );

        // The bar slides under the pointer during the fill transition. Its hover
        // handling together with the mpv window resize stalls the compositor,
        // so drop the bar's hit test for the length of the transition.
        let hover_block = div().absolute().top(px(0.0)).left(px(0.0)).size_full();
        let hover_block = if self.fill_anim.is_some() {
            hover_block.occlude()
        } else {
            hover_block
        };

        div()
            .flex_none()
            .relative()
            .h(px(PLAYER_BAR_HEIGHT))
            .w_full()
            .px(px(PLAYER_BAR_PADDING))
            .py(px(10.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .overflow_hidden()
            .bg(rgb(BG))
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(seek_track)
            .child(buttons)
            .child(hover_block)
    }

    /// The in-app settings sheet: sections down the left, the chosen one on
    /// the right. The card fades, scales, and rises into place over a backdrop
    /// that dims the shell. The video window is separate and sits above the
    /// shell, so it stays hidden until the close animation settles.
    fn settings_modal(&mut self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let bounds = window.bounds();
        let client_width = f32::from(bounds.size.width);
        let client_height = f32::from(bounds.size.height);
        let amount = self.settings_amount.clamp(0.0, 1.0);
        let card = settings_card_bounds(client_width, client_height, amount);
        let close_focus = self.settings_close_focus.clone();

        let mut nav = div()
            .w(px(SETTINGS_NAV_WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(8.0))
            .border_r_1()
            .border_color(rgb(BORDER));
        for section in SettingsSection::ALL {
            let active = self.settings_section == section;
            let handle = self.settings_nav_focus[section.nav_index()].clone();
            let entry = div()
                .id(section.id())
                .cursor_pointer()
                .h(px(34.0))
                .px(px(10.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .border_1()
                .border_color(rgba(0x00000000))
                .text_size(px(11.5))
                .text_color(rgb(if active { TEXT } else { MUTED }))
                .bg(rgb(if active { SELECTED } else { PANEL }))
                .hover(|style| {
                    style
                        .bg(rgb(if active { SELECTED } else { HOVER }))
                        .text_color(rgb(TEXT))
                })
                .active(|style| style.bg(rgb(if active { SELECTED } else { RAISED })))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.settings_section = section;
                    this.settings_focus = section.nav_index();
                    cx.notify();
                }))
                .child(section.label());
            nav = nav.child(settings_focusable(entry, &handle));
        }

        let header = div()
            .flex_none()
            .h(px(SETTINGS_HEADER_HEIGHT))
            .px(px(18.0))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::BOLD)
                    .child("Settings"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().text_size(px(9.5)).text_color(rgb(DIM)).child("Esc"))
                    .child(settings_focusable(
                        div()
                            .id("settings-close")
                            .cursor_pointer()
                            .w(px(26.0))
                            .h(px(26.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(rgba(0x00000000))
                            .text_color(rgb(MUTED))
                            .hover(|style| style.bg(rgb(RAISED)).text_color(rgb(TEXT)))
                            .active(|style| style.bg(rgb(HOVER)))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_settings(window, cx)
                            }))
                            .child(icon_svg(icons::CLOSE, MUTED, 12.0)),
                        &close_focus,
                    )),
            );

        let body = self.settings_body(cx);
        let scroll = self.settings_scroll.clone();
        let (thumb_top, thumb_height) = settings_scroll_thumb(
            f32::from(scroll.bounds().size.height),
            f32::from(scroll.max_offset().height),
            f32::from(scroll.offset().y),
        );

        div()
            .id("settings-backdrop")
            .occlude()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .bg(settings_backdrop(amount))
            // GPUI runs this listener for clicks on the card as well, so the
            // press position against the card's bounds decides the close. The
            // card is painted at those same animated bounds, so a click on it
            // never dismisses and a click outside never falls through. The
            // press is the anchor: a slider dragged past the card releases
            // outside. A press during the close animation does nothing.
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if !this.settings_open {
                    return;
                }
                let ClickEvent::Mouse(mouse) = event else {
                    return;
                };
                let bounds = window.bounds();
                if settings_click_hits_card(
                    mouse.down.position,
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                    this.settings_amount,
                ) {
                    return;
                }
                this.close_settings(window, cx);
            }))
            .child(
                div()
                    .id("settings-sheet")
                    .absolute()
                    .left(px(f32::from(card.origin.x)))
                    .top(px(f32::from(card.origin.y)))
                    .w(px(f32::from(card.size.width)))
                    .h(px(f32::from(card.size.height)))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(10.0))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .opacity(settings_card_opacity(amount))
                    .child(header)
                    .child(
                        div().flex_1().min_h(px(0.0)).flex().child(nav).child(
                            div().relative().flex_1().min_w(px(0.0)).child(
                                div()
                                    .id("settings-body")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&scroll)
                                    .p(px(20.0))
                                    .pr(px(12.0))
                                    .child(body),
                            ),
                        ),
                    )
                    .when(thumb_height > 0.0, |card| {
                        card.child(
                            div()
                                .absolute()
                                .right(px(4.0))
                                .top(px(SETTINGS_HEADER_HEIGHT + thumb_top))
                                .w(px(3.0))
                                .h(px(thumb_height))
                                .rounded(px(1.5))
                                .bg(rgb(TRACK)),
                        )
                    }),
            )
    }

    fn settings_body(&mut self, cx: &mut Context<Self>) -> Div {
        let section = self.settings_section;
        let content = match section {
            SettingsSection::Account => self.settings_account(cx),
            SettingsSection::Playback => self.settings_playback(cx),
            SettingsSection::Chat => self.settings_chat(cx),
            SettingsSection::Diagnostics => self.settings_diagnostics(cx),
        };
        div()
            .w_full()
            .max_w(px(SETTINGS_CONTENT_MAX))
            .flex()
            .flex_col()
            .child(settings_section_header(section))
            .child(content)
    }

    fn settings_account(&mut self, cx: &mut Context<Self>) -> Div {
        let primary_focus = self.settings_body_focus[0].clone();
        let switch_focus = self.settings_body_focus[1].clone();
        let export_focus = self.settings_body_focus[2].clone();
        let import_focus = self.settings_body_focus[3].clone();
        let reset_focus = self.settings_body_focus[4].clone();

        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(auth) = self.auth.clone() {
            let image = self.images.get(&avatar_key(&auth.avatar_url)).cloned();
            let created_at = self
                .settings
                .last_identity
                .as_ref()
                .filter(|identity| identity.login == auth.login)
                .map(|identity| identity.created_at.as_str())
                .unwrap_or_default();
            let caption = SharedString::from(account_mode_caption(
                auth.mode(),
                auth.can_follow,
                created_at,
                self.followed.len(),
            ));
            // Both actions ride the identity line, with Log out last so it
            // keeps the right edge. Switching accounts leaves the current
            // login in place until the new one lands, so the identity and the
            // follow list never blink out for a logout.
            let actions = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(settings_focusable(
                    bar_button("Switch account", false)
                        .id("settings-switch")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_settings(window, cx);
                            this.open_login(window, cx, LoginReason::SwitchAccount);
                        })),
                    &switch_focus,
                ))
                .child(settings_focusable(
                    bar_button("Log out", false)
                        .id("settings-logout")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.logout(cx);
                            this.close_settings(window, cx);
                        })),
                    &primary_focus,
                ));
            rows.push(
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(round_avatar(image, initial(&auth.display_name), 36.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::BOLD)
                                    .truncate()
                                    .child(SharedString::from(auth.display_name.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(DIM))
                                    .child(caption),
                            ),
                    )
                    .child(actions)
                    .into_any_element(),
            );
        } else if let Some(identity) = self.settings.last_identity.clone() {
            // The remembered account stays visible with a quieter name than a
            // signed-in row, and the log-in button is the action it offers.
            let image = self.images.get(&avatar_key(&identity.avatar_url)).cloned();
            let login_label = format!("Log in as {}", identity.display_name);
            rows.push(
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_none().child(round_avatar(
                        image,
                        initial(&identity.display_name),
                        36.0,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(MUTED))
                                    .truncate()
                                    .child(SharedString::from(identity.display_name.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(DIM))
                                    .child("Signed out"),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(settings_focusable(
                                bar_button(login_label, false)
                                    .id("settings-login-as")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let reason = this.signed_out_login_reason();
                                        this.close_settings(window, cx);
                                        this.open_login(window, cx, reason);
                                    })),
                                &primary_focus,
                            ))
                            .child(settings_focusable(
                                bar_button("Use another account", false)
                                    .id("settings-login-other")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.forget_identity(cx);
                                        this.close_settings(window, cx);
                                        this.open_login(window, cx, LoginReason::FirstRun);
                                    })),
                                &switch_focus,
                            )),
                    )
                    .into_any_element(),
            );
        } else {
            rows.push(
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(8.0))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(10.0))
                    .child(settings_note(
                        "Playback stays anonymous. Followed channels and chat sending need a Twitch login.",
                    ))
                    .child(settings_focusable(
                        bar_button("Log in with Twitch", false)
                            .id("settings-login")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_settings(window, cx);
                                this.open_login(window, cx, LoginReason::FirstRun);
                            })),
                        &primary_focus,
                    ))
                    .into_any_element(),
            );
        }

        rows.push(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(8.0))
                .child(login_method_choice())
                .into_any_element(),
        );

        let export_row = div()
            .w_full()
            .px(px(8.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(setting_label(
                "Move settings to another PC",
                Some(
                    "Export saves your settings as a file you can copy to another PC. Import reads one back, and keeps a backup of the file it replaces.",
                ),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(settings_focusable(
                        bar_button("Export settings", false)
                            .id("settings-export")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.export_settings(cx)
                                }),
                            ),
                        &export_focus,
                    ))
                    .child(settings_focusable(
                        bar_button("Import settings", false)
                            .id("settings-import")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.begin_import(cx)),
                            ),
                        &import_focus,
                    )),
            )
            .into_any_element();

        let reset_row = settings_focusable(
            setting_row(
                "Reset settings",
                Some(RESET_SETTINGS_LINE),
                settings_control(None, bar_button("Reset", false).id("settings-reset-button")),
            )
            .id("settings-reset-settings")
            .cursor_pointer()
            .hover(|style| style.bg(rgb(RAISED)))
            .active(|style| style.bg(rgb(HOVER)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.confirm = Some(Confirmation::ResetSettings);
                cx.notify();
            })),
            &reset_focus,
        )
        .into_any_element();

        div()
            .flex()
            .flex_col()
            .child(settings_group("TWITCH", rows))
            .child(settings_group("SETTINGS FILE", vec![export_row]))
            .child(settings_group("RESET", vec![reset_row]))
    }

    fn settings_playback(&mut self, cx: &mut Context<Self>) -> Div {
        let hardware = self.settings.hardware_decode;
        let hls_proxy = self.settings.hls_proxy;
        let resume = self.settings.resume_last_channel;
        let remember = self.settings.remember_quality;
        let vod_resume = self.settings.vod_resume;
        let flash_live = self.settings.flash_live_follows;
        let remember_focus = self.settings_body_focus[0].clone();
        let hardware_focus = self.settings_body_focus[1].clone();
        let hardware_reset_focus = self.settings_body_focus[2].clone();
        let proxy_focus = self.settings_body_focus[3].clone();
        let resume_focus = self.settings_body_focus[4].clone();
        let vod_resume_focus = self.settings_body_focus[5].clone();
        let flash_focus = self.settings_body_focus[6].clone();

        let hardware_reset = settings_reset(
            SettingReset::HardwareDecode,
            &self.settings,
            self.settings_reset_press,
            settings_slot_keyboard_focus(
                self.settings_focus,
                &settings_control_slots(
                    SettingsSection::Playback,
                    &self.settings,
                    self.account_row(),
                ),
                2,
            ),
            &hardware_reset_focus,
            cx,
        );

        let quality: AnyElement = if self.session.is_some() {
            let mut block = div()
                .w_full()
                .px(px(8.0))
                .py(px(8.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(self.quality_chip_list("settings-quality", false, cx));
            if !self
                .session
                .as_ref()
                .is_some_and(|session| session.web_session)
            {
                block = block.child(settings_note("2K (1440p) needs the Session token login."));
            }
            block.into_any_element()
        } else {
            div()
                .w_full()
                .px(px(8.0))
                .py(px(8.0))
                .child(settings_note(
                    "Start a stream to pick a rendition here. The channel bar's quality control is the quick way in.",
                ))
                .into_any_element()
        };

        let remember_row = settings_focusable(
            setting_row(
                "Remember channel quality",
                Some("Start a channel on the quality you last picked there. Off starts on Auto."),
                settings_control(None, settings_switch(remember)),
            )
            .id("settings-remember-quality")
            .cursor_pointer()
            .hover(|style| style.bg(rgb(RAISED)))
            .active(|style| style.bg(rgb(HOVER)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.set_remember_quality(!this.settings.remember_quality, cx);
            })),
            &remember_focus,
        )
        .into_any_element();

        div()
            .flex()
            .flex_col()
            .child(settings_group("QUALITY", vec![quality, remember_row]))
            .child(settings_group(
                "DECODE AND DELIVERY",
                vec![
                    settings_focusable(
                        setting_row(
                            "Hardware decode",
                            Some("Uses the graphics card to decode video. Off uses the CPU."),
                            settings_control(Some(hardware_reset), settings_switch(hardware)),
                        )
                        .id("settings-hardware-decode")
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(RAISED)))
                        .active(|style| style.bg(rgb(HOVER)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_hardware_decode(!this.settings.hardware_decode, cx);
                        })),
                        &hardware_focus,
                    )
                    .into_any_element(),
                    settings_focusable(
                        setting_row(
                            "Local proxy",
                            Some(
                                "Runs live video through a local copy, which gives a short rewind buffer and a clean switch when an ad break starts. Changing this restarts live playback.",
                            ),
                            settings_control(None, settings_switch(hls_proxy)),
                        )
                        .id("settings-hls-proxy")
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(RAISED)))
                        .active(|style| style.bg(rgb(HOVER)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.settings.hls_proxy = !this.settings.hls_proxy;
                            this.persist_settings("local proxy");
                            if this.session.is_some() && this.current_vod.is_none() {
                                this.go_live(cx);
                            }
                            cx.notify();
                        })),
                        &proxy_focus,
                    )
                    .into_any_element(),
                ],
            ))
            .child(settings_group(
                "STARTUP",
                vec![
                    settings_focusable(
                        setting_row(
                            "Reopen the last channel",
                            Some("Opens the channel you watched last when Spectate starts."),
                            settings_control(None, settings_switch(resume)),
                        )
                        .id("settings-resume-channel")
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(RAISED)))
                        .active(|style| style.bg(rgb(HOVER)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.settings.resume_last_channel = !this.settings.resume_last_channel;
                            this.persist_settings("reopen last channel");
                            cx.notify();
                        })),
                        &resume_focus,
                    )
                    .into_any_element(),
                ],
            ))
            .child(settings_group(
                "VODS",
                vec![
                    settings_focusable(
                        setting_row(
                            "Resume VODs",
                            Some("Reopening a VOD asks whether to continue from the saved position."),
                            settings_control(None, settings_switch(vod_resume)),
                        )
                        .id("settings-vod-resume")
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(RAISED)))
                        .active(|style| style.bg(rgb(HOVER)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.settings.vod_resume = !this.settings.vod_resume;
                            this.persist_settings("VOD resume");
                            cx.notify();
                        })),
                        &vod_resume_focus,
                    )
                    .into_any_element(),
                ],
            ))
            .child(settings_group(
                "NOTIFICATIONS",
                vec![
                    settings_focusable(
                        setting_row(
                            "Flash the taskbar when a followed channel goes live",
                            Some(
                                "Flashes the Spectate button while the window is in the background. It takes no focus and plays no sound.",
                            ),
                            settings_control(None, settings_switch(flash_live)),
                        )
                        .id("settings-flash-live")
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(RAISED)))
                        .active(|style| style.bg(rgb(HOVER)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.settings.flash_live_follows = !this.settings.flash_live_follows;
                            this.persist_settings("taskbar flash");
                            cx.notify();
                        })),
                        &flash_focus,
                    )
                    .into_any_element(),
                ],
            ))
    }

    fn settings_chat(&mut self, cx: &mut Context<Self>) -> Div {
        let density = ChatDensity::new(self.settings.chat_density);
        let width = self.settings.chat_width;
        let timestamps = self.settings.chat_timestamps;
        let text_focus = self.settings_body_focus[0].clone();
        let width_focus = self.settings_body_focus[1].clone();
        let timestamps_focus = self.settings_body_focus[2].clone();
        let text_reset_focus = self.settings_body_focus[3].clone();
        let width_reset_focus = self.settings_body_focus[4].clone();
        let timestamps_reset_focus = self.settings_body_focus[5].clone();

        let slots =
            settings_control_slots(SettingsSection::Chat, &self.settings, self.account_row());
        let text_reset = settings_reset(
            SettingReset::ChatText,
            &self.settings,
            self.settings_reset_press,
            settings_slot_keyboard_focus(self.settings_focus, &slots, 3),
            &text_reset_focus,
            cx,
        );
        let width_reset = settings_reset(
            SettingReset::ChatWidth,
            &self.settings,
            self.settings_reset_press,
            settings_slot_keyboard_focus(self.settings_focus, &slots, 4),
            &width_reset_focus,
            cx,
        );
        let timestamps_reset = settings_reset(
            SettingReset::ChatTimestamps,
            &self.settings,
            self.settings_reset_press,
            settings_slot_keyboard_focus(self.settings_focus, &slots, 5),
            &timestamps_reset_focus,
            cx,
        );

        div()
            .flex()
            .flex_col()
            .child(settings_group(
                "TEXT",
                vec![
                    setting_row(
                        "Chat text size",
                        Some("Sets message and emote size in the chat column."),
                        settings_control(
                            Some(text_reset),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(settings_slider_frame(
                                    "settings-chat-text-slider",
                                    settings_slider(
                                        SettingsSlider::ChatText,
                                        density.fraction(),
                                        CHAT_DENSITY_TRACK_WIDTH,
                                        cx,
                                    ),
                                    &text_focus,
                                ))
                                .child(settings_readout(format!("{:.0} px", density.scale()))),
                        ),
                    )
                    .into_any_element(),
                ],
            ))
            .child(settings_group(
                "LAYOUT",
                vec![
                    setting_row(
                        "Chat panel width",
                        Some("The width of the chat column, while the window has room for it."),
                        settings_control(
                            Some(width_reset),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(settings_slider_frame(
                                    "settings-chat-width-slider",
                                    settings_slider(
                                        SettingsSlider::ChatWidth,
                                        chat_width_fraction(width),
                                        CHAT_WIDTH_TRACK_WIDTH,
                                        cx,
                                    ),
                                    &width_focus,
                                ))
                                .child(settings_readout(format!("{width:.0} px"))),
                        ),
                    )
                    .into_any_element(),
                ],
            ))
            .child(settings_group(
                "MESSAGES",
                vec![
                    settings_focusable(
                        setting_row(
                            "Timestamps",
                            Some("Shows the send time in front of each live message."),
                            settings_control(Some(timestamps_reset), settings_switch(timestamps)),
                        )
                        .id("settings-timestamps")
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(RAISED)))
                        .active(|style| style.bg(rgb(HOVER)))
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.set_chat_timestamps(!this.settings.chat_timestamps, cx);
                            },
                        )),
                        &timestamps_focus,
                    )
                    .into_any_element(),
                ],
            ))
    }

    fn settings_diagnostics(&mut self, cx: &mut Context<Self>) -> Div {
        let log_path = crate::logging::log_path();
        let settings_path = self.settings_path.clone();
        let notice = if self.update_notice.is_empty() {
            SharedString::from("Not checked yet")
        } else {
            self.update_notice.clone()
        };
        let notice_color = if self.update_notice_error {
            ERROR
        } else {
            MUTED
        };
        let checking = self.update_checking;
        let update_focus = self.settings_body_focus[0].clone();
        let folder_focus = self.settings_body_focus[1].clone();
        let copy_focus = self.settings_body_focus[2].clone();
        let copied = self.diagnostics_notice.clone();

        let update_row = div()
            .w_full()
            .px(px(8.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(setting_label(
                        "Update",
                        Some("Asks GitHub for the newest release. Release builds also check once on launch."),
                    ))
                    .child(settings_focusable(
                        bar_button(
                            if checking {
                                "Checking..."
                            } else {
                                "Check for updates"
                            },
                            false,
                        )
                        .id("settings-check-updates")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.check_for_updates(cx)
                        })),
                        &update_focus,
                    )),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(notice_color))
                    .child(notice),
            )
            .into_any_element();

        let folder_row = div()
            .w_full()
            .px(px(8.0))
            .py(px(8.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(setting_label(
                "Open the folder",
                Some("Holds the log, the settings file, and the sealed login."),
            ))
            .child(settings_focusable(
                bar_button("Open log folder", false)
                    .id("settings-open-log")
                    .on_click(cx.listener(|_, _: &ClickEvent, _, _| {
                        let dir = spectate_store::config_dir();
                        if !win32::open_url(&dir.display().to_string()) {
                            tracing::warn!(path = %dir.display(), "could not open the config folder");
                        }
                    })),
                &folder_focus,
            ))
            .into_any_element();

        let mut copy_row = div()
            .w_full()
            .px(px(8.0))
            .py(px(10.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(setting_label(
                        "Copy diagnostics",
                        Some("Build, system, playback and the last 20 log lines, with secrets redacted."),
                    ))
                    .child(settings_focusable(
                        bar_button("Copy diagnostics", false)
                            .id("settings-copy-diagnostics")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.copy_diagnostics(cx)
                            })),
                        &copy_focus,
                    )),
            );
        if !copied.is_empty() {
            copy_row = copy_row.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(MUTED))
                    .child(copied),
            );
        }
        let copy_row = copy_row.into_any_element();

        div()
            .flex()
            .flex_col()
            .child(settings_group(
                "BUILD",
                vec![
                    setting_info_row("Version", format!("v{}", env!("CARGO_PKG_VERSION")))
                        .into_any_element(),
                    update_row,
                ],
            ))
            .child(settings_group(
                "FILES",
                vec![
                    setting_info_row("Log file", log_path.display().to_string()).into_any_element(),
                    folder_row,
                    copy_row,
                    setting_info_row(
                        "Log rotation",
                        "4 MiB, with the previous run kept as spectate.log.1".to_string(),
                    )
                    .into_any_element(),
                    setting_info_row("Settings file", settings_path.display().to_string())
                        .into_any_element(),
                ],
            ))
    }

    /// Which account row the sheet paints, from the same two conditions
    /// `settings_account` branches on. The row's actions decide the Account
    /// section's first tab stops, so the paint and the tab list read one state.
    fn account_row(&self) -> AccountRow {
        if self.auth.is_some() {
            AccountRow::SignedIn
        } else if self.settings.last_identity.is_some() {
            AccountRow::Remembered
        } else {
            AccountRow::SignedOut
        }
    }

    fn copy_diagnostics(&mut self, cx: &mut Context<Self>) {
        let report = self.diagnostics_report();
        cx.write_to_clipboard(ClipboardItem::new_string(report));
        self.diagnostics_notice = SharedString::from(
            "Copied build, system, playback and the last 20 log lines, with secrets redacted. It is safe to paste.",
        );
        cx.notify();
    }

    /// The plain text the diagnostics button copies: the build, the machine,
    /// mpv, the live playback facts, and the redacted log tail. Nothing else.
    fn diagnostics_report(&self) -> String {
        let mut lines = vec![
            "Spectate diagnostics".to_string(),
            format!(
                "Version: {} ({})",
                env!("CARGO_PKG_VERSION"),
                if cfg!(debug_assertions) {
                    "debug"
                } else {
                    "release"
                }
            ),
            format!("Windows: {}", win32::windows_version()),
            format!("CPU: {}", win32::cpu_name()),
            format!("GPU: {}", win32::gpu_name()),
            format!("Memory: {}", win32::memory_summary()),
        ];

        let path = &self.mpv_path;
        let version = mpv_version_line(path);
        lines.push(match (path.exists(), version) {
            (true, Some(version)) => format!("mpv: {version} ({})", path.display()),
            (true, None) => format!("mpv: version unavailable ({})", path.display()),
            (false, Some(version)) => format!("mpv: {version} (from PATH, {})", path.display()),
            (false, None) => format!("mpv: missing ({})", path.display()),
        });

        lines.push(format!(
            "Proxy: {}",
            if self.proxy.is_some() { "on" } else { "off" }
        ));
        lines.push(format!(
            "Channel: {}",
            self.session
                .as_ref()
                .map(|session| session.channel.as_str())
                .filter(|channel| !channel.is_empty())
                .unwrap_or("none")
        ));
        let quality = self
            .session
            .as_ref()
            .map(|session| {
                let chips = session.quality_chips();
                chips
                    .iter()
                    .find(|(id, _)| id == &session.selected)
                    .map(|(_, label)| label.clone())
                    .unwrap_or_else(|| session.selected.clone())
            })
            .unwrap_or_else(|| "none".to_string());
        lines.push(format!("Quality: {quality}"));
        lines.push(format!(
            "Window: {:.0} x {:.0}",
            f32::from(self.window_bounds.size.width),
            f32::from(self.window_bounds.size.height)
        ));

        let secrets = self.diagnostic_secrets();
        let log = std::fs::read_to_string(crate::logging::log_path()).unwrap_or_default();
        let tail = diagnostic_log_tail(&log, &secrets);
        if tail.is_empty() {
            lines.push("Log tail: unavailable".to_string());
        } else {
            lines.push(format!("Log tail (last {} lines):", tail.lines().count()));
            lines.extend(tail.lines().map(str::to_string));
        }
        lines.join("\n")
    }

    /// The values the log must never carry: both tokens and the client id.
    fn diagnostic_secrets(&self) -> Vec<String> {
        let mut secrets = Vec::new();
        if let Some(auth) = self.auth.as_ref() {
            secrets.push(auth.token.as_str().to_string());
            if let Some(refresh) = auth.refresh_token.as_ref() {
                secrets.push(refresh.as_str().to_string());
            }
        }
        if !self.settings.twitch_client_id.is_empty() {
            secrets.push(self.settings.twitch_client_id.clone());
        }
        secrets
    }

    /// The sheet's tab stops, in order: the section list, the close button,
    /// then the chosen section's controls. Tab and Shift+Tab walk this list.
    fn settings_focus_targets(&self) -> Vec<FocusHandle> {
        let mut targets: Vec<FocusHandle> = self.settings_nav_focus.to_vec();
        targets.push(self.settings_close_focus.clone());
        for slot in
            settings_control_slots(self.settings_section, &self.settings, self.account_row())
        {
            if let Some(handle) = self.settings_body_focus.get(slot) {
                targets.push(handle.clone());
            }
        }
        // The Playback quality chips are body controls with their own handles.
        // They go after the numbered slots, so the slot indexes the row rings
        // read keep their meaning.
        if self.settings_section == SettingsSection::Playback {
            targets.extend(
                self.quality_focus
                    .iter()
                    .take(self.painted_quality_chips())
                    .cloned(),
            );
        }
        targets
    }

    fn focus_settings_target(&self, window: &mut Window) {
        let targets = self.settings_focus_targets();
        if targets.is_empty() {
            return;
        }
        if let Some(handle) = targets.get(self.settings_focus.min(targets.len() - 1)) {
            handle.focus(window);
        }
    }

    fn advance_settings_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.settings_focus_targets();
        if targets.is_empty() {
            return;
        }
        let current = self.settings_focus.min(targets.len() - 1);
        self.settings_focus = if back {
            (current + targets.len() - 1) % targets.len()
        } else {
            (current + 1) % targets.len()
        };
        targets[self.settings_focus].focus(window);
        cx.notify();
    }

    /// The slider holding keyboard focus. The handles are the same two the
    /// rows track focus with, so a key moves the control whose ring is drawn.
    fn focused_settings_slider(&self, window: &Window) -> Option<SettingsSlider> {
        if self.settings_section != SettingsSection::Chat {
            return None;
        }
        if self.settings_body_focus[0].is_focused(window) {
            return Some(SettingsSlider::ChatText);
        }
        if self.settings_body_focus[1].is_focused(window) {
            return Some(SettingsSlider::ChatWidth);
        }
        None
    }

    /// Move the focused settings slider one key press. Home and End reach the
    /// ends of the range. The key is read here, not in each slider, so every
    /// slider shares the pointer path's single writer and the sheet keeps one
    /// keyboard cursor.
    fn adjust_settings_slider(
        &mut self,
        key: &str,
        large: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some((kind, action)) =
            slider_key_move(self.focused_settings_slider(window), key, large)
        else {
            return;
        };
        let fraction = slider_key_fraction(kind, &self.settings, action);
        apply_settings_slider(self, kind, fraction, cx);
    }
}

impl Render for SpectateApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Removed images are released here so the current window, which is
        // absent from `App.windows` during an update, releases its atlas tile
        // along with the helper windows.
        for image in std::mem::take(&mut self.dropped_images) {
            cx.drop_image(image, Some(&mut *window));
        }
        // A slider press can end where its widget sees nothing: the pointer
        // leaves the window, or the window stops being active, and the release
        // never arrives. End it on the first frame that sees either, and give
        // the focus back, so the held look and its ring cannot outlive the
        // button.
        if self.settings_slider_drag.is_some() {
            let pointer = window.mouse_position();
            let size = window.viewport_size();
            let over_window = pointer_over_window(
                f32::from(pointer.x),
                f32::from(pointer.y),
                f32::from(size.width),
                f32::from(size.height),
            );
            if !window.is_window_active() || !over_window {
                self.end_settings_slider_drag_off_track(window, cx);
            }
        }
        // Every panel transition advances on the painted frame clock. This is
        // the same clock GPUI's own animation elements use, so the sidebar,
        // right column, drawer, chrome, and mpv child move together.
        let chat_phase = self.chat_epoch.elapsed();
        self.images.clear_protected();
        let mut animating = false;
        if let Some((started, from)) = self.fill_anim {
            let to = if self.fill_window { 1.0 } else { 0.0 };
            let (value, done) = slide_amount(started, from, to, FILL_ANIMATION);
            self.fill_amount = value;
            if done {
                self.fill_amount = to;
                self.fill_anim = None;
            } else {
                animating = true;
            }
        }
        // The drawer and the margins the video sits above use the same frame
        // clock, so the player moves with the bar instead of a frame behind.
        if let Some((started, from)) = self.quality_anim {
            let to = if self.quality_open { 1.0 } else { 0.0 };
            let (value, done) = slide_amount(started, from, to, QUALITY_ANIMATION);
            self.quality_amount = value;
            if done {
                self.quality_amount = to;
                self.quality_anim = None;
            } else {
                animating = true;
            }
        }
        if let Some((started, from)) = self.controls_anim {
            let to = if self.controls_visible { 1.0 } else { 0.0 };
            let (value, done) = slide_amount(started, from, to, CONTROLS_ANIMATION);
            self.controls_amount = value;
            if done {
                self.controls_amount = to;
                self.controls_anim = None;
            } else {
                animating = true;
            }
        }
        // The sheet's presence: the card, its backdrop, and the native video
        // restore all follow this one value on the painted frame clock.
        if let Some((started, from)) = self.settings_anim {
            let to = if self.settings_open { 1.0 } else { 0.0 };
            let duration = if self.settings_open {
                SETTINGS_OPEN_ANIMATION
            } else {
                SETTINGS_CLOSE_ANIMATION
            };
            let (value, done) = slide_amount(started, from, to, duration);
            self.settings_amount = value;
            if done {
                self.settings_amount = to;
                self.settings_anim = None;
                // The video hides while the sheet is up. Restoring on the
                // settled close covers a close during the open animation.
                if to == 0.0 {
                    self.restore_video();
                }
            } else {
                animating = true;
            }
        }
        self.window_bounds = window.bounds();
        let window_width = f32::from(self.window_bounds.size.width);
        let window_height = f32::from(self.window_bounds.size.height);
        let chat_visible = self.chat_visible_for(window_width);
        if chat_visible != self.chat_open {
            self.chat_open = chat_visible;
            self.chat_anim = Some((Instant::now(), self.chat_amount));
        }
        if let Some((started, from)) = self.chat_anim {
            let to = if self.chat_open { 1.0 } else { 0.0 };
            let (value, done) = slide_amount(started, from, to, CHAT_ANIMATION);
            self.chat_amount = value;
            if done {
                self.chat_amount = to;
                self.chat_anim = None;
            } else {
                animating = true;
            }
        }
        if let Some((started, from)) = self.vods_anim {
            let to = if self.vods_open { 1.0 } else { 0.0 };
            let (value, done) = slide_amount(started, from, to, CHAT_ANIMATION);
            self.vods_amount = value;
            if done {
                self.vods_amount = to;
                self.vods_anim = None;
            } else {
                animating = true;
            }
        }
        if let Some((started, from, to)) = self.sidebar_anim {
            let target = self.sidebar_target_width_for(window_width);
            let (current, done) = slide_amount(started, from, to, SIDEBAR_ANIMATION);
            if (target - to).abs() > 0.5 {
                // A resize can change the target while the slide is running.
                // Start a new slide from where the sidebar is now instead of
                // jumping to the new line at the old progress.
                self.sidebar_anim = Some((Instant::now(), current, target));
                animating = true;
            } else if done {
                self.sidebar_anim = None;
            } else {
                animating = true;
            }
        }
        if animating {
            window.request_animation_frame();
        }
        // Move the mpv child in the same frame that paints these margins.
        // Moving it from an animation timer let it lead the panels by a frame,
        // which showed as a shimmer along the video edges.
        self.fit_video();
        // Animate the wrapper geometry, not the panel layouts. Laying the
        // panels out at every intermediate size makes the first transition
        // hitch and the text wobble while it runs. Keep the widths fractional
        // so the slide does not step a whole pixel at a time.
        let fill = self.fill_progress();
        let visible = 1.0 - fill;
        let shell = self.shell_layout(window_width, window_height);
        let compact = shell.compact_top_bar;
        let top_bar_height = TOP_BAR_HEIGHT * visible;
        let channel_height = self.channel_bar_height_for(window_height) * visible;
        let tag_height = self.tags_height_for(window_height) * visible;
        let sidebar_width = self.sidebar_width_for(window_width);
        let chat_width = self.chat_width_for(window_width);
        let sidebar_visible_width = sidebar_width * visible;
        let focused = self.focus_handle.is_focused(window);
        let status_color = if self.status_is_error {
            rgb(ERROR)
        } else {
            rgb(MUTED)
        };
        let channel_hint = self.channel_hint();
        let input_invalid = channel_hint.is_some();
        let chars: Vec<char> = self.channel_input.chars().collect();
        let selection = if focused {
            self.channel_selection()
        } else {
            None
        };
        let caret = self.channel_caret.min(chars.len());
        let caret_cell = || div().flex_none().w(px(1.0)).h(px(17.0)).bg(rgb(TEXT));

        let mut field = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .overflow_hidden()
            .line_height(px(17.0));
        if chars.is_empty() {
            if !focused {
                field = field.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(MUTED))
                        .child("Channel name or URL"),
                );
            } else {
                field = field.child(caret_cell());
            }
        } else {
            for (index, ch) in chars.iter().enumerate() {
                if focused && index == caret {
                    field = field.child(caret_cell());
                }
                let selected = selection.is_some_and(|(start, end)| index >= start && index < end);
                let mut cell = div()
                    .id(SharedString::from(format!("channel-char-{index}")))
                    .flex_none()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.focus_handle.focus(window);
                            this.start_channel_drag(index, event.click_count >= 2);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        if !event.dragging() {
                            if this.channel_drag.take().is_some() {
                                cx.notify();
                            }
                            return;
                        }
                        if this.extend_channel_drag(index) {
                            cx.notify();
                        }
                    }))
                    .child(SharedString::from(ch.to_string()));
                if selected {
                    cell = cell.bg(rgb(SELECTION));
                }
                field = field.child(cell);
            }
            // A drag that starts in the empty tail must still have an origin.
            // Without this cell the click only reaches the input container,
            // which used to clear the drag and leave no selection behind.
            field = field.child(
                div()
                    .id("channel-tail")
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(17.0))
                    .cursor_text()
                    .child(if focused && caret == chars.len() {
                        caret_cell()
                    } else {
                        div()
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus_handle.focus(window);
                            let end = this.channel_char_count();
                            this.start_channel_drag(end, event.click_count >= 2);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if !event.dragging() {
                            if this.channel_drag.take().is_some() {
                                cx.notify();
                            }
                            return;
                        }
                        if this.extend_channel_drag(this.channel_char_count()) {
                            cx.notify();
                        }
                    })),
            );
        }
        let channel_hint = if let Some(hint) = channel_hint {
            div()
                .flex_none()
                .max_w(px(150.0))
                .truncate()
                .text_size(px(9.0))
                .text_color(rgb(ERROR))
                .child(hint)
        } else if focused && !compact {
            div()
                .flex_none()
                .text_size(px(9.0))
                .text_color(rgb(DIM))
                .child(SharedString::from(format!(
                    "{}/{CHANNEL_MAX_LEN}",
                    chars.len()
                )))
        } else {
            div()
        };

        let saved_channel = self.settings.channel.clone();
        let channel_name = self
            .playing_channel
            .clone()
            .unwrap_or_else(|| saved_channel.clone());
        let channel_label = if channel_name.is_empty() {
            "No channel".to_string()
        } else {
            channel_name.clone()
        };
        let avatar = channel_label
            .chars()
            .next()
            .map(|c| c.to_ascii_uppercase())
            .unwrap_or('?')
            .to_string();
        let watching = self.playing_channel.is_some();
        let current_vod = self.current_vod.as_ref();
        let live = watching && !self.status_is_error && current_vod.is_none();
        let stats = self.mpv.as_ref().map(|mpv| mpv.stats()).unwrap_or_default();
        let paused = stats.paused.unwrap_or(false);

        let live_count = self.followed.iter().filter(|channel| channel.live).count();
        let account = if self.auth.is_some() {
            // The account row lives in the sidebar footer. Keeping an empty
            // slot here leaves the update and history buttons in place.
            div().id("account-empty")
        } else {
            div()
                .id("open-login")
                .track_focus(self.shell_handle(ShellControl::LoginTitle))
                .focus(focus::style)
                .on_mouse_up_out(
                    MouseButton::Left,
                    drop_press_focus(
                        self.shell_handle(ShellControl::LoginTitle).clone(),
                        self.focus_handle.clone(),
                    ),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    let reason = this.signed_out_login_reason();
                    this.open_login(window, cx, reason);
                }))
                .flex()
                .items_center()
                .h(px(34.0))
                .px(px(12.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(rgb(BORDER))
                .bg(rgb(PANEL))
                .text_size(px(12.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(MUTED))
                .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                .child("Log in")
        };

        let history_button = div()
            .id("watch-history")
            .track_focus(self.shell_handle(ShellControl::History))
            .focus(focus::style)
            .on_mouse_up_out(
                MouseButton::Left,
                drop_press_focus(
                    self.shell_handle(ShellControl::History).clone(),
                    self.focus_handle.clone(),
                ),
            )
            .flex_none()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_vod_history(cx)))
            .flex()
            .items_center()
            .h(px(34.0))
            .px(px(if compact { 8.0 } else { 11.0 }))
            .rounded(px(4.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(if self.vods_open && self.vods_history {
                SELECTED
            } else {
                PANEL
            }))
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(MUTED))
            .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
            .child("History");
        let window_maximized = self.hwnd.is_some_and(win32::is_window_maximized);
        let window_controls = if self.hwnd.is_some() {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    window_control(CaptionIcon::Minimize, false)
                        .id("window-minimize")
                        .window_control_area(WindowControlArea::Min)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(hwnd) = this.hwnd {
                                win32::minimize_window(hwnd);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
                .child(
                    window_control(
                        if window_maximized {
                            CaptionIcon::Restore
                        } else {
                            CaptionIcon::Maximize
                        },
                        false,
                    )
                    .id("window-maximize")
                    .window_control_area(WindowControlArea::Max)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(hwnd) = this.hwnd {
                            win32::toggle_maximize(hwnd);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
                )
                .child(
                    window_control(CaptionIcon::Close, true)
                        .id("window-close")
                        .window_control_area(WindowControlArea::Close)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(hwnd) = this.hwnd {
                                win32::close_window(hwnd);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
        } else {
            div()
        };

        let update_compact = compact || window_width < 1000.0;
        let update_pill = match &self.update {
            UpdateState::Available(info) => Some((
                if update_compact {
                    "Update".to_string()
                } else {
                    format!("Update to {}", info.version)
                },
                false,
            )),
            UpdateState::Downloading(info) => Some((
                if update_compact {
                    "Updating".to_string()
                } else {
                    format!("Updating to {}", info.version)
                },
                true,
            )),
            UpdateState::Failed(info) => Some((
                if update_compact {
                    "Retry update".to_string()
                } else {
                    format!("Retry update {}", info.version)
                },
                false,
            )),
            UpdateState::Hidden => None,
        };
        let update_button = if let Some((label, busy)) = update_pill {
            let mut button = div()
                .id("update-app")
                .flex_none()
                .flex()
                .items_center()
                .h(px(34.0))
                .px(px(if compact { 8.0 } else { 12.0 }))
                .rounded(px(4.0))
                .border_1()
                .border_color(rgb(ACCENT_RING))
                .bg(rgb(PANEL))
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(if busy { DIM } else { ACCENT_ON_DARK }))
                .child(SharedString::from(label));
            if !busy {
                button = button
                    .track_focus(self.shell_handle(ShellControl::Update))
                    .focus(focus::style)
                    .on_mouse_up_out(
                        MouseButton::Left,
                        drop_press_focus(
                            self.shell_handle(ShellControl::Update).clone(),
                            self.focus_handle.clone(),
                        ),
                    )
                    .hover(|style| style.bg(rgb(ACCENT_HOVER)).text_color(rgb(TEXT)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.install_update(cx)));
            }
            Some(button)
        } else {
            None
        };

        let mut brand = div()
            .id("titlebar-logo")
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_titlebar_mouse_down))
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(brand_art(self.brand_mark.as_ref(), BRAND_MARK_HEIGHT));
        if !compact {
            brand = brand.child(brand_art(
                self.brand_wordmark.as_ref(),
                BRAND_WORDMARK_HEIGHT,
            ));
        }

        let top_bar_content = div()
            .h(px(TOP_BAR_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .gap(px(if compact { 8.0 } else { 12.0 }))
            .px(px(if compact { 10.0 } else { 16.0 }))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(brand)
            .child(
                div()
                    .id("channel-input")
                    .track_focus(&self.focus_handle)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus_handle.focus(window);
                            // The field takes the keyboard from the list, so
                            // the card the list was wearing goes with it.
                            this.follow_hover = None;
                            this.close_follow_card(cx);
                            this.channel_drag = None;
                            if event.click_count >= 2 {
                                this.select_channel_all();
                            } else {
                                this.channel_caret = this.channel_char_count();
                                this.channel_anchor = None;
                            }
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(Self::on_key_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::end_channel_drag))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_channel_drag))
                    .cursor_text()
                    .flex()
                    .flex_1()
                    .gap(px(8.0))
                    .min_w(px(if compact { 110.0 } else { 140.0 }))
                    .max_w(px(if compact { 360.0 } else { 420.0 }))
                    .items_center()
                    .h(px(34.0))
                    .px(px(11.0))
                    .text_size(px(13.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(if input_invalid {
                        rgb(ERROR)
                    } else if focused {
                        rgb(FOCUS)
                    } else {
                        rgb(EDGE)
                    })
                    .bg(rgb(BG))
                    .child(field)
                    .child(channel_hint),
            )
            .child(
                div()
                    .id("titlebar-drag")
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_titlebar_mouse_down))
                    .flex_1()
                    .h_full(),
            )
            .children(update_button)
            .child(account)
            .child(history_button)
            .child(
                div()
                    .id("watch-channel")
                    .track_focus(self.shell_handle(ShellControl::Watch))
                    .focus(focus::style)
                    .on_mouse_up_out(
                        MouseButton::Left,
                        drop_press_focus(
                            self.shell_handle(ShellControl::Watch).clone(),
                            self.focus_handle.clone(),
                        ),
                    )
                    .flex_none()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.commit(window, cx);
                    }))
                    .flex()
                    .items_center()
                    .h(px(CHANNEL_FIELD_HEIGHT))
                    .px(px(if compact { 11.0 } else { 16.0 }))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::BOLD)
                    .rounded(px(4.0))
                    .bg(rgb(TEXT))
                    .text_color(rgb(INK))
                    .hover(|style| style.bg(rgb(0xffffff)))
                    .child("Watch"),
            )
            .child(window_controls);

        let top_bar = div()
            .h(px(top_bar_height))
            .min_h(px(0.0))
            .flex_none()
            .overflow_hidden()
            .child(top_bar_content);

        let collapsed = self.sidebar_layout_is_rail(window_width);
        let mut sidebar_list = if collapsed {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0))
                .py(px(4.0))
                .px(px(4.0))
        } else {
            div().flex().flex_col().gap(px(1.0)).px(px(6.0))
        };
        let mut followed_rows = None;
        if self.auth.is_some() {
            let can_follow = self.auth.as_ref().is_some_and(|auth| auth.can_follow);
            if !can_follow {
                if !collapsed {
                    sidebar_list = sidebar_list.child(
                        div()
                            .w_full()
                            .px(px(8.0))
                            .py(px(10.0))
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(TEXT))
                                    .child("Followed channels need the full login"),
                            )
                            .child(div().text_size(px(10.0)).text_color(rgb(MUTED)).child(
                                "This login cannot read your follows, so the list stays empty. \
                                 Use a pairing code to grant access.",
                            ))
                            .child(
                                div()
                                    .id("follow-gate-login")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.open_login(window, cx, LoginReason::FirstRun)
                                    }))
                                    .h(px(26.0))
                                    .px(px(10.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(RAISED))
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT))
                                    .hover(|style| style.bg(rgb(HOVER)))
                                    .child("Use a pairing code"),
                            ),
                    );
                }
            } else if self.followed.is_empty() {
                if !collapsed {
                    sidebar_list = sidebar_list.child(
                        div()
                            .px(px(8.0))
                            .py(px(10.0))
                            .text_size(px(11.0))
                            .text_color(rgb(MUTED))
                            .child(if self.followed_loading {
                                "Loading followed channels..."
                            } else {
                                "No followed channels yet. Follow some on Twitch to see them here."
                            }),
                    );
                }
            } else {
                let rows = uniform_list(
                    "followed-list",
                    self.followed.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        let cursor = this.follow_cursor.clone();
                        let keyboard = this.follow_focus.is_focused(window);
                        range
                            .map(|index| {
                                let channel = &this.followed[index];
                                let active =
                                    this.playing_channel.as_deref() == Some(channel.login.as_str());
                                let focused =
                                    keyboard && cursor.as_deref() == Some(channel.login.as_str());
                                let image =
                                    this.images.get(&avatar_key(&channel.avatar_url)).cloned();
                                let favorite = this
                                    .settings
                                    .favorite_channels
                                    .contains(&spectate_store::channel_key(&channel.login));
                                follow_row(channel, active, favorite, focused, image, collapsed, cx)
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(self.follow_scroll.clone())
                .flex_1()
                .min_h(px(0.0))
                .px(px(if collapsed { 4.0 } else { 6.0 }));
                // The list is the keyboard surface: Tab hands it focus, and
                // its own handler owns the arrows from then on.
                let keys = div()
                    .id("followed-keys")
                    .track_focus(&self.follow_focus)
                    .on_key_down(cx.listener(Self::on_follow_key))
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .child(rows);
                followed_rows = Some(keys);
            }
            if !collapsed
                && can_follow
                && let Some(error) = self.followed_error.as_ref()
            {
                sidebar_list = sidebar_list.child(
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(px(9.0))
                        .text_color(rgb(ERROR))
                        .child(error.clone()),
                );
            }
        } else if saved_channel.is_empty() {
            sidebar_list = sidebar_list.child(
                div()
                    .id("saved-channel-empty")
                    .px(px(8.0))
                    .py(px(10.0))
                    .rounded(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(rgb(MUTED))
                            .child("No saved channel"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(DIM))
                            .child("Search above to start."),
                    ),
            );
        } else {
            sidebar_list = sidebar_list.child(
                div()
                    .id("saved-channel")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        let saved = this.settings.channel.clone();
                        this.set_channel_input(saved);
                        this.commit(window, cx);
                    }))
                    .px(px(8.0))
                    .py(px(8.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .bg(rgb(RAISED))
                    .hover(|style| style.bg(rgb(HOVER)))
                    .child(
                        div()
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded(px(16.0))
                            .bg(rgb(RAISED))
                            .text_color(rgb(MUTED))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .child(avatar),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .truncate()
                                    .child(saved_channel.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(if live { MUTED } else { DIM }))
                                    .child(if live {
                                        "Watching now"
                                    } else {
                                        "Saved channel"
                                    }),
                            ),
                    ),
            );
        }

        if self.auth.is_none()
            && let Some(error) = self.followed_error.as_ref()
        {
            sidebar_list = sidebar_list.child(
                div()
                    .px(px(8.0))
                    .py(px(4.0))
                    .text_size(px(9.0))
                    .text_color(rgb(ERROR))
                    .child(error.clone()),
            );
        }

        let sidebar_body = if let Some(rows) = followed_rows {
            div()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(rows)
                .child(sidebar_list)
        } else {
            div()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .child(sidebar_list)
        };

        let sidebar_footer = if let Some(auth) = self.auth.as_ref() {
            let image = self.images.get(&avatar_key(&auth.avatar_url)).cloned();
            if collapsed {
                // The rail has room for one control. The avatar is the account
                // button: it opens the settings sheet, where Log out lives now.
                div()
                    .p(px(8.0))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("account-settings")
                            .track_focus(self.shell_handle(ShellControl::Account))
                            .focus(focus::style)
                            .on_mouse_up_out(
                                MouseButton::Left,
                                drop_press_focus(
                                    self.shell_handle(ShellControl::Account).clone(),
                                    self.focus_handle.clone(),
                                ),
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_settings(SettingsSection::Account, window, cx)
                            }))
                            .child(round_avatar(image, initial(&auth.display_name), 30.0)),
                    )
            } else {
                div()
                    .p(px(10.0))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .id("account-settings")
                            .track_focus(self.shell_handle(ShellControl::Account))
                            .focus(focus::style)
                            .on_mouse_up_out(
                                MouseButton::Left,
                                drop_press_focus(
                                    self.shell_handle(ShellControl::Account).clone(),
                                    self.focus_handle.clone(),
                                ),
                            )
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .rounded(px(4.0))
                            .px(px(4.0))
                            .py(px(4.0))
                            .hover(|style| style.bg(rgb(RAISED)))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_settings(SettingsSection::Account, window, cx)
                            }))
                            .child(round_avatar(image, initial(&auth.display_name), 24.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .truncate()
                                            .child(SharedString::from(auth.display_name.clone())),
                                    )
                                    .child(div().text_size(px(9.0)).text_color(rgb(DIM)).child(
                                        SharedString::from(format!(
                                            "{} · Settings",
                                            account_mode_status(auth.mode(), auth.can_follow)
                                        )),
                                    )),
                            ),
                    )
            }
        } else {
            div()
                .p(px(10.0))
                .border_t_1()
                .border_color(rgb(BORDER))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .id("login-side")
                        .track_focus(self.shell_handle(ShellControl::LoginSide))
                        .focus(focus::style)
                        .on_mouse_up_out(
                            MouseButton::Left,
                            drop_press_focus(
                                self.shell_handle(ShellControl::LoginSide).clone(),
                                self.focus_handle.clone(),
                            ),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            let reason = this.signed_out_login_reason();
                            this.open_login(window, cx, reason)
                        }))
                        .h(px(30.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .bg(rgb(TEXT))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(INK))
                        .hover(|style| style.bg(rgb(0xffffff)))
                        .child("Log in with Twitch"),
                )
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(rgb(DIM))
                        .child("Log in with Twitch to see your followed channels."),
                )
                .child(
                    div()
                        .id("settings-open")
                        .track_focus(self.shell_handle(ShellControl::SettingsLink))
                        .focus(focus::style)
                        .on_mouse_up_out(
                            MouseButton::Left,
                            drop_press_focus(
                                self.shell_handle(ShellControl::SettingsLink).clone(),
                                self.focus_handle.clone(),
                            ),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_settings(SettingsSection::Account, window, cx)
                        }))
                        .text_size(px(9.0))
                        .text_color(rgb(MUTED))
                        .hover(|style| style.text_color(rgb(TEXT)))
                        .child("Settings"),
                )
        };

        // The version line is also the manual update check. A launch check
        // that failed, or a build older than a release, otherwise has no way
        // to retry short of restarting. It stays under the account button so
        // the update state is visible without opening the sheet.
        let update_hint = if self.update_notice.is_empty() {
            SharedString::from("Check for updates")
        } else {
            self.update_notice.clone()
        };
        let check_updates = div()
            .id("check-updates")
            .track_focus(self.shell_handle(ShellControl::CheckUpdates))
            .focus(focus::style)
            .on_mouse_up_out(
                MouseButton::Left,
                drop_press_focus(
                    self.shell_handle(ShellControl::CheckUpdates).clone(),
                    self.focus_handle.clone(),
                ),
            )
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .pb(px(10.0))
            .min_h(px(24.0))
            .text_size(px(9.0))
            .text_color(rgb(if self.update_notice_error { ERROR } else { DIM }))
            .hover(|style| style.text_color(rgb(TEXT)))
            .child(SharedString::from(format!(
                "v{}",
                env!("CARGO_PKG_VERSION")
            )))
            .child(div().text_color(rgb(DIM)).child("·"))
            .child(update_hint)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check_for_updates(cx)));

        let sidebar_toggle = div()
            .id("sidebar-toggle")
            .track_focus(self.shell_handle(ShellControl::SidebarToggle))
            .focus(focus::style)
            .on_mouse_up_out(
                MouseButton::Left,
                drop_press_focus(
                    self.shell_handle(ShellControl::SidebarToggle).clone(),
                    self.focus_handle.clone(),
                ),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_sidebar(cx)))
            .flex_none()
            .w(px(22.0))
            .h(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(MUTED))
            .hover(|style| style.bg(rgb(RAISED)).text_color(rgb(TEXT)))
            .child(if collapsed {
                icon_svg(icons::SIDEBAR_EXPAND, MUTED, 15.0)
            } else {
                icon_svg(icons::SIDEBAR_COLLAPSE, MUTED, 15.0)
            });

        let sidebar_header = if collapsed {
            div()
                .p(px(6.0))
                .flex()
                .justify_center()
                .child(sidebar_toggle)
        } else {
            let mut header =
                div()
                    .px(px(12.0))
                    .py(px(12.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(9.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(MUTED))
                            .child("FOLLOWED CHANNELS"),
                    )
                    .child(div().text_size(px(9.0)).text_color(rgb(DIM)).child(
                        SharedString::from(if live_count > 0 {
                            format!("{live_count} live")
                        } else {
                            String::new()
                        }),
                    ));
            if self.auth.is_some() {
                header = header.child(sidebar_toggle);
            }
            header
        };

        let sidebar_content_width = if collapsed {
            SIDEBAR_COLLAPSED_WIDTH
        } else {
            SIDEBAR_WIDTH
        };
        let mut sidebar_content = div()
            .w(px(sidebar_content_width))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(sidebar_header)
            .child(sidebar_body)
            .child(sidebar_footer);
        if !collapsed {
            sidebar_content = sidebar_content.child(check_updates);
        }

        let sidebar = div()
            .w(px(sidebar_visible_width))
            .min_w(px(0.0))
            .flex_none()
            .overflow_hidden()
            .child(sidebar_content);

        let placeholder_title = if !watching {
            "Nothing playing".to_string()
        } else if paused {
            format!("{channel_label} is paused")
        } else {
            channel_label.clone()
        };
        let placeholder_sub = if !watching {
            if saved_channel.is_empty() {
                "Search for a Twitch channel above.".to_string()
            } else {
                format!("Press Watch to start {saved_channel}.")
            }
        } else if paused {
            "Press Play below to resume.".to_string()
        } else if self.video_ready {
            "Playing.".to_string()
        } else {
            "Starting playback...".to_string()
        };

        let video_surface = div()
            .id("video-surface")
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .bg(rgb(0x000000))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.screen_focus.focus(window);
                this.toggle_pause(cx);
            }))
            .child(
                div()
                    .text_size(px(20.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(TEXT))
                    .child(placeholder_title),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(MUTED))
                    .child(placeholder_sub),
            );
        let video_area = div()
            .id("video-area")
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .bg(rgb(0x000000))
            .child(video_surface);

        let in_break = self
            .session
            .as_ref()
            .is_some_and(|session| session.in_break);

        let quality_chips = self.session.as_ref().map(PlaybackSession::quality_chips);
        let selected_quality = self
            .session
            .as_ref()
            .map(|session| session.selected.clone())
            .unwrap_or_default();
        let selected_quality_label = quality_chips.as_ref().and_then(|chips| {
            chips
                .iter()
                .find(|(id, _)| id == &selected_quality)
                .map(|(_, label)| label.clone())
        });
        let quality_label = selected_quality_label
            .clone()
            .unwrap_or_else(|| "Quality".to_string());
        let drawer_open = self.session.is_some() && self.quality_amount > 0.001;
        let web_session = self
            .session
            .as_ref()
            .is_some_and(|session| session.web_session);
        let drawer_height = self.quality_drawer_height();

        // The day buttons share this row with the quality and VODs actions, so
        // all of them keep one height and one baseline.
        let channel_compact = channel_bar_is_compact(self.video_pane_width(window));
        let mut channel_actions = div().flex_none().flex().items_center().gap(px(6.0));
        let (older_vod, newer_vod) = self.vod_neighbors();
        if let Some(older) = older_vod {
            channel_actions =
                channel_actions.child(
                    bar_button(
                        if channel_compact {
                            "Previous"
                        } else {
                            "Previous VOD"
                        },
                        false,
                    )
                    .id("vod-previous")
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.play_vod(older.clone(), cx),
                    )),
                );
        }
        if let Some(newer) = newer_vod {
            channel_actions = channel_actions.child(
                bar_button(if channel_compact { "Next" } else { "Next VOD" }, false)
                    .id("vod-next")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.play_vod(newer.clone(), cx)
                    })),
            );
        }
        if self.session.is_some() {
            channel_actions = channel_actions.child(
                bar_button(SharedString::from(quality_label), self.quality_open)
                    .id("toggle-quality")
                    .track_focus(&self.quality_toggle_focus)
                    .focus(focus::style)
                    // Opening goes through the opener, not the animation setter:
                    // it sets the cursor, gives the keyboard to the playing
                    // rendition, and closing hands the keyboard back here. The
                    // setter alone left the keyboard on this button, so Down fell
                    // through to the shell instead of moving the drawer cursor.
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_quality_drawer(window, cx);
                        this.stats_open = false;
                        // The press moves the focus to this button after the
                        // handler runs, so the drawer's cursor takes it back on
                        // the next frame and the ring is on screen at once.
                        if this.quality_open
                            && let Some(handle) =
                                this.quality_focus.get(this.quality_cursor).cloned()
                        {
                            window.on_next_frame(move |window, _| handle.focus(window));
                        }
                    })),
            );
        }
        channel_actions = channel_actions.child(
            bar_button("VODs", self.vods_open)
                .id("toggle-vods")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_vods(cx))),
        );
        if !self.vods_open && (self.current_vod.is_none() || self.settings.vod_chat) {
            channel_actions = channel_actions.child(
                bar_button(
                    channel_chat_label(channel_compact, chat_visible),
                    chat_visible,
                )
                .id("toggle-chat")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_chat(cx))),
            );
        }

        let profile = self.channel_profile.as_ref();
        let display_name = profile
            .map(|profile| profile.display_name.clone())
            .or_else(|| {
                self.stream_info
                    .as_ref()
                    .and_then(|info| info.display_name.clone())
            })
            .unwrap_or_else(|| channel_label.clone());
        let avatar_initial = initial(&display_name);
        let channel_avatar = profile
            .map(|profile| profile.avatar_url.clone())
            .unwrap_or_default();
        let channel_image = self.images.get(&avatar_key(&channel_avatar)).cloned();
        let partner = profile.is_some_and(ChannelProfile::is_partner);
        let joined = profile.and_then(|profile| short_date(&profile.created_at));
        let channel_title = current_vod
            .map(|vod| vod.title.clone())
            .or_else(|| {
                self.stream_info
                    .as_ref()
                    .and_then(|info| info.title.clone())
            })
            .filter(|title| !title.trim().is_empty());
        let channel_game = current_vod
            .and_then(|vod| vod.game.clone())
            .or_else(|| self.stream_info.as_ref().and_then(|info| info.game.clone()))
            .filter(|game| !game.trim().is_empty());
        let tags: Vec<String> = profile
            .map(|profile| profile.tags.clone())
            .unwrap_or_default();
        let viewer_count = if let Some(vod) = current_vod {
            Some(format_duration(vod.length_seconds))
        } else {
            self.stream_info
                .as_ref()
                .and_then(|info| info.viewers)
                .map(format_viewers)
        };
        let viewer_caption = if current_vod.is_some() {
            "VOD"
        } else {
            "viewers"
        };

        let viewer_block = viewer_count.filter(|_| !channel_compact).map(|count| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::BOLD)
                        .child(SharedString::from(count)),
                )
                .child(
                    div()
                        .text_size(px(9.5))
                        .text_color(rgb(MUTED))
                        .child(viewer_caption),
                )
        });
        // The uptime sits beside the count, so a viewer can tell a channel
        // ten minutes in from one six hours in.
        let uptime_block = if current_vod.is_none() {
            self.stream_uptime_label().map(|uptime| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .child(SharedString::from(uptime)),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(MUTED))
                            .child("uptime"),
                    )
            })
        } else {
            None
        };

        let mut identity = div()
            .flex_1()
            .min_w(px(CHANNEL_BAR_IDENTITY_MIN_WIDTH))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(4.0));
        identity = identity.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_shrink()
                        .truncate()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::BOLD)
                        .child(SharedString::from(display_name)),
                )
                .child(if partner {
                    outline_pill("PARTNER")
                } else {
                    div()
                })
                .child(if live { pill("LIVE", LIVE) } else { div() })
                .child(if in_break {
                    outline_pill("AD BREAK")
                } else {
                    div()
                }),
        );
        // The title slot holds the stream title only. Keep it on one line and
        // let the identity column clip its tail: a truncate container here was
        // collapsing to just its ellipsis. The ellipsis makes the cut read as
        // deliberate, and the tooltip is where the rest of the title is read.
        // With no title the slot stays empty, because the channel name is the
        // heading above it and playback state has its own line below.
        if let Some(title) = channel_title {
            identity = identity.child(
                div()
                    .id("channel-title")
                    .w_full()
                    .flex_none()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT))
                    .tooltip({
                        let title = title.clone();
                        move |_, cx| {
                            cx.new(|_| TitleTooltip {
                                text: SharedString::from(title.clone()),
                            })
                            .into()
                        }
                    })
                    .child(SharedString::from(title)),
            );
        }
        if channel_game.is_some() || joined.is_some() {
            let mut meta = div().flex().items_center().gap(px(6.0));
            if let Some(game) = channel_game.as_ref() {
                meta = meta.child(
                    div()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(rgb(MUTED))
                        .child(SharedString::from(game.clone())),
                );
                if joined.is_some() {
                    meta = meta.child(div().text_size(px(10.0)).text_color(rgb(DIM)).child("·"));
                }
            }
            if let Some(joined) = joined.as_ref() {
                meta = meta.child(
                    div()
                        .flex_none()
                        .text_size(px(10.0))
                        .text_color(rgb(DIM))
                        .child(SharedString::from(format!("Joined {joined}"))),
                );
            }
            identity = identity.child(meta);
        }
        let failure = self.failure.as_ref();
        let status_line = match failure {
            Some(notice) => SharedString::from(notice.display()),
            None => self.status.clone(),
        };
        if !status_line.is_empty() {
            let mut status_row = div().flex().items_center().gap(px(8.0)).child(
                div()
                    .min_w(px(0.0))
                    .flex_1()
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(status_color)
                    .child(status_line),
            );
            if let Some(action) = failure.and_then(failure::Notice::action) {
                let retrying = self.recovering;
                let mut button = bar_button(
                    if retrying {
                        SharedString::from("Trying...")
                    } else {
                        SharedString::from(action.label())
                    },
                    false,
                )
                .id("failure-action");
                if !retrying {
                    button =
                        button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.run_failure_action(action, window, cx)
                        }));
                }
                status_row = status_row.child(button);
            }
            identity = identity.child(status_row);
        }

        let quality_drawer = if drawer_open {
            let chips = div()
                .w_full()
                .h(px(QUALITY_DRAWER_HEIGHT))
                .flex_none()
                .flex()
                .items_center()
                .px(px(18.0))
                .py(px(8.0))
                .overflow_hidden()
                .child(self.quality_chip_list("quality", true, cx));
            let mut drawer = div()
                .w_full()
                .h(px(drawer_height))
                .overflow_hidden()
                .opacity(self.quality_amount.clamp(0.0, 1.0))
                .flex()
                .flex_col()
                .bg(rgb(BG))
                .border_t_1()
                .border_color(rgb(BORDER))
                .child(chips);
            if !web_session {
                drawer = drawer.child(
                    div()
                        .w_full()
                        .h(px(QUALITY_HINT_HEIGHT))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(18.0))
                        .pb(px(6.0))
                        .text_size(px(9.5))
                        .text_color(rgb(MUTED))
                        .child("2K (1440p) needs the Session token login."),
                );
            }
            drawer
        } else {
            div()
        };

        let live_stats = [viewer_block, uptime_block]
            .into_iter()
            .flatten()
            .collect::<Vec<Div>>();
        let mut channel_side = div().flex_none().flex().flex_col().items_end().gap(px(8.0));
        if !live_stats.is_empty() {
            channel_side =
                channel_side.child(div().flex().items_end().gap(px(14.0)).children(live_stats));
        }
        channel_side = channel_side.child(channel_actions);

        let channel_bar_content = div()
            .w_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .h(px(shell.channel_bar_height))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .px(px(18.0))
                    .child(round_avatar(channel_image, avatar_initial, 46.0))
                    .child(identity)
                    .child(channel_side),
            )
            .child(quality_drawer);

        let channel_bar = div()
            .h(px(channel_height))
            .min_h(px(0.0))
            .flex_none()
            .overflow_hidden()
            .child(channel_bar_content);

        let mut tag_content = div()
            .h(px(tag_height))
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(16.0))
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(BORDER));
        if tag_height > 0.0 {
            for tag in tags.iter().take(8) {
                tag_content = tag_content.child(tag_pill(tag.clone()));
            }
        }

        let tag_row = div()
            .h(px(tag_height))
            .min_h(px(0.0))
            .flex_none()
            .overflow_hidden()
            .child(tag_content);

        let mut chat_header = div()
            .h(px(40.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_between()
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w(px(0.0))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .child("Chat"),
                    )
                    .child(
                        div()
                            .max_w(px(70.0))
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(9.0))
                            .text_color(rgb(MUTED))
                            .child(self.chat_status.clone()),
                    )
                    .child(if let Some(user) = self.chat_highlight.user() {
                        div().min_w(px(0.0)).child(
                            div()
                                .id("chat-highlight-clear")
                                .cursor_pointer()
                                .max_w(px(64.0))
                                .min_w(px(0.0))
                                .truncate()
                                .px(px(5.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(rgb(SELECTED))
                                .text_size(px(9.0))
                                .text_color(rgb(TEXT))
                                .hover(|style| style.bg(rgb(HOVER)))
                                .child(SharedString::from(format!("Highlight @{user}  ×")))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.clear_chat_highlight(cx)
                                })),
                        )
                    } else {
                        div()
                    }),
            );

        let stats_button = div()
            .id("stats-toggle")
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_stats(cx)))
            .flex()
            .items_center()
            .justify_center()
            .min_w(px(28.0))
            .min_h(px(28.0))
            .child(
                div()
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    // Only the open panel looks pressed. At rest this reads as a
                    // plain label, and hover is the only other fill.
                    .bg(if self.stats_open {
                        rgb(SELECTED)
                    } else {
                        rgb(PANEL)
                    })
                    .when(!self.stats_open, |button| {
                        button.hover(|style| style.bg(rgb(HOVER)))
                    })
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT))
                    .child("Stats"),
            );

        chat_header = chat_header.child(stats_button);

        // The panel is read-only now: its switches moved to the settings sheet.
        let stats_panel = {
            let resolution = decoded_resolution(&stats).unwrap_or_else(|| "-".to_string());
            let fps = stats
                .fps
                .map(|fps| format!("{fps:.2} fps"))
                .unwrap_or_else(|| "-".to_string());
            let codec = stats.video_codec.clone().unwrap_or_else(|| "-".to_string());
            let audio = stats.audio_codec.clone().unwrap_or_else(|| "-".to_string());
            let bitrate = stats
                .video_bitrate_kbps
                .map(|kbps| format!("{kbps:.0} kbps"))
                .unwrap_or_else(|| "-".to_string());
            let buffer = stats
                .cache_duration
                .map(|seconds| format!("{seconds:.1} s"))
                .unwrap_or_else(|| "-".to_string());
            let dropped =
                stats.dropped_frames.unwrap_or(0) + stats.decoder_dropped_frames.unwrap_or(0);
            let hwdec = stats
                .hwdec
                .clone()
                .filter(|value| value != "no")
                .unwrap_or_else(|| "software".to_string());
            let speed = stats
                .speed
                .map(|speed| format!("{speed:.2}x"))
                .unwrap_or_else(|| "1.00x".to_string());
            let quality = selected_quality_label.unwrap_or_else(|| "-".to_string());

            let mut stats_panel = div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .px(px(10.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(rgb(BORDER))
                .text_size(px(10.0))
                .child(stat_row("Resolution", resolution))
                .child(stat_row("FPS", fps))
                .child(stat_row("Quality", quality))
                .child(stat_row("Video", codec))
                .child(stat_row("Audio", audio))
                .child(stat_row("Bitrate", bitrate))
                .child(stat_row("Buffer", buffer))
                .child(stat_row("Dropped", dropped.to_string()));
            if let Some(note) = self.adaptive_note.clone() {
                stats_panel = stats_panel.child(stat_row("Adaptive", note.to_string()));
            }
            let mut stats_panel = stats_panel
                .child(stat_row("Decode", hwdec))
                .child(stat_row("Speed", speed))
                .child(
                    div()
                        .pt(px(5.0))
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .text_size(px(9.0))
                        .text_color(rgb(MUTED))
                        .child("Proxy"),
                );
            for (label, value) in proxy_stats_rows(self.proxy.as_ref().map(|proxy| proxy.metrics()))
            {
                stats_panel = stats_panel.child(stat_row(label, value));
            }
            stats_panel
        };

        let chat_list: AnyElement = if self.chat_rows.is_empty() {
            div()
                .id("chat-empty")
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .px(px(20.0))
                .child(div().text_size(px(12.0)).text_color(rgb(MUTED)).child(
                    if self.chat.is_some() {
                        "Waiting for chat messages..."
                    } else if self.vod_replay.is_some() {
                        "Waiting for replay chat..."
                    } else {
                        "Chat is not connected. Open a live channel to join."
                    },
                ))
                .child(div().text_size(px(10.0)).text_color(rgb(DIM)).child(
                    if self.current_vod.is_some() {
                        "Read-only replay chat."
                    } else if self.auth.as_ref().is_some_and(|auth| auth.can_chat) {
                        "Signed in. Send a message below."
                    } else {
                        "Read-only anonymous chat."
                    },
                ))
                .into_any_element()
        } else {
            list(
                self.chat_list.clone(),
                cx.processor(move |this, index: usize, _, cx| {
                    this.render_chat_row(index, chat_width, chat_phase, cx)
                }),
            )
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .into_any_element()
        };

        let composer = if self.current_vod.is_some() {
            chat_composer_note("Chat replay is read-only.")
        } else if self.chat.is_none() {
            chat_composer_note("Chat is not connected. Open a live channel to chat.")
        } else if self.auth.as_ref().is_some_and(|auth| auth.can_chat) {
            let mut input = div()
                .id("chat-composer")
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .flex()
                .items_center()
                // The field scrolls sideways instead of cutting the message at
                // an ellipsis, so the newest text stays readable while typing.
                .overflow_x_scroll()
                .track_scroll(&self.chat_composer_scroll)
                .track_focus(&self.chat_focus)
                .focus(focus::style)
                .on_mouse_up_out(
                    MouseButton::Left,
                    drop_press_focus(self.chat_focus.clone(), self.focus_handle.clone()),
                )
                .on_key_down(cx.listener(Self::on_chat_key))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.chat_focus.focus(window);
                    cx.notify();
                }));
            if self.chat_composer.is_empty() {
                input = input.child(div().truncate().text_color(rgb(DIM)).child(
                    if self.chat_modes.emote_only {
                        "Emote-only room. Send an emote"
                    } else {
                        "Send a message"
                    },
                ));
            } else {
                input = input.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(rgb(TEXT))
                        .child(SharedString::from(self.chat_composer.text().to_string())),
                );
                input = input.child(div().w(px(1.0)).h(px(13.0)).flex_none().bg(rgb(TEXT)));
            }

            let wait = self.chat_send_wait(Instant::now());
            let send = div()
                .id("send-chat")
                .flex_none()
                .px(px(9.0))
                .py(px(6.0))
                .rounded(px(4.0))
                .child("Send");
            let send = if wait.is_some() {
                send.bg(rgb(BG)).text_color(rgb(DIM))
            } else {
                send.cursor_pointer()
                    .track_focus(self.shell_handle(ShellControl::SendChat))
                    .focus(focus::style)
                    .on_mouse_up_out(
                        MouseButton::Left,
                        drop_press_focus(
                            self.shell_handle(ShellControl::SendChat).clone(),
                            self.focus_handle.clone(),
                        ),
                    )
                    .bg(rgb(SELECTED))
                    .text_color(rgb(TEXT))
                    .hover(|style| style.bg(rgb(HOVER)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.send_chat(cx);
                    }))
            };

            let mut bar = div()
                .h(px(30.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .rounded(px(4.0))
                .bg(rgb(BG))
                .border_1()
                .border_color(rgb(EDGE))
                .text_size(px(11.0))
                .child(input);
            if let Some(wait) = wait {
                bar = bar.child(
                    div()
                        .flex_none()
                        .text_color(rgb(MUTED))
                        .child(format!("{}s", wait_seconds(wait))),
                );
            }

            div()
                .px(px(12.0))
                .pb(px(12.0))
                .pt(px(6.0))
                .child(bar.child(send))
        } else if self.auth.is_some() {
            chat_composer_note("Log out and back in to enable sending.")
        } else {
            chat_composer_note("Log in to send chat.")
        };

        let mut chat_body = div()
            .flex_1()
            .min_h(px(0.0))
            .overflow_hidden()
            .flex()
            .flex_col();
        if self.stats_open {
            chat_body = chat_body.child(stats_panel);
        }

        let mut chat_area = div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            .child(chat_list);
        if !self.chat_follow {
            let return_label = chat_return_label(self.chat_unread);
            chat_area = chat_area
                .child(
                    div()
                        .absolute()
                        .top(px(6.0))
                        .left(px(0.0))
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(4.0))
                                .bg(rgb(RAISED))
                                .border_1()
                                .border_color(rgb(BORDER))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(TEXT))
                                .child(icon_svg(icons::PAUSE, TEXT, 12.0))
                                .child("Chat paused due to scroll"),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(8.0))
                        .left(px(0.0))
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("chat-return")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(4.0))
                                .bg(rgb(RAISED))
                                .border_1()
                                .border_color(rgb(BORDER))
                                .hover(|style| style.bg(rgb(HOVER)))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(TEXT))
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.follow_chat(cx)),
                                )
                                .child(icon_svg(icons::ARROW_DOWN, TEXT, 14.0))
                                .child(SharedString::from(return_label)),
                        ),
                );
        }
        chat_body = chat_body.child(chat_area).child(composer);

        let chat = div()
            .w(px(chat_width))
            .min_h(px(0.0))
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(chat_header)
            .child(chat_body);

        let right_width = self.right_panel_width_for(window_width);
        let right_panel = if self.vods_open || self.vods_anim.is_some() {
            Some(self.render_vods(cx))
        } else if chat_visible || self.chat_amount > 0.001 {
            Some(chat)
        } else {
            None
        };
        let right_clip = if self.fullscreen_chat_column() {
            1.0
        } else {
            visible
        };
        let right_visible_width = right_width * right_clip;
        let right_panel = right_panel.map(|panel| {
            div()
                .w(px(right_visible_width))
                .min_w(px(0.0))
                .flex_none()
                .overflow_hidden()
                .child(panel.w(px(chat_width)).h_full())
        });

        let amount = self.controls_amount.clamp(0.0, 1.0);
        let chrome_height = self.fill_chrome_height();
        let content_height = (window_height - top_bar_height).max(0.0);
        let bar_height = if self.mpv.is_some() {
            PLAYER_BAR_HEIGHT
        } else {
            0.0
        };
        let bottom = self.bottom_margin(fill);
        let left = sidebar_visible_width;
        let right = right_visible_width;
        // The bar stays fully opaque while it has room to slide. Below this
        // point the window edge is cutting the bar, so fade the clipped
        // remainder instead of letting it look like it collapsed.
        let fade_from = if bar_height > 0.0 {
            (PLAYER_BAR_HEIGHT / chrome_height).clamp(0.01, 1.0)
        } else {
            1.0
        };
        let chrome_opacity = (amount / fade_from).min(1.0);
        let mut chrome = div()
            .absolute()
            .left(px(left))
            .top(px(content_height - bottom))
            .w(px((window_width - left - right).max(0.0)))
            .h(px(chrome_height))
            .flex()
            .flex_col()
            .opacity(chrome_opacity)
            .overflow_hidden();
        if self.mpv.is_some() {
            chrome = chrome.child(self.render_player_bar(window, cx));
        }

        let content = {
            let mut content = div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .flex()
                .flex_row()
                .child(sidebar)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(video_area)
                        .child(div().flex_none().h(px(chrome_height)))
                        .child(channel_bar)
                        .child(tag_row),
                );
            content = content.children(right_panel);
            content = content.child(chrome);
            content
        };

        let login_modal = self.login_open.then(|| {
            let pairing = self.login_method == LoginMethod::Pairing;
            let has_client_id = !self.settings.twitch_client_id.trim().is_empty();
            // The field is the only keyboard target while the modal is open,
            // so it always reads as focused; errors turn it red.
            let field_border = if self.login_error { ERROR } else { FOCUS };

            let pairing_tab = div()
                .id("pairing-tab")
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    // Enter on the tab group runs the card's main action, so a
                    // keyboard click must not also re-pick the tab.
                    if event.is_keyboard() {
                        return;
                    }
                    this.set_login_method(LoginMethod::Pairing, cx);
                    this.login_handle(LoginControl::Method).focus(window);
                    cx.notify();
                }))
                .h(px(30.0))
                .px(px(12.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .text_size(px(11.0))
                .child("Pairing code");
            let pairing_tab = if pairing {
                pairing_tab
                    .bg(rgb(RAISED))
                    .text_color(rgb(TEXT))
                    .track_focus(self.login_handle(LoginControl::Method))
                    .focus(focus::style)
                    .on_mouse_up_out(
                        MouseButton::Left,
                        drop_press_focus(
                            self.login_handle(LoginControl::Method).clone(),
                            self.focus_handle.clone(),
                        ),
                    )
            } else {
                pairing_tab
                    .text_color(rgb(MUTED))
                    .hover(|style| style.bg(rgb(RAISED)).text_color(rgb(TEXT)))
            };

            let token_tab = div()
                .id("token-tab")
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    if event.is_keyboard() {
                        return;
                    }
                    this.set_login_method(LoginMethod::Token, cx);
                    this.login_handle(LoginControl::Method).focus(window);
                    cx.notify();
                }))
                .h(px(30.0))
                .px(px(12.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .text_size(px(11.0))
                .child("Session token");
            let token_tab = if pairing {
                token_tab
                    .text_color(rgb(MUTED))
                    .hover(|style| style.bg(rgb(RAISED)).text_color(rgb(TEXT)))
            } else {
                token_tab
                    .bg(rgb(RAISED))
                    .text_color(rgb(TEXT))
                    .track_focus(self.login_handle(LoginControl::Method))
                    .focus(focus::style)
                    .on_mouse_up_out(
                        MouseButton::Left,
                        drop_press_focus(
                            self.login_handle(LoginControl::Method).clone(),
                            self.focus_handle.clone(),
                        ),
                    )
            };

            // Each branch builds in its own closure so the debug build does
            // not reserve one frame for every temporary in the modal. One
            // frame overflowed the main thread stack.
            #[expect(
                clippy::redundant_closure_call,
                reason = "each modal branch needs its own stack frame"
            )]
            let body = if !pairing {
                (|| {
                let count = self.token_input.chars().count();
                let masked = "\u{2022}".repeat(count.min(48));

                let mut login_button = div()
                    .id("submit-login")
                    .track_focus(self.login_handle(LoginControl::LogIn))
                    .focus(focus::style)
                    .on_mouse_up_out(
                        MouseButton::Left,
                        drop_press_focus(
                            self.login_handle(LoginControl::LogIn).clone(),
                            self.focus_handle.clone(),
                        ),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.submit_login(window, cx)
                    }))
                    .h(px(34.0))
                    .px(px(18.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::BOLD)
                    .child(if self.login_busy { "Checking..." } else { "Log in" });
                login_button = if self.login_busy {
                    login_button.bg(rgb(RAISED)).text_color(rgb(MUTED))
                } else {
                    login_button
                        .bg(rgb(TEXT))
                        .text_color(rgb(INK))
                        .hover(|style| style.bg(rgb(0xffffff)))
                };

                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT))
                            .child("1. Open twitch.tv and sign in.")
                            .child("2. Press F12, open Application, then Cookies for https://www.twitch.tv.")
                            .child("3. Copy the auth-token value and paste it below."),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("open-twitch")
                                    .track_focus(self.login_handle(LoginControl::OpenTwitch))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::OpenTwitch).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if !win32::open_url("https://www.twitch.tv") {
                                            this.login_error = true;
                                            this.login_status = SharedString::from(
                                                "Could not open the browser. Open twitch.tv yourself and paste the token.",
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .h(px(30.0))
                                    .px(px(10.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(RAISED))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                                    .child("Open twitch.tv"),
                            )
                            .child(
                                div()
                                    .id("paste-login")
                                    .track_focus(self.login_handle(LoginControl::Paste))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::Paste).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.paste_login(cx)
                                    }))
                                    .h(px(30.0))
                                    .px(px(10.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(RAISED))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                                    .child("Paste from clipboard"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .p(px(10.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(RAISED))
                                    .border_1()
                                    .border_color(rgb(EDGE))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(TEXT))
                                            .child(login_warning::FIELD_HEADLINE),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .text_size(px(10.0))
                                            .text_color(rgb(MUTED))
                                            .children(login_warning::FIELD_LINES),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(rgb(DIM))
                                            .child(login_warning::FIELD_FOOTNOTE),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(rgb(DIM))
                                    .child("AUTH TOKEN"),
                            )
                            .child(
                                div()
                                    .id("login-token-field")
                                    .track_focus(&self.token_focus)
                                    .focus(focus::style)
                                    .h(px(38.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .px(px(10.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(BG))
                                    .border_1()
                                    .border_color(rgb(field_border))
                                    .text_size(px(12.0))
                                    .child(if count == 0 {
                                        div()
                                            .text_color(rgb(DIM))
                                            .child("Paste with Ctrl+V, or type the token")
                                    } else {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.0))
                                            .text_color(rgb(TEXT))
                                            .child(SharedString::from(masked))
                                            .child(
                                                div()
                                                    .w(px(1.0))
                                                    .h(px(16.0))
                                                    .bg(rgb(if self.login_error { ERROR } else { FOCUS })),
                                            )
                                    })
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .text_color(rgb(DIM))
                                            .child(SharedString::from(format!(
                                                "{count} / {TOKEN_MAX_LEN}"
                                            ))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(login_button)
                            .child(
                                div()
                                    .id("use-pairing")
                                    .track_focus(self.login_handle(LoginControl::UsePairing))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::UsePairing).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.set_login_method(LoginMethod::Pairing, cx);
                                        this.login_handle(LoginControl::Method).focus(window);
                                        cx.notify();
                                    }))
                                    .h(px(34.0))
                                    .px(px(8.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.text_color(rgb(TEXT)))
                                    .child("Use a pairing code instead"),
                            ),
                    )
                })()
            } else if !has_client_id {
                (|| {
                let client_id_count = self.client_id_input.chars().count();

                let save_button = div()
                    .id("save-client-id")
                    .track_focus(self.login_handle(LoginControl::SaveClientId))
                    .focus(focus::style)
                    .on_mouse_up_out(
                        MouseButton::Left,
                        drop_press_focus(
                            self.login_handle(LoginControl::SaveClientId).clone(),
                            self.focus_handle.clone(),
                        ),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.save_client_id(cx)
                    }))
                    .h(px(34.0))
                    .px(px(16.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::BOLD)
                    .bg(rgb(TEXT))
                    .text_color(rgb(INK))
                    .hover(|style| style.bg(rgb(0xffffff)))
                    .child("Save and get code");

                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(MUTED))
                            .child("One-time setup. Twitch needs an app id to show a pairing code. The id is public and the app never sees your password."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT))
                            .child("1. Open the Twitch app console and create an app.")
                            .child("2. Pick Public as the client type, Application Integration as the category, and http://localhost as the redirect URL.")
                            .child("3. Paste its Client ID below."),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("open-app-console")
                                    .track_focus(self.login_handle(LoginControl::OpenAppConsole))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::OpenAppConsole).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if !win32::open_url("https://dev.twitch.tv/console/apps") {
                                            this.login_error = true;
                                            this.login_status = SharedString::from(
                                                "Could not open the browser. Open dev.twitch.tv/console/apps yourself.",
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .h(px(30.0))
                                    .px(px(10.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(RAISED))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                                    .child("Open app console"),
                            )
                            .child(
                                div()
                                    .id("paste-client-id")
                                    .track_focus(self.login_handle(LoginControl::Paste))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::Paste).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.paste_login(cx)
                                    }))
                                    .h(px(30.0))
                                    .px(px(10.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(RAISED))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                                    .child("Paste client id"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(rgb(DIM))
                                    .child("CLIENT ID"),
                            )
                            .child(
                                div()
                                    .h(px(38.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .px(px(10.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(BG))
                                    .border_1()
                                    .border_color(rgb(field_border))
                                    .text_size(px(12.0))
                                    .child(if client_id_count == 0 {
                                        div()
                                            .text_color(rgb(DIM))
                                            .child("Paste the app client id")
                                    } else {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.0))
                                            .text_color(rgb(TEXT))
                                            .child(SharedString::from(self.client_id_input.clone()))
                                            .child(
                                                div()
                                                    .w(px(1.0))
                                                    .h(px(16.0))
                                                    .bg(rgb(if self.login_error { ERROR } else { FOCUS })),
                                            )
                                    })
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .text_color(rgb(DIM))
                                            .child(SharedString::from(format!(
                                                "{client_id_count} / {CLIENT_ID_MAX_LEN}"
                                            ))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(save_button)
                            .child(
                                div()
                                    .id("setup-use-token")
                                    .track_focus(self.login_handle(LoginControl::UseToken))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::UseToken).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.set_login_method(LoginMethod::Token, cx);
                                        this.login_handle(LoginControl::Method).focus(window);
                                        cx.notify();
                                    }))
                                    .h(px(34.0))
                                    .px(px(8.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.text_color(rgb(TEXT)))
                                    .child("Use a session token instead"),
                            ),
                    )
                })()
            } else if let Some(device) = self.device_login.as_ref() {
                (|| {
                let activate_url = device.verification_uri.clone();

                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(DIM))
                                    .child("ENTER THIS CODE AT TWITCH.TV/ACTIVATE"),
                            )
                            .child(
                                div()
                                    .h(px(64.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.0))
                                    .bg(rgb(BG))
                                    .border_1()
                                    .border_color(rgb(BORDER))
                                    .text_size(px(28.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(TEXT))
                                    .child(SharedString::from(device.user_code.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("copy-code")
                                    .track_focus(self.login_handle(LoginControl::CopyCode))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::CopyCode).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        let Some(code) =
                                            this.device_login.as_ref().map(|device| device.user_code.clone())
                                        else {
                                            return;
                                        };
                                        cx.write_to_clipboard(ClipboardItem::new_string(code));
                                        this.login_error = false;
                                        this.login_status = SharedString::from(
                                            "Code copied. Enter it at twitch.tv/activate.",
                                        );
                                        cx.notify();
                                    }))
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(TEXT))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(INK))
                                    .hover(|style| style.bg(rgb(0xffffff)))
                                    .child("Copy code"),
                            )
                            .child(
                                div()
                                    .id("open-activate")
                                    .track_focus(self.login_handle(LoginControl::Activate))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::Activate).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if !win32::open_url(&activate_url) {
                                            this.login_error = true;
                                            this.login_status = SharedString::from(
                                                "Could not open the browser. Open twitch.tv/activate yourself and enter the code.",
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(RAISED))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                                    .child("Open twitch.tv/activate"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(MUTED))
                            .child(SharedString::from(format!(
                                "This code expires in {} minutes. Approving it grants the user:read:follows scope.",
                                device.expires_in.div_ceil(60)
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("new-code")
                                    .track_focus(self.login_handle(LoginControl::NewCode))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::NewCode).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.start_device_login(cx)
                                    }))
                                    .h(px(30.0))
                                    .px(px(10.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(RAISED))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                                    .child("Get a new code"),
                            )
                            .child(
                                div()
                                    .id("change-client-id")
                                    .track_focus(self.login_handle(LoginControl::ChangeClientId))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::ChangeClientId).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.change_client_id(cx)
                                    }))
                                    .h(px(30.0))
                                    .px(px(8.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.0))
                                    .text_color(rgb(DIM))
                                    .hover(|style| style.text_color(rgb(TEXT)))
                                    .child("Change client id"),
                            ),
                    )
                })()
            } else {
                (|| {
                let mut get_code = div()
                    .id("get-pairing-code")
                    .track_focus(self.login_handle(LoginControl::GetCode))
                    .focus(focus::style)
                    .on_mouse_up_out(
                        MouseButton::Left,
                        drop_press_focus(
                            self.login_handle(LoginControl::GetCode).clone(),
                            self.focus_handle.clone(),
                        ),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start_device_login(cx)
                    }))
                    .h(px(34.0))
                    .px(px(16.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::BOLD)
                    .child(if self.login_busy {
                        "Requesting..."
                    } else {
                        "Get a pairing code"
                    });
                get_code = if self.login_busy {
                    get_code.bg(rgb(RAISED)).text_color(rgb(MUTED))
                } else {
                    get_code
                        .bg(rgb(TEXT))
                        .text_color(rgb(INK))
                        .hover(|style| style.bg(rgb(0xffffff)))
                };

                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(MUTED))
                            .child("Twitch shows a short code. Approve it at twitch.tv/activate on a phone or browser; your password never enters Spectate."),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(get_code)
                            .child(
                                div()
                                    .id("idle-use-token")
                                    .track_focus(self.login_handle(LoginControl::UseToken))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::UseToken).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.set_login_method(LoginMethod::Token, cx);
                                        this.login_handle(LoginControl::Method).focus(window);
                                        cx.notify();
                                    }))
                                    .h(px(34.0))
                                    .px(px(8.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.0))
                                    .text_color(rgb(MUTED))
                                    .hover(|style| style.text_color(rgb(TEXT)))
                                    .child("Use a session token instead"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(DIM))
                                    .child(SharedString::from(format!(
                                        "App client id: {}",
                                        self.settings.twitch_client_id
                                    ))),
                            )
                            .child(
                                div()
                                    .id("idle-change-client-id")
                                    .track_focus(self.login_handle(LoginControl::ChangeClientId))
                                    .focus(focus::style)
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        drop_press_focus(
                                            self.login_handle(LoginControl::ChangeClientId).clone(),
                                            self.focus_handle.clone(),
                                        ),
                                    )
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.change_client_id(cx)
                                    }))
                                    .px(px(4.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .text_size(px(10.0))
                                    .text_color(rgb(DIM))
                                    .hover(|style| style.text_color(rgb(TEXT)))
                                    .child("Change"),
                            ),
                    )
                })()
            };

            let card = div()
                .w(px(480.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .p(px(24.0))
                .rounded(px(6.0))
                .bg(rgb(PANEL))
                .border_1()
                .border_color(rgb(BORDER))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .child("Log in with Twitch"),
                        )
                        .child(
                            div()
                                .id("close-login")
                                .track_focus(self.login_handle(LoginControl::Close))
                                .focus(focus::style)
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    drop_press_focus(
                                        self.login_handle(LoginControl::Close).clone(),
                                        self.focus_handle.clone(),
                                    ),
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.close_login(window, cx)
                                }))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .text_size(px(10.0))
                                .text_color(rgb(MUTED))
                                .hover(|style| style.bg(rgb(RAISED)).text_color(rgb(TEXT)))
                                .child("Esc"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .p(px(3.0))
                        .rounded(px(6.0))
                        .bg(rgb(BG))
                        .child(pairing_tab)
                        .child(token_tab),
                )
                .child(login_method_choice())
                .child(body)
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(if self.login_error { ERROR } else { MUTED }))
                        .child(self.login_status.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(DIM))
                                .child("Esc closes this panel."),
                        )
                        .child(
                            div()
                                .id("cancel-login")
                                .track_focus(self.login_handle(LoginControl::Cancel))
                                .focus(focus::style)
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    drop_press_focus(
                                        self.login_handle(LoginControl::Cancel).clone(),
                                        self.focus_handle.clone(),
                                    ),
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.close_login(window, cx)
                                }))
                                .h(px(30.0))
                                .px(px(12.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .bg(rgb(RAISED))
                                .text_size(px(11.0))
                                .text_color(rgb(MUTED))
                                .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                                .child("Cancel"),
                        ),
                );

            div()
                .id("login-backdrop")
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(BG))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, _| {}),
                )
                .on_click(cx.listener(|_, _: &ClickEvent, _, _| {}))
                .child(card)
        });

        // The shortcut panel is static, so it is built only while it is up.
        let shortcuts_modal = self
            .shortcuts_open
            .then(|| self.shortcuts_modal(window_height, cx));
        let switcher_modal = self.switcher_open.then(|| self.switcher_modal(cx));

        // The sheet stays in the tree while it animates out, so the closing
        // frame is drawn instead of the sheet snapping away.
        let settings_modal =
            (self.settings_open || self.settings_anim.is_some() || self.settings_amount > 0.0)
                .then(|| self.settings_modal(window, cx));

        // The confirm dialog takes the keyboard when it opens and gives it back
        // when it closes, so Escape and Tab always have a place to start.
        if self.confirm.is_some() && !self.confirm_held {
            self.confirm_held = true;
            self.focus_return = self.current_focus_stop(window);
            if let Some(index) = modals::on_open(self.confirm_focus.len(), None) {
                self.confirm_focus[index].focus(window);
            }
        } else if self.confirm.is_none() && self.confirm_held {
            self.confirm_held = false;
            self.restore_focus(window);
        }

        // The login panel moves focus onto its first control for the same
        // reason: Tab cycles its own stops instead of the shell behind it.
        if self.login_open && !self.login_held {
            self.login_held = true;
            // Opening from a key and opening from a click land here alike, so
            // the first control is reachable without the pointer entering the
            // card. The tab group is always the first stop.
            self.login_handle(LoginControl::Method).focus(window);
        } else if !self.login_open && self.login_held {
            self.login_held = false;
        }

        let confirm_modal = self.confirm.as_ref().map(|confirmation| {
            let (title, body, cancel_label, accept_label) = match confirmation {
                Confirmation::ClearHistory => (
                    "Clear watch history",
                    format!(
                        "Remove {} from the watch history? Saved playback positions stay.",
                        counted(self.settings.vod_history.len(), "entry")
                    ),
                    "Cancel",
                    "Clear history",
                ),
                Confirmation::Import { path, replaced, .. } => (
                    "Import settings",
                    format!(
                        "{} replaces: {replaced}. The current settings.json is copied beside it first, as settings.json.bak.",
                        path.display()
                    ),
                    "Cancel",
                    "Import",
                ),
                Confirmation::SessionToken(_) => (
                    login_warning::CONFIRM_TITLE,
                    format!(
                        "{} Paste it only if you trust this app on this computer.",
                        login_warning::CONFIRM_BODY
                    ),
                    "Cancel",
                    "Use the token",
                ),
                Confirmation::ResetSettings => (
                    "Reset settings",
                    RESET_CONFIRM_BODY
                        .to_string(),
                    "Keep",
                    "Reset",
                ),
            };

            div()
                .id("confirm-backdrop")
                .occlude()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(BG))
                .child(
                    div()
                        .w(px(440.0))
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .p(px(20.0))
                        .rounded(px(6.0))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(MUTED))
                                .child(SharedString::from(body)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("confirm-cancel")
                                        .track_focus(&self.confirm_focus[0])
                                        .focus(focus::style)
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.cancel_confirmation(cx)
                                        }))
                                        .h(px(30.0))
                                        .px(px(10.0))
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .bg(rgb(RAISED))
                                        .text_size(px(11.0))
                                        .text_color(rgb(MUTED))
                                        .hover(|style| {
                                            style.bg(rgb(HOVER)).text_color(rgb(TEXT))
                                        })
                                        .child(cancel_label),
                                )
                                .child(
                                    div()
                                        .id("confirm-accept")
                                        .track_focus(&self.confirm_focus[1])
                                        .focus(focus::style)
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.confirm_pending(cx)
                                        }))
                                        .h(px(30.0))
                                        .px(px(10.0))
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .bg(rgb(SELECTED))
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT))
                                        .hover(|style| style.bg(rgb(HOVER)))
                                        .child(accept_label),
                                ),
                        ),
                )
        });

        let resume_modal = self.vod_resume_prompt.as_ref().map(|prompt| {
            let position = format_duration(prompt.position as u64);
            let start_over_selected = prompt.start_over;
            div()
                .id("vod-resume-backdrop")
                .occlude()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(BG))
                .child(
                    div()
                        .w(px(420.0))
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .p(px(20.0))
                        .rounded(px(6.0))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .child("Resume this VOD?"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(MUTED))
                                .child(SharedString::from(format!(
                                    "You stopped at {position}. Continue from there, or start from the beginning?"
                                ))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(DIM))
                                        .child("Tab to switch. Esc starts over."),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .id("vod-resume-start-over")
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, _, cx| {
                                                        this.choose_vod_resume(false, cx)
                                                    },
                                                ))
                                                .h(px(30.0))
                                                .px(px(10.0))
                                                .rounded(px(4.0))
                                                .border_1()
                                                .border_color(rgb(if start_over_selected {
                                                    ACCENT_RING
                                                } else {
                                                    BORDER
                                                }))
                                                .flex()
                                                .items_center()
                                                .bg(rgb(RAISED))
                                                .text_size(px(11.0))
                                                .text_color(rgb(if start_over_selected {
                                                    TEXT
                                                } else {
                                                    MUTED
                                                }))
                                                .hover(|style| {
                                                    style.bg(rgb(HOVER)).text_color(rgb(TEXT))
                                                })
                                                .child("Start over"),
                                        )
                                        .child(
                                            div()
                                                .id("vod-resume-accept")
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, _, cx| {
                                                        this.choose_vod_resume(true, cx)
                                                    },
                                                ))
                                                .h(px(30.0))
                                                .px(px(10.0))
                                                .rounded(px(4.0))
                                                .border_1()
                                                .border_color(rgb(if start_over_selected {
                                                    BORDER
                                                } else {
                                                    ACCENT_RING
                                                }))
                                                .flex()
                                                .items_center()
                                                .bg(rgb(SELECTED))
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT))
                                                .hover(|style| style.bg(rgb(HOVER)))
                                                .child("Resume"),
                                        ),
                                ),
                        ),
                )
        });

        let boot_amount = splash_amount(
            self.boot_at.elapsed(),
            self.boot_ready_at
                .map(|ready| ready.saturating_duration_since(self.boot_at)),
        );
        if boot_amount > 0.0 {
            window.request_animation_frame();
        }
        let boot_splash = (boot_amount > 0.0).then(|| {
            div()
                .id("boot-splash")
                .occlude()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(16.0))
                .bg(rgb(BG))
                .opacity(boot_amount)
                .child(brand_art(self.brand_mark.as_ref(), BRAND_MARK_HEIGHT * 2.0))
                .child(brand_art(
                    self.brand_wordmark.as_ref(),
                    BRAND_WORDMARK_HEIGHT * 2.0,
                ))
                .child(splash_bar(self.boot_at.elapsed()))
        });

        let mut root = div()
            .id("app-root")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .track_focus(&self.screen_focus)
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_titlebar_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_titlebar_drag))
            .on_key_down(cx.listener(Self::on_global_key));

        root = root.child(top_bar);
        let title = self
            .playing_channel
            .as_ref()
            .map(|channel| format!("{channel} - Spectate"))
            .unwrap_or_else(|| "Spectate".to_string());
        if self.window_title.as_deref() != Some(title.as_str()) {
            window.set_window_title(&title);
            self.window_title = Some(title);
        }
        root = root.child(content);
        if self.channel_search_open {
            // The first press outside the dropdown only dismisses it, like the
            // followed-channel menu, so a hidden row cannot be watched.
            root = root.child(
                div()
                    .id("channel-search-backdrop")
                    .absolute()
                    .top(px((TOP_BAR_HEIGHT * (1.0 - self.fill_progress())).round()))
                    .left(px(0.0))
                    .size_full()
                    .occlude()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_channel_search(cx);
                        cx.notify();
                        cx.stop_propagation();
                    })),
            );
        }
        if self.follow_menu {
            // The menu is its own window above the video, so this layer only
            // takes the left press that dismisses it. It runs first and stops
            // the row underneath from starting. A right press has no listener
            // here, so it reaches the row under the pointer, which closes this
            // menu and opens its own.
            root = root.child(
                div()
                    .id("follow-menu-backdrop")
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .size_full()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_follow_menu(cx);
                        cx.stop_propagation();
                    })),
            );
        }
        if let Some(modal) = login_modal {
            root = root.child(modal);
        }
        if let Some(modal) = settings_modal {
            root = root.child(modal);
        }
        if let Some(modal) = confirm_modal {
            root = root.child(modal);
        }
        if let Some(modal) = shortcuts_modal {
            root = root.child(modal);
        }
        if let Some(modal) = switcher_modal {
            root = root.child(modal);
        }
        if let Some(modal) = resume_modal {
            root = root.child(modal);
        }
        if let Some(splash) = boot_splash {
            root = root.child(splash);
        }

        // Start visible image requests on this frame instead of waiting for
        // the next 250ms poll. The rows were just painted, so these are the
        // images the user is about to see.
        self.load_requested_images(cx);

        root
    }
}

impl Drop for SpectateApp {
    fn drop(&mut self) {
        // The periodic save may not have run since the last move, and mpv is
        // still alive here, so keep the final VOD position before closing.
        self.save_vod_position();

        for cancel in [
            self.playback_cancel.take(),
            self.resolve_cancel.take(),
            self.metadata_cancel.take(),
            self.seven_tv_cancel.take(),
            self.ad_cancel.take(),
            self.vods_cancel.take(),
            self.vod_info_cancel.take(),
        ]
        .into_iter()
        .flatten()
        {
            cancel.store(true, Ordering::Release);
        }
        // The active player is killed synchronously on purpose: the process is
        // exiting, and a background kill could leave mpv running after return.
        // Replaced players are retired off the UI thread during playback.
        // A move can land inside the save delay of a close, so take the outer
        // rectangle the window closes at before the shutdown save runs.
        if !self.window_size_pinned
            && placement::mode() == PlacementMode::Saved
            && let Some(next) = placement::close_geometry(self.window_outer, self.settings.window)
        {
            self.settings.window = Some(next);
            self.settings_dirty = true;
        }
        if !self.settings_dirty && !self.settings_saving {
            return;
        }
        // Order this against a debounced write: the in-flight snapshot must
        // finish first, and a stale one that has not started must decline.
        self.settings_closing.store(true, Ordering::Release);
        let guard = self
            .settings_save_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Err(err) = spectate_store::save(&self.settings_path, &self.settings) {
            tracing::warn!(error = %err, "could not save settings while closing");
        }
        drop(guard);
    }
}

/// The whole seconds a wait label shows, rounded up so a wait never reads 0s.
fn wait_seconds(wait: Duration) -> u64 {
    wait.as_secs() + u64::from(wait.subsec_nanos() > 0)
}

/// The longer of the room's slow-mode window and the local send budget. `None`
/// means a send can leave now.
fn send_wait(
    slow_at: Option<Instant>,
    slow_seconds: u32,
    budget: Option<Duration>,
    now: Instant,
) -> Option<Duration> {
    let slow = slow_at
        .filter(|_| slow_seconds > 0)
        .and_then(|at| {
            Duration::from_secs(u64::from(slow_seconds))
                .checked_sub(now.saturating_duration_since(at))
        })
        .filter(|wait| !wait.is_zero());
    match (slow, budget) {
        (Some(slow), Some(budget)) => Some(slow.max(budget)),
        (wait, None) | (None, wait) => wait,
    }
}

fn chat_composer_note(note: &'static str) -> Div {
    div().px(px(12.0)).pb(px(12.0)).pt(px(6.0)).child(
        div()
            .h(px(30.0))
            .flex()
            .items_center()
            .px(px(10.0))
            .rounded(px(6.0))
            .bg(rgb(BG))
            .border_1()
            .border_color(rgb(BORDER))
            .text_size(px(10.0))
            .text_color(rgb(DIM))
            .child(note),
    )
}

/// The settings sheet leaves a margin around the client area and stays usable at
/// the 640x480 minimum window.
fn settings_sheet_size(width: f32, height: f32) -> (f32, f32) {
    (
        (width - 96.0).clamp(440.0, 760.0),
        (height - 96.0).clamp(320.0, 560.0),
    )
}

/// The card's progress curves. The open animation eases the amount with the
/// app's shared cubic, so these stay linear and land exactly on their ends:
/// no half-faded or half-grown sheet is left behind at rest.
fn settings_card_opacity(amount: f32) -> f32 {
    amount.clamp(0.0, 1.0)
}

fn settings_card_scale(amount: f32) -> f32 {
    1.0 - 0.04 * (1.0 - amount.clamp(0.0, 1.0))
}

fn settings_card_lift(amount: f32) -> f32 {
    8.0 * (1.0 - amount.clamp(0.0, 1.0))
}

/// The backdrop dims the shell rather than hiding it, so the card reads as a
/// layer over the app.
fn settings_backdrop(amount: f32) -> Rgba {
    let alpha = (0.82 * amount.clamp(0.0, 1.0) * 255.0).round() as u32;
    rgba((BG << 8) | alpha)
}

/// Where the card sits inside the client area at `amount`. The render and the
/// click-outside hit test both call this, so they cannot disagree about where
/// the card is.
fn settings_card_bounds(width: f32, height: f32, amount: f32) -> Bounds<Pixels> {
    let (sheet_width, sheet_height) = settings_sheet_size(width, height);
    let scale = settings_card_scale(amount);
    let card_width = sheet_width * scale;
    let card_height = sheet_height * scale;
    Bounds {
        origin: point(
            px((width - card_width) * 0.5),
            px((height - card_height) * 0.5 + settings_card_lift(amount)),
        ),
        size: size(px(card_width), px(card_height)),
    }
}

/// Whether a press landed on the settings card at its current animated size.
/// The backdrop behind it closes the sheet, so a press inside the card has to
/// leave it open.
fn settings_click_hits_card(position: Point<Pixels>, width: f32, height: f32, amount: f32) -> bool {
    settings_card_bounds(width, height, amount).contains(&position)
}

/// The label and explanation on the left of a control row. Nothing interactive
/// lives in here: the row's actions belong to its control column, so a press
/// on one can never be read as a press on the title.
fn setting_label(label: &'static str, hint: Option<&'static str>) -> Div {
    let mut text = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(div().text_size(px(11.5)).text_color(rgb(TEXT)).child(label));
    if let Some(hint) = hint {
        text = text.child(div().text_size(px(9.5)).text_color(rgb(MUTED)).child(hint));
    }
    text
}

/// The right side of every control row: the reset column, then the control.
/// The reset column is always laid out, so the control ends at the same edge
/// on every row whether or not the row can reset anything, and the reset sits
/// where the user last saw it.
fn settings_control(reset: Option<AnyElement>, control: impl IntoElement) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .w(px(SETTINGS_RESET_SLOT))
                .flex_none()
                .flex()
                .items_center()
                .justify_end()
                .children(reset),
        )
        .child(
            div()
                .w(px(SETTINGS_CONTROL_WIDTH))
                .flex_none()
                .flex()
                .items_center()
                .justify_end()
                .child(control),
        )
}

/// One settings line: the label and its explanation on the left, the control
/// and its reset on the right. The clear border is the focus ring's footprint,
/// so taking focus never moves the row.
fn setting_row(label: &'static str, hint: Option<&'static str>, control: impl IntoElement) -> Div {
    div()
        .w_full()
        .px(px(8.0))
        .py(px(8.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .border_1()
        .border_color(rgba(0x00000000))
        .child(setting_label(label, hint))
        .child(control)
}

/// A read-only fact, with its value on its own line so a path or a version is
/// not squeezed into the control column.
fn setting_info_row(label: &'static str, value: String) -> Div {
    div()
        .w_full()
        .px(px(8.0))
        .py(px(8.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .w_full()
                .text_size(px(11.5))
                .text_color(rgb(TEXT))
                .child(label),
        )
        .child(
            div()
                .w_full()
                .text_size(px(9.5))
                .text_color(rgb(MUTED))
                .child(SharedString::from(value)),
        )
}

/// The most log lines a diagnostics copy carries.
const DIAGNOSTIC_LOG_LINES: usize = 20;

/// Replace every held secret with `[redacted]`, then every `oauth:` token,
/// which the app may not hold, by cutting to the next whitespace.
fn redact_diagnostics(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret.as_str(), "[redacted]");
        }
    }

    let mut redacted = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(at) = rest.find("oauth:") {
        redacted.push_str(&rest[..at]);
        redacted.push_str("oauth:[redacted]");
        let value = &rest[at + "oauth:".len()..];
        let end = value.find(char::is_whitespace).unwrap_or(value.len());
        rest = &value[end..];
    }
    redacted.push_str(rest);
    redacted
}

/// The last 20 log lines, each redacted. Fewer lines come back when the log
/// is shorter.
fn diagnostic_log_tail(text: &str, secrets: &[String]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(DIAGNOSTIC_LOG_LINES);
    lines[start..]
        .iter()
        .map(|line| redact_diagnostics(line, secrets))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The first line of `mpv --version`, or None when the binary cannot run. The
/// child gets no console window, so the copy button does not flash one.
fn mpv_version_line(path: &std::path::Path) -> Option<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = std::process::Command::new(path)
            .arg("--version")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// A titled group of rows, with a hairline between rows and a closing divider.
fn settings_group(label: &'static str, rows: Vec<AnyElement>) -> Div {
    let count = rows.len();
    let mut list = div().w_full().flex().flex_col();
    for (index, row) in rows.into_iter().enumerate() {
        list = list.child(row);
        if index + 1 < count {
            list = list.child(div().w_full().h(px(1.0)).bg(rgb(BORDER)));
        }
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .pb(px(14.0))
        .child(
            div()
                .px(px(8.0))
                .pb(px(5.0))
                .text_size(px(9.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(DIM))
                .child(label),
        )
        .child(list.border_b_1().border_color(rgb(BORDER)))
}

/// The body's heading: the section's name and what it holds.
fn settings_section_header(section: SettingsSection) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .pb(px(14.0))
        .child(
            div()
                .text_size(px(15.0))
                .font_weight(FontWeight::BOLD)
                .child(section.label()),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(MUTED))
                .child(section.blurb()),
        )
}

/// Where the sheet's scrollbar thumb starts and how tall it is inside a
/// viewport of `viewport` with `max` pixels of travel at `offset`. A zero
/// height means the content fits and there is no thumb.
fn settings_scroll_thumb(viewport: f32, max: f32, offset: f32) -> (f32, f32) {
    if viewport <= 0.0 || max <= 0.5 {
        return (0.0, 0.0);
    }
    let content = viewport + max;
    let height = (viewport * viewport / content).clamp(24.0, viewport);
    let offset = offset.clamp(0.0, max);
    ((viewport - height) * offset / max, height)
}

fn settings_readout(value: String) -> Div {
    div()
        .w(px(44.0))
        .flex_none()
        .text_size(px(10.0))
        .text_color(rgb(MUTED))
        .child(SharedString::from(value))
}

fn settings_note(note: &'static str) -> Div {
    div().text_size(px(9.5)).text_color(rgb(DIM)).child(note)
}

/// What each way in gives and what it costs, shown where the viewer picks a
/// method: the login panel and the account settings.
fn login_method_choice() -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .p(px(10.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(RAISED))
        .child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(DIM))
                .child("What each login gives"),
        )
        .child(login_method_line(
            LoginMethod::Pairing,
            "Followed channels and chat, with a login Spectate can refresh. Safer: no password \
             and no browser session cookie, and Twitch can revoke it on its own. Playback stops \
             at 1080p; 2K needs the session token.",
        ))
        .child(login_method_line(
            LoginMethod::Token,
            "2K (1440p) playback. This token is effectively your whole Twitch session, so treat \
             it like a password. If it is invalidated, your other signed-in places can be logged \
             out too. It often cannot read your followed channels, so that list may stay empty.",
        ))
}

fn login_method_line(mode: LoginMethod, detail: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(TEXT))
                .child(mode.label()),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(MUTED))
                .child(detail),
        )
}

/// Give an element the sheet's focus ring: a 1px signal border that is only
/// painted while the element holds keyboard focus.
fn settings_focusable<E: InteractiveElement>(element: E, handle: &FocusHandle) -> E {
    element.track_focus(handle).focus(focus::style)
}

/// Drop a control's focus when a press ends off it, so a mouse press cannot
/// leave the ring behind. The up lands on the window, not on the control, so
/// this is the only point that sees a drag that left the control.
fn drop_press_focus(
    handle: FocusHandle,
    root: FocusHandle,
) -> impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static {
    move |_, window, _| {
        if handle.is_focused(window) {
            root.focus(window);
        }
    }
}

fn settings_slider_frame(
    id: &'static str,
    slider: impl IntoElement,
    handle: &FocusHandle,
) -> Stateful<Div> {
    settings_focusable(
        div()
            .id(id)
            .px(px(4.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(rgba(0x00000000))
            .child(slider),
        handle,
    )
}

/// The reset's box, the same in every state and under the pointer. A press may
/// change its colours and nothing else, so the row cannot move under the hand.
const SETTINGS_RESET_WIDTH: f32 = 42.0;
const SETTINGS_RESET_HEIGHT: f32 = 24.0;

/// The body of the Reset settings confirmation. It names the same four groups
/// as the row's line, and the test holds both to the store.
const RESET_CONFIRM_BODY: &str = "Put every setting back to its default? Your login, channels, history, and saved VOD positions stay.";

/// The line under the Reset settings row. It names the groups a reset keeps,
/// and `the_reset_line_names_what_a_reset_keeps` holds it to the store.
const RESET_SETTINGS_LINE: &str =
    "Back to the shipped defaults. Your login, channels, history, and saved VOD positions stay.";

/// The way back to a setting's default, at the end of the row's control
/// column. The box is one fixed size in every state; the press is tracked here
/// rather than through gpui's active style, which a release beside the control
/// leaves behind; and the ring belongs to the keyboard cursor alone, so nothing
/// a mouse press does can outlive the press itself.
fn settings_reset(
    reset: SettingReset,
    settings: &Settings,
    press: ResetPress,
    keyboard_focus: bool,
    handle: &FocusHandle,
    cx: &mut Context<SpectateApp>,
) -> AnyElement {
    let enabled = reset.changes(settings);
    let pressed = enabled && press.is_on(reset);
    let mut button = div()
        .id(reset.id())
        .flex_none()
        .w(px(SETTINGS_RESET_WIDTH))
        .h(px(SETTINGS_RESET_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .border_1()
        // The 1px outline is always laid out. The quiet EDGE outline reads on
        // the panel at 3:1, so the control is one box rather than a word beside
        // the value, and only the keyboard cursor lifts it to the accent ring.
        .border_color(if keyboard_focus {
            rgb(ACCENT_RING)
        } else {
            rgb(EDGE)
        })
        .text_size(px(9.5))
        .text_color(rgb(if keyboard_focus {
            ACCENT_ON_DARK
        } else if enabled {
            MUTED
        } else {
            DIM
        }))
        .opacity(if enabled { 1.0 } else { 0.4 })
        .child("Reset");
    if enabled {
        button = button.track_focus(handle).cursor_pointer();
        if !pressed {
            button = button.hover(|style| style.bg(rgb(RAISED)).text_color(rgb(TEXT)));
        }
    }
    if pressed {
        button = button.bg(rgb(HOVER));
    }
    button
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                if enabled {
                    this.settings_reset_press = ResetPress::start(reset);
                    cx.notify();
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                this.track_settings_reset_press(false, cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                this.track_settings_reset_press(false, cx);
            }),
        )
        // A release outside the window is reported to no element, so a pointer
        // move with the button up ends the press as well.
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
            this.track_settings_reset_press(event.dragging(), cx);
        }))
        // The value changes on a completed click on this control and nowhere
        // else: gpui emits a mouse click only when the press and the release
        // both landed on it, so a press, a drag, or a release beside it writes
        // nothing. The press is claimed in both states too, because a dimmed
        // reset sits in a row whose whole surface toggles, and falling through
        // would flip the very setting it cannot restore.
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.track_settings_reset_press(false, cx);
            if !enabled {
                return;
            }
            // gpui also moves focus to whatever a press lands on, so an Enter
            // afterwards would reach this button. A keyboard click only counts
            // while the sheet's keyboard cursor is on this control.
            if event.is_keyboard() && !keyboard_focus {
                return;
            }
            this.reset_setting(reset, cx);
        }))
        .into_any_element()
}

/// The on/off control the sheet's toggles use, sized like the player bar's
/// buttons rather than a form switch.
fn settings_switch(on: bool) -> Div {
    div()
        .flex_none()
        .relative()
        .w(px(30.0))
        .h(px(16.0))
        .rounded(px(8.0))
        .bg(rgb(if on { ACCENT_MUTED } else { TRACK }))
        .child(
            div()
                .absolute()
                .top(px(2.0))
                .left(px(if on { 16.0 } else { 2.0 }))
                .w(px(12.0))
                .h(px(12.0))
                .rounded(px(6.0))
                .bg(rgb(if on { ACCENT_ON_DARK } else { DIM })),
        )
}

/// The send time a chat row shows in front of a message: only while the
/// Timestamps row is on, and only for a message that carries a server time.
fn chat_send_time(
    chat_timestamps: bool,
    sent_at: Option<u64>,
    local_utc_offset: i64,
) -> Option<String> {
    if !chat_timestamps {
        return None;
    }
    sent_at.map(|sent_at| chat_clock(sent_at, local_utc_offset))
}

/// One retained chat row. A raid carries no message text, so it keeps its own
/// shape instead of a faked message.
#[derive(Clone)]
enum ChatRow {
    Message(ChatMessage),
    Raid(RaidNotice),
}

impl ChatRow {
    /// The message this row shows, when it shows one.
    fn message(&self) -> Option<&ChatMessage> {
        match self {
            ChatRow::Message(message) => Some(message),
            ChatRow::Raid(_) => None,
        }
    }
}

/// A live message's send time as a wall clock, using the local offset sampled
/// at launch.
fn chat_clock(epoch_millis: u64, offset_seconds: i64) -> String {
    let seconds = (epoch_millis / 1000) as i64 + offset_seconds;
    let day = seconds.rem_euclid(86_400);
    format!("{:02}:{:02}", day / 3_600, (day % 3_600) / 60)
}

/// The text a copy puts on the clipboard: the name and text the row shows,
/// with the clock only when the chat already lists one for that message.
fn chat_copy_text(message: &ChatMessage, timestamps: bool, offset_seconds: i64) -> String {
    match message.sent_at {
        Some(sent_at) if timestamps => format!(
            "{} {}: {}",
            chat_clock(sent_at, offset_seconds),
            message.author.name,
            message.text
        ),
        _ => format!("{}: {}", message.author.name, message.text),
    }
}

/// A username copy is the login, because that is the name a command or a
/// mention needs. The row shows the display name.
fn chat_copy_username(message: &ChatMessage) -> String {
    message.author.login.clone()
}

/// The message a copy takes: the one the user clicked, else the newest. A
/// clicked row that has left the retained list falls back to the newest. A raid
/// row is not a message, so a copy skips it.
fn chat_copy_target<'a>(
    rows: &'a VecDeque<ChatRow>,
    focused: Option<&str>,
) -> Option<&'a ChatMessage> {
    focused
        .and_then(|id| {
            rows.iter()
                .find_map(|row| row.message().filter(|message| message.id == id))
        })
        .or_else(|| rows.iter().rev().find_map(ChatRow::message))
}

fn stat_row(label: &'static str, value: String) -> impl IntoElement {
    div()
        .flex()
        .justify_between()
        .gap(px(8.0))
        .child(div().text_color(rgb(MUTED)).child(label))
        .child(
            div()
                .text_color(rgb(TEXT))
                .truncate()
                .child(SharedString::from(value)),
        )
}

/// The proxy numbers for the Stats panel. No proxy means one quiet row, so a
/// direct stream never shows a wall of zeros.
fn proxy_stats_rows(metrics: Option<ProxyMetrics>) -> Vec<(&'static str, String)> {
    let Some(metrics) = metrics else {
        return vec![("Status", "off".to_string())];
    };
    vec![
        ("Segments", metrics.segments_served.to_string()),
        ("Playlists", metrics.playlists_served.to_string()),
        ("Cache hits", metrics.cache_hits.to_string()),
        ("Cache misses", metrics.cache_misses.to_string()),
        ("Fetch failures", metrics.fetch_failures.to_string()),
        ("Longest wait", format!("{} ms", metrics.longest_wait_ms)),
    ]
}

/// The settings an import changes, named for the confirm step. Empty when the
/// file matches the store.
fn replaced_settings(current: &Settings, imported: &Settings) -> String {
    let mut changed: Vec<String> = Vec::new();
    if current.channel != imported.channel {
        changed.push("channel".to_string());
    }
    if current.volume != imported.volume || current.muted != imported.muted {
        changed.push("volume".to_string());
    }
    if current.window != imported.window {
        changed.push("window size".to_string());
    }
    if current.hardware_decode != imported.hardware_decode {
        changed.push("hardware decode".to_string());
    }
    if current.twitch_client_id != imported.twitch_client_id {
        changed.push("app client id".to_string());
    }
    if current.sidebar_collapsed != imported.sidebar_collapsed {
        changed.push("sidebar".to_string());
    }
    if current.vod_positions != imported.vod_positions {
        changed.push(counted(imported.vod_positions.len(), "saved position"));
    }
    if current.vod_history != imported.vod_history {
        changed.push(counted(imported.vod_history.len(), "history entry"));
    }
    if current.vod_resume != imported.vod_resume {
        changed.push("VOD resume".to_string());
    }
    if current.vod_skip_muted != imported.vod_skip_muted {
        changed.push("skip muted".to_string());
    }
    if current.vod_chat != imported.vod_chat {
        changed.push("VOD chat".to_string());
    }
    if current.chat_density != imported.chat_density {
        changed.push("chat text size".to_string());
    }
    if current.time_remaining != imported.time_remaining {
        changed.push("time display".to_string());
    }
    if current.channel_prefs != imported.channel_prefs {
        changed.push(counted(imported.channel_prefs.len(), "channel override"));
    }
    if current.favorite_channels != imported.favorite_channels {
        changed.push(counted(imported.favorite_channels.len(), "favourite"));
    }
    changed.join(", ")
}

fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn initial(name: &str) -> SharedString {
    SharedString::from(
        name.chars()
            .next()
            .map(|ch| ch.to_ascii_uppercase())
            .unwrap_or('?')
            .to_string(),
    )
}

fn round_avatar(image: Option<Arc<RenderImage>>, initial: SharedString, size: f32) -> Div {
    // The fallback fill only shows when a channel has no image. A loaded
    // avatar keeps its own alpha so transparent art shows the panel behind it.
    let avatar = div()
        .flex_none()
        .w(px(size))
        .h(px(size))
        .rounded(px(size / 2.0))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size * 0.42))
        .font_weight(FontWeight::BOLD);

    match image {
        Some(image) => avatar.child(
            img(ImageSource::Render(image))
                .w(px(size))
                .h(px(size))
                .object_fit(ObjectFit::Cover),
        ),
        None => avatar.bg(rgb(RAISED)).text_color(rgb(MUTED)).child(initial),
    }
}

fn avatar_key(url: &str) -> String {
    format!("avatar:{url}")
}

fn preview_url(url: &str) -> String {
    url.replace("{width}", "320").replace("{height}", "180")
}

fn preview_key(url: &str) -> String {
    format!("preview:{url}")
}

fn small_avatar_url(url: &str) -> String {
    url.replace("-300x300", "-70x70")
}

fn short_date(created_at: &str) -> Option<String> {
    let date = created_at.get(0..10)?;
    (date.as_bytes().get(4) == Some(&b'-')).then(|| date.to_string())
}

/// The Account caption: the join year from the profile and the live follow
/// count. A missing or malformed date drops the year instead of inventing one.
fn account_caption(created_at: &str, followed: usize) -> String {
    let count = if followed == 0 {
        "no follows".to_string()
    } else {
        format!("{followed} followed")
    };
    match profile_year(created_at) {
        Some(year) => format!("Since {year}, {count}"),
        None => count,
    }
}

/// The mode line on the sidebar account row: the login in use, then what it
/// cannot do.
fn account_mode_status(mode: LoginMethod, can_follow: bool) -> &'static str {
    match (mode, can_follow) {
        (LoginMethod::Pairing, true) => "Pairing code · no 2K",
        (LoginMethod::Pairing, false) => "Pairing code · no followed channels",
        (LoginMethod::Token, true) => "Session token · 2K playback",
        (LoginMethod::Token, false) => "Session token · no followed channels",
    }
}

/// The account caption in settings. A pairing login also carries the join year
/// and follow count; a session token names the playback it unlocks and the
/// followed list it cannot load.
fn account_mode_caption(
    mode: LoginMethod,
    can_follow: bool,
    created_at: &str,
    followed: usize,
) -> String {
    match (mode, can_follow) {
        (LoginMethod::Pairing, true) => {
            format!("Pairing code · {}", account_caption(created_at, followed))
        }
        (LoginMethod::Token, false) => {
            "Session token · 2K playback · no followed channels".to_string()
        }
        (mode, can_follow) => account_mode_status(mode, can_follow).to_string(),
    }
}

fn profile_year(created_at: &str) -> Option<u16> {
    let year = created_at.get(0..4)?.parse::<u16>().ok()?;
    (2000..=2100).contains(&year).then_some(year)
}

/// A failed sign-in must not leave a remembered name looking current. A failed
/// switch while still signed in keeps the account that is actually active.
fn login_failure_forgets_identity(signed_in: bool, from_modal: bool) -> bool {
    from_modal && !signed_in
}

/// The echo a rejection notice retires. Twitch sends no message id with these
/// notices, so send order is the only match: notices answer sends in order, so
/// the refused message is the oldest echo still pending. Accepted sends leave
/// no reply and stay in the tail until evicted, so a send older than the
/// refused one can be retired instead; Twitch offers no better handle.
fn take_rejected_echo(pending: &mut VecDeque<String>) -> Option<String> {
    pending.pop_front()
}

/// Twitch sends a `NOTICE` for room state as well as for a refused message.
/// Only these ids mean the local echo must come off the screen. The list is
/// Twitch's NOTICE reference: the `msg_` ids that refuse a send.
fn rejected_send_notice(id: &str) -> bool {
    matches!(
        id,
        "msg_banned"
            | "msg_bad_characters"
            | "msg_channel_blocked"
            | "msg_channel_suspended"
            | "msg_duplicate"
            | "msg_emoteonly"
            | "msg_followersonly"
            | "msg_followersonly_followed"
            | "msg_followersonly_zero"
            | "msg_r9k"
            | "msg_ratelimit"
            | "msg_rejected"
            | "msg_rejected_mandatory"
            | "msg_requires_verified_phone_number"
            | "msg_slowmode"
            | "msg_subsonly"
            | "msg_suspended"
            | "msg_timedout"
            | "msg_verified_email"
    )
}

/// The position a transport nudge seeks to. A live edge has no length to
/// clamp against, so a nudge there does nothing.
fn seek_target(position: f64, delta: f64, duration: f64) -> Option<f64> {
    if duration <= 0.0 {
        return None;
    }
    Some((position + delta).clamp(0.0, duration))
}

/// The DVR offset after one step back, or None when the proxy window cannot
/// step back yet or the rewind cap is reached.
fn live_seek_target(seekable: bool, behind: Option<f64>, window_seconds: f64) -> Option<f64> {
    if !seekable {
        return None;
    }
    let behind = behind.unwrap_or(0.0);
    if behind >= MAX_REWIND_SECONDS {
        return None;
    }
    Some(
        (behind + 10.0)
            .min(MAX_REWIND_SECONDS)
            .min(window_seconds.max(0.0)),
    )
}

/// A jump of more than a few seconds is a seek, so the replay restarts from
/// the new position instead of following its queue.
fn replay_needs_reset(started: bool, position: f64, last_position: f64) -> bool {
    !started || (position - last_position).abs() > REPLAY_SEEK_THRESHOLD
}

/// A page request is refused while one is in flight, and after the replay has
/// run out of comments.
fn replay_fetch_allowed(fetching: bool, exhausted: bool) -> bool {
    !fetching && !exhausted
}

/// What a failed replay page does next.
#[derive(Debug, PartialEq, Eq)]
enum ReplayRetry {
    StepBack,
    Retry,
    SkipAhead,
    Stop,
}

/// A failure at the very end of a VOD can come from Twitch rejecting that
/// exact offset, so a fresh failure there steps back once before the replay
/// treats the end as the end. Elsewhere it retries twice, then skips a minute.
fn replay_retry(errors: u8, at_start: bool, last_offset: f64, near_end: bool) -> ReplayRetry {
    if near_end {
        if errors == 0 && at_start && last_offset > 60.0 {
            ReplayRetry::StepBack
        } else {
            ReplayRetry::Stop
        }
    } else if errors < 2 {
        ReplayRetry::Retry
    } else {
        ReplayRetry::SkipAhead
    }
}

/// The saved position to resume a VOD at, or None to start from the beginning.
/// The first ten seconds are still the start, and the last thirty count as
/// finished, so neither asks a question.
fn resume_position(length_seconds: u64, saved: Option<f64>, enabled: bool) -> Option<f64> {
    if !enabled {
        return None;
    }
    let position = saved?;
    if !position.is_finite() || position < VOD_RESUME_LEADING_SECONDS {
        return None;
    }

    let duration = length_seconds as f64;
    if duration > 0.0 && position >= duration - VOD_RESUME_TRAILING_SECONDS {
        return None;
    }

    Some(position.min((duration - 1.0).max(0.0)))
}

/// The thumbnail request for one row. Only the rows the list builds reach
/// this, so an archive's hundred thumbnails became the visible handful.
fn vod_thumbnail_request(vod: &Vod) -> Option<(String, String)> {
    (!vod.thumbnail_url.is_empty()).then(|| (format!("vod:{}", vod.id), vod.thumbnail_url.clone()))
}

fn vod_from_history(entry: &VodHistoryEntry) -> Vod {
    Vod {
        id: entry.id.clone(),
        title: entry.title.clone(),
        length_seconds: entry.length_seconds,
        published_at: entry.published_at.clone(),
        thumbnail_url: entry.thumbnail_url.clone(),
        game: entry.game.clone(),
    }
}

/// Move a started VOD to the front, keeping one row per video and the list bounded.
fn remember_vod(history: &mut Vec<VodHistoryEntry>, entry: VodHistoryEntry) {
    history.retain(|existing| existing.id != entry.id);
    history.insert(0, entry);
    history.truncate(VOD_HISTORY_LIMIT);
}

/// End of the muted stretch the position falls inside. Twitch can split one
/// stretch into touching ranges, so the loop extends to the end of the whole
/// stretch and one seek leaves it. The tail guard keeps a seek that lands just
/// past a range from being treated as a new entry.
fn muted_end_after(segments: &[MutedSegment], position: f64) -> Option<f64> {
    let mut end: Option<f64> = None;
    for segment in segments {
        let segment_end = segment.offset + segment.duration;
        if position >= segment.offset && position < segment_end - 0.25 {
            end = Some(end.map_or(segment_end, |end| end.max(segment_end)));
        }
    }
    let mut end = end?;

    loop {
        let mut extended = end;
        for segment in segments {
            let segment_end = segment.offset + segment.duration;
            if segment.offset <= end + 0.25 && segment_end > extended {
                extended = segment_end;
            }
        }
        if extended == end {
            break;
        }
        end = extended;
    }

    Some(end)
}

/// True while the position is inside a muted segment.
fn muted_at(segments: &[MutedSegment], position: f64) -> bool {
    segments.iter().any(|segment| {
        let end = segment.offset + segment.duration;
        position >= segment.offset && position < end
    })
}

#[derive(Clone, Copy)]
enum CaptionIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl CaptionIcon {
    fn path(self) -> &'static str {
        match self {
            Self::Minimize => icons::CAPTION_MINIMIZE,
            Self::Maximize => icons::CAPTION_MAXIMIZE,
            Self::Restore => icons::CAPTION_RESTORE,
            Self::Close => icons::CAPTION_CLOSE,
        }
    }
}

/// A 1x SVG tinted by GPUI. The SVG assets keep their strokes in currentColor
/// so the same file works for every control state.
fn icon_svg(path: &'static str, color: u32, size: f32) -> Svg {
    svg()
        .path(path)
        .flex_none()
        .w(px(size))
        .h(px(size))
        .text_color(rgb(color))
}

/// A 46x32 caption button like the Windows one. Its glyph paints in the 14px
/// `CAPTION_SIZE` box instead of the shared 24px view box the other icons use:
/// in that box the square shrank to a rounded 10.5px outline and the X to a
/// 6.1px hairline.
fn window_control(icon: CaptionIcon, danger: bool) -> Div {
    div()
        .flex_none()
        .w(px(46.0))
        .h(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .hover(move |style| style.bg(rgb(if danger { DANGER } else { RAISED })))
        .child(icon_svg(icon.path(), TEXT, icons::CAPTION_SIZE))
}

/// The mark and the name decode to twice the height the top bar draws them
/// at, which keeps them crisp on a 2x display without the 2x source size.
const BRAND_MARK_HEIGHT: f32 = 26.0;
const BRAND_WORDMARK_HEIGHT: f32 = 15.0;
const BRAND_MARK_PNG: &[u8] = include_bytes!("../../../assets/LOGO.png");
const BRAND_WORDMARK_PNG: &[u8] = include_bytes!("../../../assets/APP NAME.png");

/// Decode one brand PNG at its drawn size. Filtering here keeps the GPU
/// from sampling an 851px-wide texture down to a 32px mark.
fn brand_image(bytes: &[u8], height: f32) -> Result<Arc<RenderImage>, String> {
    let source = image::load_from_memory(bytes)
        .map_err(|err| err.to_string())?
        .to_rgba8();
    let scaled_height = (height * 2.0).round() as u32;
    let scaled_width =
        (source.width() as f32 * scaled_height as f32 / source.height() as f32).round() as u32;
    // A box filter over a 26x downscale stays clean and is far cheaper to
    // compute at startup than a windowed filter.
    let scaled = image::imageops::thumbnail(&source, scaled_width, scaled_height);

    Ok(crate::image_decode::bgra_image(smallvec::smallvec![
        image::Frame::new(scaled),
    ]))
}

/// Draw a decoded brand asset at a fixed height with its own aspect ratio.
fn brand_art(image: Option<&Arc<RenderImage>>, height: f32) -> Div {
    let art = div().flex_none().h(px(height)).flex().items_center();

    match image {
        Some(image) => {
            let size = image.size(0);
            let source_width = size.width.0 as f32;
            let source_height = size.height.0 as f32;
            art.child(
                img(ImageSource::Render(image.clone()))
                    .w(px(source_width / source_height * height))
                    .h(px(height))
                    .object_fit(ObjectFit::Contain),
            )
        }
        None => art,
    }
}

/// A quiet action button for the channel bar. Active actions get the warmer
/// fill, so a toggle's state reads without a second colour.
fn bar_button(label: impl Into<SharedString>, active: bool) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.0))
        .px(px(11.0))
        .rounded(px(4.0))
        .border_1()
        // A secondary button is a control boundary, not a divider: EDGE clears
        // 3:1 on the panel and raised rows, where BORDER reads at 1.3:1.
        .border_color(rgb(EDGE))
        .bg(rgb(if active { SELECTED } else { PANEL }))
        .text_size(px(11.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(if active { TEXT } else { MUTED }))
        .hover(|style| style.bg(rgb(RAISED)).text_color(rgb(TEXT)))
        .child(label.into())
}

fn player_control() -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.0))
        .rounded(px(4.0))
        .bg(rgb(RAISED))
        .text_size(px(11.0))
        .text_color(rgb(TEXT))
        .hover(|style| style.bg(rgb(HOVER)))
}

fn player_button(label: impl Into<SharedString>) -> Div {
    player_control().px(px(6.0)).child(label.into())
}

fn player_icon_button(path: &'static str) -> Div {
    player_control()
        .w(px(28.0))
        .child(icon_svg(path, TEXT, 15.0))
}

fn player_icon_label_button(path: &'static str, label: &'static str) -> Div {
    player_control()
        .gap(px(4.0))
        .px(px(6.0))
        .child(icon_svg(path, TEXT, 14.0))
        .child(label)
}

/// The player volume track. A click takes keyboard focus, so Home and End
/// reach the ends of the range through `set_volume`.
fn volume_slider(
    shown_volume: f32,
    focus: FocusHandle,
    root: FocusHandle,
    cx: &mut Context<SpectateApp>,
) -> Stateful<Div> {
    let track = focus.clone();
    let press = focus.clone();
    let return_to = root;
    let volume_fraction = volume_slider_fraction(shown_volume);
    let volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
    let volume_down = volume_bounds.clone();
    let volume_move = volume_bounds.clone();
    let volume_measure = volume_bounds;

    div()
        .id("volume-slider")
        .track_focus(&track)
        .focus(focus::style)
        .on_mouse_up_out(MouseButton::Left, move |_, window, _| {
            if press.is_focused(window) {
                return_to.focus(window);
            }
        })
        .relative()
        .flex_none()
        .w(px(VOLUME_TRACK_WIDTH))
        .h(px(24.0))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                focus.focus(window);
                if let Some(bounds) = volume_down.get() {
                    this.set_volume(
                        volume_at(
                            f32::from(event.position.x),
                            f32::from(bounds.origin.x),
                            f32::from(bounds.size.width),
                        ),
                        cx,
                    );
                }
            }),
        )
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            if event.dragging()
                && let Some(bounds) = volume_move.get()
            {
                this.set_volume(
                    volume_at(
                        f32::from(event.position.x),
                        f32::from(bounds.origin.x),
                        f32::from(bounds.size.width),
                    ),
                    cx,
                );
            }
        }))
        .child(
            div()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .top(px(10.0))
                .h(px(4.0))
                .rounded(px(2.0))
                .bg(rgb(TRACK)),
        )
        .child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(10.0))
                .h(px(4.0))
                .w(px(VOLUME_TRACK_WIDTH * volume_fraction))
                .rounded(px(2.0))
                .bg(rgb(TEXT)),
        )
        .child(
            div()
                .absolute()
                .left(px((VOLUME_TRACK_WIDTH * volume_fraction - 5.0).max(0.0)))
                .top(px(7.0))
                .w(px(10.0))
                .h(px(10.0))
                .rounded(px(5.0))
                .bg(rgb(TEXT)),
        )
        .child(
            canvas(
                move |bounds, _, _| {
                    volume_measure.set(Some(bounds));
                    bounds
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SettingsSlider {
    ChatText,
    ChatWidth,
}

/// A setting whose default is fixed and documented in the store, and so a row
/// that can offer a way back to it. HLS proxy is deliberately absent: its
/// default follows the build profile, so there is no one value a reset could
/// restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingReset {
    ChatText,
    ChatWidth,
    ChatTimestamps,
    HardwareDecode,
}

impl SettingReset {
    /// Whether applying this reset would change the stored settings. A reset
    /// that would change nothing is drawn inert and stays out of the tab
    /// order.
    fn changes(self, settings: &Settings) -> bool {
        match self {
            SettingReset::ChatText => {
                (settings.chat_density - DEFAULT_CHAT_SCALE).abs() > f32::EPSILON
            }
            SettingReset::ChatWidth => {
                settings.chat_width.is_finite()
                    && (settings.chat_width - DEFAULT_CHAT_WIDTH).abs() >= 0.5
            }
            SettingReset::ChatTimestamps => settings.chat_timestamps != DEFAULT_CHAT_TIMESTAMPS,
            SettingReset::HardwareDecode => settings.hardware_decode != DEFAULT_HARDWARE_DECODE,
        }
    }

    /// Write the documented default, touching only this field. The half-pixel
    /// width tolerance matches the setter, so the row counts as unchanged at
    /// the same point the setter would drop the write.
    fn apply(self, settings: &mut Settings) {
        match self {
            SettingReset::ChatText => settings.chat_density = DEFAULT_CHAT_SCALE,
            SettingReset::ChatWidth => settings.chat_width = DEFAULT_CHAT_WIDTH,
            SettingReset::ChatTimestamps => settings.chat_timestamps = DEFAULT_CHAT_TIMESTAMPS,
            SettingReset::HardwareDecode => settings.hardware_decode = DEFAULT_HARDWARE_DECODE,
        }
    }

    /// The id the control carries in the element tree, so the press state and
    /// the keyboard ring always name the same button.
    fn id(self) -> &'static str {
        match self {
            SettingReset::ChatText => "settings-reset-chat-text",
            SettingReset::ChatWidth => "settings-reset-chat-width",
            SettingReset::ChatTimestamps => "settings-reset-chat-timestamps",
            SettingReset::HardwareDecode => "settings-reset-hardware",
        }
    }
}

/// A press on a reset button, and only that: the button it landed on. Nothing
/// is written from this state, so all it can do is colour that one control
/// while the button is held, and it ends with the button wherever the release
/// lands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ResetPress(Option<SettingReset>);

impl ResetPress {
    fn start(reset: SettingReset) -> Self {
        Self(Some(reset))
    }

    fn is_on(self, reset: SettingReset) -> bool {
        self.0 == Some(reset)
    }

    /// The press a pointer event leaves behind. `held` is whether the left
    /// button is down: with the button up no press survives, whether the
    /// release landed on the control, beside it, or outside the window.
    fn after_pointer(self, held: bool) -> Self {
        if held { self } else { Self(None) }
    }
}

/// The panel width as a slider position across the supported range.
fn chat_width_fraction(width: f32) -> f32 {
    ((width - MIN_CHAT_WIDTH) / (MAX_CHAT_WIDTH - MIN_CHAT_WIDTH)).clamp(0.0, 1.0)
}

fn chat_width_from_fraction(fraction: f32) -> f32 {
    if !fraction.is_finite() {
        return DEFAULT_CHAT_WIDTH;
    }
    let width = MIN_CHAT_WIDTH + fraction.clamp(0.0, 1.0) * (MAX_CHAT_WIDTH - MIN_CHAT_WIDTH);
    width.round()
}

/// One keyboard move on a settings slider: a step in the direction the key
/// names, or a jump to an end of the range.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SliderAction {
    Step { forward: bool, large: bool },
    Min,
    Max,
}

/// How far one keyboard press moves a slider, in the units its row reads. The
/// pointer commits whole pixels: its 52px text track spans six sizes, so one
/// text pixel is already the smallest move the row can show, and its 72px
/// width track spans 180px, so one track pixel is about 2.5px. A plain step is
/// one text pixel and two track pixels of width; Shift takes two text pixels,
/// a third of that range, and eight track pixels.
fn slider_step(kind: SettingsSlider, large: bool) -> f32 {
    match (kind, large) {
        (SettingsSlider::ChatText, false) => 1.0,
        (SettingsSlider::ChatText, true) => 2.0,
        (SettingsSlider::ChatWidth, false) => 5.0,
        (SettingsSlider::ChatWidth, true) => 20.0,
    }
}

/// The move a key asks for on a slider, or None for a key that moves nothing.
fn slider_action(key: &str, large: bool) -> Option<SliderAction> {
    match key {
        "left" => Some(SliderAction::Step {
            forward: false,
            large,
        }),
        "right" => Some(SliderAction::Step {
            forward: true,
            large,
        }),
        "home" => Some(SliderAction::Min),
        "end" => Some(SliderAction::Max),
        _ => None,
    }
}

/// The slider a key moves, and that move. A key reaches only the slider that
/// holds focus, so Home and End on any other row do nothing.
fn slider_key_move(
    focused: Option<SettingsSlider>,
    key: &str,
    large: bool,
) -> Option<(SettingsSlider, SliderAction)> {
    Some((focused?, slider_action(key, large)?))
}

/// The value a keyboard press asks for, in the units its row reads. A stored
/// value from an older build can sit off a whole pixel, so a step starts from
/// the rounded number the row shows.
fn slider_key_value(kind: SettingsSlider, settings: &Settings, action: SliderAction) -> f32 {
    let (current, min, max) = match kind {
        SettingsSlider::ChatText => (
            ChatDensity::new(settings.chat_density).scale(),
            MIN_CHAT_SCALE,
            MAX_CHAT_SCALE,
        ),
        SettingsSlider::ChatWidth => (settings.chat_width, MIN_CHAT_WIDTH, MAX_CHAT_WIDTH),
    };
    let current = current.round().clamp(min, max);
    match action {
        SliderAction::Min => min,
        SliderAction::Max => max,
        SliderAction::Step { forward, large } => {
            let step = slider_step(kind, large);
            let value = if forward {
                current + step
            } else {
                current - step
            };
            value.clamp(min, max)
        }
    }
}

/// The slider position a keyboard press asks for, in the same 0 to 1 the
/// pointer produces, so a key and a drag share `slider_edit` as their one
/// writer.
fn slider_key_fraction(kind: SettingsSlider, settings: &Settings, action: SliderAction) -> f32 {
    let value = slider_key_value(kind, settings, action);
    match kind {
        SettingsSlider::ChatText => ChatDensity::new(value).fraction(),
        SettingsSlider::ChatWidth => chat_width_fraction(value),
    }
}

/// Whether a pointer move may move this slider. The drag must have started on
/// the same control: gpui reports a held left button for the whole window, so
/// `dragging()` alone would let a press that began on the label or the reset
/// write a value once the pointer passed over the track.
fn slider_accepts_drag(drag: Option<SettingsSlider>, kind: SettingsSlider) -> bool {
    drag == Some(kind)
}

/// What a pointer report says about a held slider press. A press names its
/// slider, a move keeps it, and a release ends it. The press decides which
/// slider a move may write, so every way a press can end lives in this table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SliderPointer {
    Press(SettingsSlider),
    Move,
    Release,
}

/// The held slider after one pointer report. A move never changes the slider,
/// so a drag that started on one track cannot move the other.
fn next_slider_drag(
    held: Option<SettingsSlider>,
    pointer: SliderPointer,
) -> Option<SettingsSlider> {
    match pointer {
        SliderPointer::Press(kind) => Some(kind),
        SliderPointer::Move => held,
        SliderPointer::Release => None,
    }
}

/// Whether the pointer is over the window's client area. `window.bounds()` is
/// in screen space, so the size is the only part that compares with the
/// pointer, which is already relative to the window.
fn pointer_over_window(x: f32, y: f32, width: f32, height: f32) -> bool {
    x >= 0.0 && y >= 0.0 && x <= width && y <= height
}

/// The one setting a slider writes, already converted from its position. The
/// click and drag paths on every slider go through this, so a control can only
/// move the field it names.
#[derive(Clone, Copy, PartialEq)]
enum SliderEdit {
    ChatText(f32),
    ChatWidth(f32),
}

fn slider_edit(kind: SettingsSlider, fraction: f32) -> SliderEdit {
    match kind {
        // The row reads in whole pixels, so the slider commits whole pixels:
        // the readout, the stored value, and the text rendered in chat are the
        // same number, and a reset is offered only when that number differs.
        SettingsSlider::ChatText => {
            SliderEdit::ChatText(ChatDensity::from_fraction(fraction).scale().round())
        }
        SettingsSlider::ChatWidth => SliderEdit::ChatWidth(chat_width_from_fraction(fraction)),
    }
}

fn apply_slider_edit(settings: &mut Settings, edit: SliderEdit) {
    match edit {
        SliderEdit::ChatText(scale) => settings.chat_density = scale,
        SliderEdit::ChatWidth(width) => settings.chat_width = width,
    }
}

fn apply_settings_slider(
    this: &mut SpectateApp,
    kind: SettingsSlider,
    fraction: f32,
    cx: &mut Context<SpectateApp>,
) {
    match slider_edit(kind, fraction) {
        SliderEdit::ChatText(scale) => this.set_chat_density(ChatDensity::new(scale), cx),
        SliderEdit::ChatWidth(width) => this.set_chat_width(width, cx),
    }
}

fn settings_slider(
    kind: SettingsSlider,
    fraction: f32,
    track_width: f32,
    cx: &mut Context<SpectateApp>,
) -> Stateful<Div> {
    let fraction = fraction.clamp(0.0, 1.0);
    let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
    let down = bounds.clone();
    let moved = bounds.clone();
    let measure = bounds;

    div()
        .id(match kind {
            SettingsSlider::ChatText => "settings-text-slider",
            SettingsSlider::ChatWidth => "settings-width-slider",
        })
        .relative()
        .flex_none()
        .w(px(track_width))
        .h(px(24.0))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                // This press owns the slider until the button comes back up,
                // so a press that started anywhere else can never write here.
                this.track_settings_slider(SliderPointer::Press(kind), cx);
                if let Some(bounds) = down.get() {
                    apply_settings_slider(
                        this,
                        kind,
                        seek_fraction(
                            f32::from(event.position.x),
                            f32::from(bounds.origin.x),
                            f32::from(bounds.size.width),
                        ),
                        cx,
                    );
                }
            }),
        )
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            if !event.dragging() {
                // The button is already up, so the press is over even if its
                // release arrived somewhere this widget could not see.
                this.end_settings_slider_drag(cx);
                return;
            }
            // A move with the button down keeps the press on its slider.
            this.track_settings_slider(SliderPointer::Move, cx);
            if !slider_accepts_drag(this.settings_slider_drag, kind) {
                return;
            }
            if let Some(bounds) = moved.get() {
                apply_settings_slider(
                    this,
                    kind,
                    seek_fraction(
                        f32::from(event.position.x),
                        f32::from(bounds.origin.x),
                        f32::from(bounds.size.width),
                    ),
                    cx,
                );
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                this.end_settings_slider_drag(cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, window, cx| {
                this.end_settings_slider_drag_off_track(window, cx);
            }),
        )
        .child(
            div()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .top(px(10.0))
                .h(px(4.0))
                .rounded(px(2.0))
                .bg(rgb(TRACK)),
        )
        .child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(10.0))
                .h(px(4.0))
                .w(px(track_width * fraction))
                .rounded(px(2.0))
                .bg(rgb(TEXT)),
        )
        .child(
            div()
                .absolute()
                .left(px((track_width * fraction - 5.0).max(0.0)))
                .top(px(7.0))
                .w(px(10.0))
                .h(px(10.0))
                .rounded(px(5.0))
                .bg(rgb(TEXT)),
        )
        .child(
            canvas(
                move |bounds, _, _| {
                    measure.set(Some(bounds));
                    bounds
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
}

fn volume_icon(volume: f32, muted: bool) -> &'static str {
    if muted || volume <= 0.0 {
        icons::SOUND_OFF
    } else if volume <= 35.0 {
        icons::SOUND_MIN
    } else if volume <= 75.0 {
        icons::SOUND_LOW
    } else {
        icons::SOUND_HIGH
    }
}

fn volume_slider_fraction(volume: f32) -> f32 {
    (volume.clamp(0.0, VOLUME_MAX) / VOLUME_MAX).clamp(0.0, 1.0)
}

fn volume_at(pointer_x: f32, track_left: f32, track_width: f32) -> f32 {
    (seek_fraction(pointer_x, track_left, track_width) * VOLUME_MAX).round()
}

/// The volume a Home or End press asks for. Only the two ends move: any other
/// key leaves the volume where it is.
fn volume_end(key: &str) -> Option<f32> {
    match key {
        "home" => Some(0.0),
        "end" => Some(VOLUME_MAX),
        _ => None,
    }
}

/// Mark the settings for the debounced writer. Nothing here reaches the disk:
/// a store save serializes the settings, writes a temp file, fsyncs it, and
/// renames it.
fn mark_settings_dirty(dirty: &mut bool, dirty_at: &mut Instant) {
    *dirty = true;
    *dirty_at = Instant::now();
}

fn settings_save_due(dirty: bool, saving: bool, idle: Duration, delay: Duration) -> bool {
    dirty && !saving && idle >= delay
}

fn channel_validation_message(input: &str) -> Option<&'static str> {
    let count = input.chars().count();
    if count > CHANNEL_MAX_LEN {
        Some("Channel names are at most 25 characters. Use a shorter one.")
    } else if input
        .chars()
        .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'))
    {
        Some(
            "A channel name uses only letters, numbers, and underscores. Remove any other character.",
        )
    } else {
        None
    }
}

fn sanitize_channel_text(raw: &str) -> (String, bool) {
    let mut cleaned = String::new();
    let mut dropped = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if cleaned.len() < CHANNEL_MAX_LEN {
                cleaned.push(ch.to_ascii_lowercase());
            } else {
                dropped = true;
            }
        } else if !ch.is_whitespace() && ch != '#' {
            dropped = true;
        }
    }
    (cleaned, dropped)
}

/// Twitch path segments that address a site page, not a channel login. A link
/// that opens with one of these has no channel to paste.
const TWITCH_PAGE_SEGMENTS: [&str; 16] = [
    "activate",
    "clip",
    "clips",
    "directory",
    "downloads",
    "drops",
    "following",
    "friends",
    "inventory",
    "login",
    "search",
    "settings",
    "signup",
    "subscriptions",
    "videos",
    "wallet",
];

fn channel_from_clipboard(raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    // A link host is not part of the channel, and only the first path segment
    // after it can be the login. Everything later is a page on the channel.
    let (path, is_link) = match trimmed.split_once("twitch.tv") {
        Some((_, rest)) => (rest.trim_start_matches('/'), true),
        None => (trimmed, false),
    };
    let candidate = path
        .trim_start_matches('#')
        .split(['/', '?', '#', ' ', '\n', '\r', '\t'])
        .next()
        .unwrap_or_default();
    if is_link && TWITCH_PAGE_SEGMENTS.contains(&candidate.to_ascii_lowercase().as_str()) {
        return (String::new(), false);
    }
    sanitize_channel_text(candidate)
}

/// Keep a seek inside the loaded file. A scrub release and a saved playhead use
/// the same bound, so a resume can never ask for a spot the bar cannot reach.
fn clamp_seek_target(target: f64, duration: f64) -> f64 {
    target.clamp(0.0, duration.max(0.0))
}

fn seek_fraction(pointer_x: f32, track_left: f32, track_width: f32) -> f32 {
    if track_width <= 0.0 {
        return 0.0;
    }
    ((pointer_x - track_left) / track_width).clamp(0.0, 1.0)
}

/// Character range a pointer drag selects, including both end characters and
/// clamped so a drag past either edge is still a valid range.
fn drag_selection(origin: usize, hovered: usize, count: usize) -> (usize, usize) {
    if hovered >= origin {
        (origin.min(count), (hovered + 1).min(count))
    } else {
        (hovered.min(count), (origin + 1).min(count))
    }
}

/// The panel layout is the rail only after a collapse has finished. While the
/// width transition is running, the expanded layout stays put inside the clip.
fn should_lay_out_rail(target_is_rail: bool, animating: bool) -> bool {
    target_is_rail && !animating
}

/// Live always has chat; a VOD only when replay is on, and never while the
/// archive list owns the column.
fn chat_available_for(vods_open: bool, current_vod: bool, vod_chat: bool) -> bool {
    !vods_open && (!current_vod || vod_chat)
}

/// Fullscreen reserves a right column for chat, but not for the archive list.
fn fullscreen_chat_column(fullscreen: bool, vods_open: bool, vods_animating: bool) -> bool {
    fullscreen && !vods_open && !vods_animating
}

/// A preview opens on a move without a button, or while dragging the seek track.
/// An unrelated drag must not open it on the way past.
fn scrub_preview_on_move(dragging: bool, seeking: bool) -> bool {
    !dragging || seeking
}

/// Keep the full labelled row while it fits, then shorten labels, then drop
/// the VOD options, and finally drop labels on the narrowest video pane. The
/// tiers overlap the measured widths so no control is clipped at a boundary.
fn player_bar_layout(pane_width: f32) -> PlayerBarLayout {
    if pane_width >= PLAYER_BAR_FULL_WIDTH {
        PlayerBarLayout::Full
    } else if pane_width >= PLAYER_BAR_SHORT_WIDTH {
        PlayerBarLayout::Short
    } else if pane_width >= PLAYER_BAR_COMPACT_WIDTH {
        PlayerBarLayout::Compact
    } else {
        PlayerBarLayout::Tiny
    }
}

/// The channel bar's VOD actions and viewer block follow the video pane, not the
/// whole window, so a wide window with chat open still leaves the title room.
fn channel_bar_is_compact(pane_width: f32) -> bool {
    pane_width < CHANNEL_BAR_COMPACT_WIDTH
}

/// The compact channel bar shortens the chat toggle before the title does.
fn channel_chat_label(compact: bool, visible: bool) -> &'static str {
    if compact {
        "Chat"
    } else if visible {
        "Hide chat"
    } else {
        "Show chat"
    }
}

/// Fullscreen uses the player-bar toggle instead of the normal chat state.
fn chat_visible_in(fullscreen: bool, fullscreen_chat: bool, normal: bool) -> bool {
    if fullscreen { fullscreen_chat } else { normal }
}

/// Follow only at the bottom. GPUI's bottom alignment models the pinned state
/// as a logical top at the item count.
fn chat_is_at_bottom(top_item: usize, item_count: usize) -> bool {
    item_count == 0 || top_item >= item_count
}

/// Pick the frame for one animated emote from the app's single clock. Every
/// copy of the emote sees the same phase, and a slow paint skips frames
/// instead of accumulating a per-element delay.
fn animated_frame(
    elapsed: Duration,
    frame_count: usize,
    total: Duration,
    mut delay: impl FnMut(usize) -> Duration,
) -> usize {
    if frame_count <= 1 {
        return 0;
    }
    if total.is_zero() {
        return 0;
    }

    let mut phase = elapsed.as_nanos() % total.as_nanos();
    for index in 0..frame_count {
        let frame = delay(index).as_nanos();
        if phase < frame {
            return index;
        }
        phase -= frame;
    }
    frame_count - 1
}

/// The time until the frame at `index` ends and the next one shows, or None
/// when the image never changes. A zero length frame would otherwise ask for
/// another wake in a loop, so it waits a millisecond, below a display frame.
fn next_frame_delay(
    elapsed: Duration,
    frame_count: usize,
    total: Duration,
    index: usize,
    mut delay: impl FnMut(usize) -> Duration,
) -> Option<Duration> {
    if frame_count <= 1 || total.is_zero() || index >= frame_count {
        return None;
    }

    let offset = elapsed.as_nanos() % total.as_nanos();
    let mut start = 0u128;
    for frame in 0..frame_count {
        let span = delay(frame).as_nanos();
        if frame == index {
            let remaining = (start + span).saturating_sub(offset);
            return Some(Duration::from_nanos(remaining.max(1_000_000) as u64));
        }
        start += span;
    }
    None
}

fn frame_delays(image: &RenderImage) -> Duration {
    (0..image.frame_count())
        .map(|index| Duration::from(image.delay(index)))
        .sum()
}

/// The return button counts the messages that arrived while the chat was
/// paused, and names the way back when none have.
fn chat_return_label(unread: u64) -> String {
    match unread {
        0 => "Back to latest".to_string(),
        1 => "1 new message".to_string(),
        count => format!("{count} new messages"),
    }
}

/// The muted range that covers a playback time, if Twitch muted that moment.
fn muted_range_at(segments: &[MutedSegment], time: f64) -> Option<(f64, f64)> {
    segments.iter().find_map(|segment| {
        (time >= segment.offset && time < segment.offset + segment.duration)
            .then_some((segment.offset, segment.offset + segment.duration))
    })
}

/// Live channels lead the list, and a favourite leads its own half: live
/// favourites by viewers, offline favourites in the name order underneath.
fn sort_followed_channels(favorites: &BTreeSet<String>, followed: &mut [FollowedChannel]) {
    followed.sort_by(|a, b| {
        let a_favorite = favorites.contains(&spectate_store::channel_key(&a.login));
        let b_favorite = favorites.contains(&spectate_store::channel_key(&b.login));
        b.live
            .cmp(&a.live)
            .then_with(|| b_favorite.cmp(&a_favorite))
            .then_with(|| {
                if a.live {
                    b.viewers.cmp(&a.viewers)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// The logins that are live in this list, as the transition set compares them.
fn live_logins(followed: &[FollowedChannel]) -> BTreeSet<String> {
    followed
        .iter()
        .filter(|channel| channel.live)
        .map(|channel| channel.login.clone())
        .collect()
}

/// One row of the followed list. The uniform list renders only the visible rows,
/// so a long follow list no longer lays out every row on each frame.
fn follow_row(
    channel: &FollowedChannel,
    active: bool,
    favorite: bool,
    focused: bool,
    image: Option<Arc<RenderImage>>,
    collapsed: bool,
    cx: &mut Context<SpectateApp>,
) -> Stateful<Div> {
    let detail = if channel.live {
        channel.game.clone().unwrap_or_else(|| "Live".to_string())
    } else {
        "Offline".to_string()
    };
    let login = channel.login.clone();
    let live = channel.live;
    if collapsed {
        let mut avatar = div().relative().child(
            round_avatar(image, initial(&channel.name), 36.0).opacity(if live { 1.0 } else { 0.4 }),
        );
        if favorite {
            avatar = avatar.child(
                div()
                    .absolute()
                    .top(px(-3.0))
                    .right(px(-3.0))
                    .p(px(1.0))
                    .rounded_full()
                    .bg(rgb(PANEL))
                    .child(icon_svg(icons::STAR, ACCENT_ON_DARK, 12.0)),
            );
        }
        if channel.live {
            avatar = avatar.child(
                div()
                    .absolute()
                    .bottom(px(-2.0))
                    .right(px(-2.0))
                    .w(px(9.0))
                    .h(px(9.0))
                    .rounded(px(4.5))
                    .bg(rgb(LIVE))
                    .border_2()
                    .border_color(rgb(PANEL)),
            );
        }

        let hover_login = channel.login.clone();
        let move_login = hover_login.clone();
        let menu_login = channel.login.clone();
        let menu_name = channel.name.clone();
        let mut button = div()
            .id(SharedString::from(format!("followed-{}", channel.id)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.follow_cursor = Some(menu_login.clone());
                    this.open_follow_menu(
                        &menu_login,
                        &menu_name,
                        f32::from(event.position.y),
                        None,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.follow_focus.focus(window);
                this.follow_cursor = Some(login.clone());
                if live {
                    this.play_followed(login.clone(), cx);
                } else {
                    this.open_vods_for(login.clone(), cx);
                }
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.clear_follow_hover(&hover_login, cx);
                }
            }))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.hover_follow(&move_login, f32::from(event.position.y), cx);
            }))
            .relative()
            .w_full()
            .flex()
            .justify_center()
            .p(px(3.0))
            .rounded(px(6.0))
            .bg(if active { rgb(RAISED) } else { rgb(PANEL) })
            .hover(|style| style.bg(rgb(HOVER)))
            .child(avatar);
        if focused {
            button = button.border_1().border_color(rgb(ACCENT_RING));
        }
        return button;
    }

    let hover_login = channel.login.clone();
    let move_login = hover_login.clone();
    let menu_login = channel.login.clone();
    let menu_name = channel.name.clone();
    let mut row = div()
        .id(SharedString::from(format!("followed-{}", channel.id)))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.follow_cursor = Some(menu_login.clone());
                this.open_follow_menu(
                    &menu_login,
                    &menu_name,
                    f32::from(event.position.y),
                    None,
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.follow_focus.focus(window);
            this.follow_cursor = Some(login.clone());
            if live {
                this.play_followed(login.clone(), cx);
            } else {
                this.open_vods_for(login.clone(), cx);
            }
        }))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if !*hovered {
                this.clear_follow_hover(&hover_login, cx);
            }
        }))
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            this.hover_follow(&move_login, f32::from(event.position.y), cx);
        }))
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(4.0))
        .bg(if active { rgb(RAISED) } else { rgb(PANEL) })
        .hover(|style| style.bg(rgb(HOVER)))
        .child(
            round_avatar(image, initial(&channel.name), 30.0).opacity(if live { 1.0 } else { 0.4 }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.0))
                        .children(favorite.then(|| {
                            div()
                                .flex_none()
                                .child(icon_svg(icons::STAR, ACCENT_ON_DARK, 12.0))
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.0))
                                .text_color(rgb(if live { TEXT } else { DIM }))
                                .font_weight(if live {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .truncate()
                                .child(SharedString::from(channel.name.clone())),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(MUTED))
                        .truncate()
                        .child(SharedString::from(detail)),
                ),
        )
        .child(if live {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(MUTED))
                        .child(SharedString::from(format_viewers(channel.viewers))),
                )
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded(px(3.0))
                        .bg(rgb(LIVE_TEXT)),
                )
        } else {
            div()
                .text_size(px(9.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(DIM))
                .child("VODs")
        });
    if focused {
        row = row.border_1().border_color(rgb(ACCENT_RING));
    }
    row
}

fn follow_card(channel: &FollowedChannel, preview: Option<Arc<RenderImage>>) -> Div {
    let image_height = FOLLOW_CARD_IMAGE_HEIGHT;

    let mut image_area = div()
        .relative()
        .w_full()
        .h(px(image_height))
        .bg(rgb(BG))
        .flex()
        .items_center()
        .justify_center();
    if let Some(image) = preview {
        image_area = image_area
            .child(
                img(ImageSource::Render(image))
                    .w_full()
                    .h_full()
                    .object_fit(ObjectFit::Cover),
            )
            .child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .left(px(6.0))
                    .child(pill("LIVE", LIVE)),
            );
    } else {
        image_area = image_area.child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(DIM))
                .child("Loading preview..."),
        );
    }

    let title = channel
        .title
        .clone()
        .unwrap_or_else(|| channel.name.clone());
    let game = channel
        .game
        .clone()
        .unwrap_or_else(|| "No category".to_string());

    div()
        .w(px(FOLLOW_CARD_WIDTH))
        .h(px(FOLLOW_CARD_HEIGHT))
        .flex()
        .flex_col()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PANEL))
        .overflow_hidden()
        .child(image_area)
        .child(
            div()
                .h(px(FOLLOW_CARD_BODY_HEIGHT))
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .line_clamp(2)
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(MUTED))
                                .child(SharedString::from(game)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .w(px(4.0))
                                        .h(px(4.0))
                                        .rounded(px(2.0))
                                        .bg(rgb(LIVE_TEXT)),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(MUTED))
                                        .child(SharedString::from(format_viewers(channel.viewers))),
                                ),
                        ),
                ),
        )
}

fn pill(label: &'static str, bg: u32) -> Div {
    div()
        .flex_none()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(rgb(bg))
        .text_size(px(8.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(TEXT))
        .child(label)
}

/// A quiet label for partner state and ad breaks, so only LIVE is filled.
fn outline_pill(label: &'static str) -> Div {
    div()
        .flex_none()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(rgb(BORDER))
        .text_size(px(8.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(MUTED))
        .child(label)
}

fn tag_pill(label: String) -> Div {
    div()
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(BG))
        .text_size(px(9.0))
        .text_color(rgb(MUTED))
        .child(SharedString::from(label))
}

/// How opaque the boot splash is. It holds until the first follow refresh lands
/// and then fades, or fades at BOOT_CEILING when that refresh is too slow.
fn splash_amount(elapsed: Duration, ready_at: Option<Duration>) -> f32 {
    // No sooner than BOOT_HOLD, and never later than BOOT_CEILING.
    let fade_start = ready_at
        .map(|ready| ready + BOOT_SETTLE)
        .unwrap_or(BOOT_CEILING)
        .clamp(BOOT_HOLD, BOOT_CEILING);
    if elapsed < fade_start {
        1.0
    } else if elapsed < fade_start + BOOT_FADE {
        let fade = (elapsed - fade_start).as_secs_f32() / BOOT_FADE.as_secs_f32();
        (1.0 - fade).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Where the splash bar's fill sits in its track, one ping-pong sweep per
/// cycle, so the bar shows the app is still working without a real percent.
fn splash_bar_left(elapsed: Duration) -> f32 {
    let cycle = SPLASH_BAR_CYCLE.as_secs_f32();
    let phase = (elapsed.as_secs_f32() % cycle) / cycle;
    let t = if phase <= 0.5 {
        phase * 2.0
    } else {
        2.0 - phase * 2.0
    };
    (SPLASH_BAR_WIDTH - SPLASH_BAR_FILL) * ease_in_out(t)
}

fn splash_bar(elapsed: Duration) -> impl IntoElement {
    div()
        .w(px(SPLASH_BAR_WIDTH))
        .h(px(SPLASH_BAR_HEIGHT))
        .rounded(px(SPLASH_BAR_HEIGHT / 2.0))
        .bg(rgb(TRACK))
        .relative()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(splash_bar_left(elapsed)))
                .h_full()
                .w(px(SPLASH_BAR_FILL))
                .rounded(px(SPLASH_BAR_HEIGHT / 2.0))
                .bg(rgb(ACCENT)),
        )
}

fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A fast start and a long settle reads as a slide instead of a shove.
fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// One animation clock for panels, chrome, and the video margins.
fn slide_amount(started: Instant, from: f32, to: f32, duration: Duration) -> (f32, bool) {
    let t = (started.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.0);
    if t >= 1.0 {
        return (to, true);
    }
    (from + (to - from) * ease_out_cubic(t), false)
}

fn format_duration(seconds: u64) -> String {
    crate::time_display::format_duration_label(seconds as f64)
}

/// A loaded stream is quiet unless it is the lower-quality ad preview.
fn playback_status(preview: bool) -> SharedString {
    if preview {
        SharedString::from("Low-quality ad preview")
    } else {
        SharedString::default()
    }
}

/// The decoded frame size, once mpv has reported both dimensions.
fn decoded_resolution(stats: &BackendStats) -> Option<String> {
    match (stats.width, stats.height) {
        (Some(width), Some(height)) => Some(format!("{width}x{height}")),
        _ => None,
    }
}

/// Seconds since the Unix epoch, or nothing if the clock is before it.
fn unix_now() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

/// How long a live stream has run, in whole seconds. A start time ahead of
/// the clock, from a skew, clips to zero instead of wrapping.
fn stream_uptime_seconds(info: &StreamMetadata, now: u64) -> Option<u64> {
    if !info.live {
        return None;
    }
    info.started_at.map(|started| now.saturating_sub(started))
}

/// The uptime label. Minutes separate a viewer who joined a short stream
/// from one who joined hour six, and the minutes keep two digits so the line
/// does not change width at nine.
fn format_uptime(seconds: u64) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;
    if hours > 0 {
        format!("{hours}h {:02}m", minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

/// The cursor row after a key press, clamped at both ends so a held arrow
/// stops at the last row instead of wrapping around to the first.
fn next_follow_index(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    let index = match current {
        Some(index) => index.min(last) as isize + delta,
        None if delta < 0 => last as isize,
        None => 0,
    };
    Some(index.clamp(0, last as isize) as usize)
}

fn format_viewers(viewers: u64) -> String {
    if viewers >= 1_000_000 {
        format!("{:.1}M", viewers as f64 / 1_000_000.0)
    } else if viewers >= 1_000 {
        format!("{:.1}K", viewers as f64 / 1_000.0)
    } else {
        viewers.to_string()
    }
}

/// The Audio rendition is the audio-only mode, so its id decides the saved
/// flag the player bar toggle used to own.
fn audio_only_for(variant_id: &str) -> bool {
    variant_id == "audio_only"
}

/// Best rendition first: resolution, then bitrate, with audio last.
fn quality_rank(variant: &Variant) -> (u8, u32, u32) {
    if variant.id == "audio_only" {
        return (0, 0, 0);
    }

    let height = match (variant.resolution, variant.id.as_str()) {
        (Some((_, height)), _) => height,
        (None, "chunked" | "source") => u32::MAX,
        (None, _) => 0,
    };
    (1, height, variant.bitrate_kbps)
}

/// A compact rendition name for the quality chips: `1440p60`, `1080p`, `Audio`.
fn variant_short_label(variant: &Variant) -> String {
    if variant.id == "audio_only" {
        return "Audio".to_string();
    }

    let Some((_, height)) = variant.resolution else {
        return if variant.id == "chunked" || variant.id == "source" {
            "Source".to_string()
        } else {
            variant.id.clone()
        };
    };

    match variant.frame_rate {
        Some(fps) if fps >= 1.0 => format!("{height}p{fps:.0}"),
        _ => format!("{height}p"),
    }
}

/// Playback is anonymous unless a viewer session is stored; the session is
/// what makes Twitch list its 2K renditions.
fn playback_client(auth: Option<AccessToken>, web_login: bool) -> Client {
    // Resolve and VOD sequence replies are small. A stale one should not hold a
    // worker for the full 20 second playback budget.
    match auth {
        Some(token) => Client::for_metadata().with_auth(token, web_login),
        None => Client::for_metadata(),
    }
}

fn is_web_login(client_id: &str) -> bool {
    client_id == spectate_twitch::CLIENT_ID
}

fn variant_label(variant: &Variant) -> String {
    if variant.id == "audio_only" {
        return "Audio only".to_string();
    }

    let mut label = match variant.resolution {
        Some((width, height)) => format!("{width}x{height}"),
        None => variant.id.clone(),
    };
    if let Some(fps) = variant.frame_rate {
        label.push_str(&format!(" / {fps:.0} fps"));
    }
    label.push_str(&format!(" / {} kbps", variant.bitrate_kbps));
    label
}

fn badge_label(name: &str) -> Option<&'static str> {
    match name {
        "broadcaster" => Some("HOST"),
        "moderator" => Some("MOD"),
        "vip" => Some("VIP"),
        "subscriber" => Some("SUB"),
        "turbo" => Some("TURBO"),
        "prime" => Some("PRIME"),
        "staff" => Some("STAFF"),
        "partner" => Some("PARTNER"),
        _ => None,
    }
}

/// How many live ends without a healthy stretch are retried before the
/// stream is reported as stopped.
const LIVE_END_RETRIES: u8 = 5;

/// Count one live end. False means the allowance is spent and the caller
/// shows the error state instead of reconnecting again.
fn next_live_end_attempt(attempts: &mut u8) -> bool {
    if *attempts >= LIVE_END_RETRIES {
        return false;
    }
    *attempts = attempts.saturating_add(1);
    true
}

/// An offline channel or a login with no account is a final answer. The
/// recovery ladder must stop on it: another resolve asks Twitch the same
/// question and gets the same 404.
fn definitive_failure(err: &spectate_twitch::Error) -> bool {
    matches!(
        err,
        spectate_twitch::Error::Offline | spectate_twitch::Error::NotFound
    )
}

/// A healthy stretch, or a manual start, gives the live end retries back.
fn live_end_reset(attempts: &mut u8) {
    *attempts = 0;
}

/// Whether an mpv property change is a live end of file. `eof-reached` is
/// mpv's own signal when `--keep-open` holds the file open, and it never
/// sends `end-file` in that mode. A VOD end and a load in flight do not
/// reconnect: a VOD keeps its own end path, and a load already owns the
/// attempt.
fn live_end_reached(
    name: &str,
    reached: bool,
    vod: bool,
    loading: bool,
    video_ready: bool,
) -> bool {
    !vod && !loading && video_ready && name == "eof-reached" && reached
}

/// The next in-place reload, or none when the allowance is spent: two inside
/// thirty seconds, then the full recovery takes over.
fn next_reload(window: Option<(Instant, u8)>, now: Instant) -> Option<(Instant, u8)> {
    const WINDOW: Duration = Duration::from_secs(30);
    const ATTEMPTS: u8 = 2;

    let (started, attempts) = match window {
        Some((started, attempts)) if now.duration_since(started) <= WINDOW => (started, attempts),
        _ => (now, 0),
    };

    (attempts < ATTEMPTS).then(|| (started, attempts + 1))
}

/// The owner cache is keyed by emote id, so every entry belongs to the channel
/// that fetched it. A channel switch drops the whole cache instead of carrying
/// one channel's lookups into the next.
fn clear_emote_owners(owners: &mut HashMap<String, Option<String>>) {
    owners.clear();
}

/// What an mpv event means for the video host. A file that is loaded has an
/// output window but no frame in it yet, so the host hides; playback restart
/// means the first frame is rendered, so the host can come back. Every other
/// event leaves the host as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostChange {
    Hide,
    Show,
    Keep,
}

fn host_change(event: &Event) -> HostChange {
    match event {
        Event::FileLoaded => HostChange::Hide,
        Event::PlaybackRestart => HostChange::Show,
        _ => HostChange::Keep,
    }
}

/// A unique PNG in the temp folder for the held frame. The process id keeps two
/// Spectate runs apart, the counter two reconnects in the same run.
fn hold_frame_path() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("spectate-hold-{}-{next}.png", std::process::id()))
}

/// The width of the chat column: the Chat panel width row, held inside the
/// column's range. A non-finite value falls back to the layout's own width.
fn chat_column_width(settings: &Settings, fallback: f32) -> f32 {
    if settings.chat_width.is_finite() {
        settings.chat_width.clamp(MIN_CHAT_WIDTH, MAX_CHAT_WIDTH)
    } else {
        fallback
    }
}

/// The options every playback start uses. Hardware decode is the one setting
/// mpv reads before it spawns; the rest are set on the running player.
fn playback_options(path: PathBuf, wid: u64, settings: &Settings) -> MpvOptions {
    let mut options = MpvOptions::new(path);
    options.wid = Some(wid);
    options.hardware_decode = settings.hardware_decode;
    options
}

/// The local HLS proxy runs by default in release builds. A debug build keeps
/// it off unless `SPECTATE_HLS_PROXY=1` or the setting is on. The direct
/// stream is always the fallback.
fn hls_proxy_enabled(settings: &Settings) -> bool {
    settings.hls_proxy
        || (cfg!(debug_assertions)
            && std::env::var("SPECTATE_HLS_PROXY").is_ok_and(|value| value == "1"))
}

/// A top-bar value that can be a public channel search. A URL, a channel path,
/// and a single character stay on Enter, where the resolver accepts them.
fn channel_search_query(input: &str) -> Option<String> {
    let query = input.trim().trim_start_matches('#').trim();
    let chars = query.chars().count();
    if !(2..=40).contains(&chars) {
        return None;
    }
    if query.contains('/') || query.contains("://") || query.chars().any(char::is_control) {
        return None;
    }
    Some(query.to_string())
}

fn mpv_path() -> PathBuf {
    if let Some(path) = std::env::var_os("SPECTATE_MPV") {
        return PathBuf::from(path);
    }

    // An installed shortcut can start in any directory, so prefer the copy
    // beside the executable before the working directory.
    let beside_exe = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("tools/mpv/mpv.exe")));
    if let Some(path) = beside_exe.filter(|path| path.exists()) {
        return path;
    }

    let local = PathBuf::from("tools/mpv/mpv.exe");
    if local.exists() {
        local
    } else {
        PathBuf::from("mpv.exe")
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::chat_style::{MIN_CONTRAST, contrast, unpack};

    /// Every accent variant is a mix of ACCENT, so none of them can drift when
    /// the accent changes. A hand-picked hex for any of them fails here.
    #[test]
    fn accent_variants_are_computed_from_the_accent() {
        assert_eq!(
            super::ACCENT_MUTED,
            super::over(super::ACCENT, super::PANEL, super::ACCENT_WASH)
        );
        assert_eq!(
            super::ACCENT_HOVER,
            super::over(super::ACCENT, super::PANEL, super::ACCENT_HOVER_WASH)
        );
        assert_eq!(
            super::ACCENT_ACTIVE,
            super::over(super::ACCENT, super::PANEL, super::ACCENT_PRESSED_WASH)
        );
        assert_eq!(super::ACCENT_RING, super::accent_on(super::PANEL));
        assert_eq!(super::ACCENT_ON_DARK, super::accent_on(super::BG));
        assert_eq!(super::ACCENT_SELECTION >> 8, super::ACCENT);
        assert_eq!(super::LIVE_TEXT, super::mix(super::LIVE, 0xffffff, 30));
    }

    /// A load that dies inside the healthy window must not reset the retry
    /// ladder, or a resolve-then-drop stream retries every second forever.
    #[test]
    fn a_load_that_dies_immediately_is_not_a_healthy_recovery() {
        assert!(!super::playback_is_healthy(Duration::from_millis(400)));
        assert!(!super::playback_is_healthy(super::HEALTHY_PLAYBACK / 2));
        assert!(super::playback_is_healthy(super::HEALTHY_PLAYBACK));
    }

    /// Accent text and icons clear the normal-text floor on the graphite chrome
    /// and on the bone surface, and bone text clears it on every accent wash.
    #[test]
    fn accent_and_bone_stay_readable_against_each_other() {
        for (label, ink, surface) in [
            (
                "accent on the app background",
                super::ACCENT_ON_DARK,
                super::BG,
            ),
            ("accent on a panel", super::ACCENT_ON_DARK, super::PANEL),
            (
                "accent on a raised panel",
                super::ACCENT_ON_DARK,
                super::RAISED,
            ),
            (
                "the focus ring on a panel",
                super::ACCENT_RING,
                super::PANEL,
            ),
            (
                "the accent on bone",
                super::accent_on(super::TEXT),
                super::TEXT,
            ),
            ("bone on the muted accent", super::TEXT, super::ACCENT_MUTED),
            ("bone on the hover accent", super::TEXT, super::ACCENT_HOVER),
            (
                "bone on the pressed accent",
                super::TEXT,
                super::ACCENT_ACTIVE,
            ),
        ] {
            let ratio = contrast(unpack(ink), unpack(surface));
            assert!(ratio >= MIN_CONTRAST, "{label} is {ratio:.2}:1");
        }
    }

    /// Live and destructive stay red and stay readable, so neither can be swept
    /// onto the accent.
    #[test]
    fn live_and_danger_stay_red() {
        for (label, ink, surface) in [
            ("live text", super::LIVE_TEXT, super::PANEL),
            (
                "live text on the app background",
                super::LIVE_TEXT,
                super::BG,
            ),
            ("the live pill's label", super::TEXT, super::LIVE),
            ("the danger fill's glyph", super::TEXT, super::DANGER),
            ("error text", super::ERROR, super::PANEL),
        ] {
            let ratio = contrast(unpack(ink), unpack(surface));
            assert!(ratio >= MIN_CONTRAST, "{label} is {ratio:.2}:1");
        }
    }

    /// Every foreground the shell paints, on each surface it lands on, at the
    /// floor its job earns: 4.5:1 for text a viewer reads, 3:1 for a mark, a
    /// dot, or a boundary that only has to be seen. The pairs read the same
    /// constants the paint code reads, so a palette change cannot drift below
    /// the floor in silence.
    #[test]
    fn every_painted_pair_clears_its_floor() {
        let check = |label: &str, ink: u32, surface: u32, floor: f32| {
            let ratio = contrast(unpack(ink), unpack(surface));
            assert!(
                ratio >= floor,
                "{label} is {ratio:.2}:1, under {floor:.1}:1"
            );
        };
        let surfaces = [
            ("the app background", super::BG),
            ("a panel", super::PANEL),
            ("a raised panel", super::RAISED),
            ("a hovered row", super::HOVER),
            ("a selected row", super::SELECTED),
            ("an alternate chat row", super::CHAT_ALT),
            ("a mention row", super::MENTION_TINT),
        ];

        // Body text, secondary text, the hint and disabled ramp, and errors,
        // everywhere a row or a panel can paint them.
        for (surface_label, surface) in surfaces {
            for (ink_label, ink) in [
                ("body text", super::TEXT),
                ("secondary text", super::MUTED),
                ("a hint, a timestamp, a disabled label", super::DIM),
                ("error text", super::ERROR),
            ] {
                check(
                    &format!("{ink_label} on {surface_label}"),
                    ink,
                    surface,
                    MIN_CONTRAST,
                );
            }
        }

        // Accent text, where the shell paints it. A selected row wears the
        // accent as the focus ring and the star only, which are marks below.
        for (surface_label, surface) in [
            ("the app background", super::BG),
            ("a panel", super::PANEL),
            ("a raised panel", super::RAISED),
            ("a hovered row", super::HOVER),
            ("an alternate chat row", super::CHAT_ALT),
        ] {
            check(
                &format!("accent text on {surface_label}"),
                super::ACCENT_ON_DARK,
                surface,
                MIN_CONTRAST,
            );
        }

        // Marks and boundaries that only have to be seen.
        const MARK: f32 = 3.0;
        for (surface_label, surface) in [
            ("the app background", super::BG),
            ("a panel", super::PANEL),
            ("a raised panel", super::RAISED),
            ("a hovered row", super::HOVER),
            ("a selected row", super::SELECTED),
            ("an alternate chat row", super::CHAT_ALT),
            ("a slider track", super::TRACK),
            ("the muted accent wash", super::ACCENT_MUTED),
            ("the hover accent wash", super::ACCENT_HOVER),
            ("the pressed accent wash", super::ACCENT_ACTIVE),
            ("a mention row", super::MENTION_TINT),
        ] {
            check(
                &format!("the focus ring on {surface_label}"),
                super::ACCENT_RING,
                surface,
                MARK,
            );
            // The live dot stays red and stays visible on an active row.
            check(
                &format!("the live dot on {surface_label}"),
                super::LIVE_TEXT,
                surface,
                MARK,
            );
        }

        for (surface_label, surface) in [
            ("the app background", super::BG),
            ("a panel", super::PANEL),
            ("a raised panel", super::RAISED),
            ("a hovered row", super::HOVER),
        ] {
            check(
                &format!("a text field outline on {surface_label}"),
                super::EDGE,
                surface,
                MARK,
            );
            check(
                &format!("a focused field outline on {surface_label}"),
                super::FOCUS,
                surface,
                MARK,
            );
        }

        // The current rendition's marker sits on its own wash, and a switch
        // reads by its knob in both states.
        check(
            "the rendition marker on its chip",
            super::ACCENT_RING,
            super::ACCENT_MUTED,
            MARK,
        );
        check("the off knob on its track", super::DIM, super::TRACK, MARK);
        // The mention row's left bar is a mark on its own tint, 3.29:1.
        check(
            "the mention row's accent bar",
            super::ACCENT,
            super::MENTION_TINT,
            MARK,
        );
        check(
            "the on knob on its wash",
            super::ACCENT_ON_DARK,
            super::ACCENT_MUTED,
            MARK,
        );
        // The brand accent itself does not move to pass a contrast check.
        assert_eq!(super::ACCENT, 0x9146ff, "the brand accent moved");
    }

    /// The Reset and the other secondary bar buttons outline with EDGE, not
    /// the divider BORDER: 3.82:1 on the sheet, where BORDER is 1.26:1. BORDER
    /// stays for dividers, which mark no boundary a pointer has to find.
    #[test]
    fn the_secondary_button_outline_is_the_readable_edge() {
        let source = include_str!("ui.rs");
        let start = source.find("fn bar_button(").expect("bar_button is gone");
        let end = source[start..]
            .find("\n}\n")
            .map(|at| start + at)
            .unwrap_or(source.len());
        assert!(
            source[start..end].contains(".border_color(rgb(EDGE))"),
            "bar_button lost its EDGE outline; a secondary button edge needs 3:1"
        );
    }

    /// The retired vermilion is gone and stays gone: a literal copy in any
    /// source the accent touched fails here rather than reaching a build. The
    /// plan's theme sentence is scanned too, so the docs cannot keep claiming a
    /// colour the chrome no longer has.
    #[test]
    fn the_retired_vermilion_does_not_come_back() {
        let retired = ["cf4a", "33"].concat();

        for (path, source) in [
            ("ui.rs", include_str!("ui.rs")),
            ("chat_style.rs", include_str!("chat_style.rs")),
            ("docs/PLAN.md", include_str!("../../../docs/PLAN.md")),
        ] {
            assert!(
                !source.to_ascii_lowercase().contains(&retired),
                "the old vermilion {retired} is back in {path}; the accent is ACCENT"
            );
        }
    }

    #[test]
    fn the_send_gate_waits_for_the_longer_of_slow_mode_and_the_budget() {
        let start = Instant::now();

        assert_eq!(super::send_wait(None, 0, None, start), None);
        assert_eq!(
            super::send_wait(Some(start), 30, None, start + Duration::from_secs(10)),
            Some(Duration::from_secs(20))
        );
        assert_eq!(
            super::send_wait(Some(start), 30, None, start + Duration::from_secs(30)),
            None
        );
        assert_eq!(
            super::send_wait(Some(start), 0, None, start + Duration::from_secs(1)),
            None
        );
        assert_eq!(
            super::send_wait(Some(start), 5, Some(Duration::from_secs(12)), start),
            Some(Duration::from_secs(12))
        );
    }

    #[test]
    fn the_wait_label_never_reads_zero() {
        assert_eq!(super::wait_seconds(Duration::from_secs(12)), 12);
        assert_eq!(super::wait_seconds(Duration::from_millis(1)), 1);
        assert_eq!(super::wait_seconds(Duration::from_millis(11_600)), 12);
    }

    #[test]
    fn an_import_names_what_it_replaces() {
        let current = spectate_store::Settings::default();
        let mut imported = current.clone();
        assert_eq!(super::replaced_settings(&current, &imported), "");

        imported.channel_prefs.insert(
            "tarik".to_string(),
            spectate_store::ChannelPrefs {
                quality: Some("720p60".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(
            super::replaced_settings(&current, &imported),
            "1 channel override"
        );

        imported.muted = true;
        imported.favorite_channels.insert("tarik".to_string());
        assert_eq!(
            super::replaced_settings(&current, &imported),
            "volume, 1 channel override, 1 favourite"
        );
    }

    #[test]
    fn channel_search_accepts_names_but_not_urls() {
        assert_eq!(
            super::channel_search_query(" shroud "),
            Some("shroud".to_string())
        );
        assert_eq!(
            super::channel_search_query("#shroud"),
            Some("shroud".to_string())
        );
        assert_eq!(super::channel_search_query(" x "), None);
        assert_eq!(
            super::channel_search_query("https://www.twitch.tv/shroud"),
            None
        );
        assert_eq!(super::channel_search_query("shroud/videos"), None);
    }

    #[test]
    fn recovery_backoff_grows_then_resets_after_a_load() {
        let mut backoff = super::RecoveryBackoff::default();
        let delays: Vec<u64> = (0..8).map(|_| backoff.next_delay().as_secs()).collect();

        assert_eq!(delays, vec![1, 2, 5, 10, 30, 30, 30, 30]);
        assert_eq!(backoff.attempt(), 8);
        backoff.reset();
        assert_eq!(backoff.next_delay(), Duration::from_secs(1));
    }

    #[test]
    fn a_due_recovery_is_never_dropped_silently() {
        use super::RecoveryStep::{Retire, Retry, Run, Wait};

        // A resolve in flight owns the next attempt.
        assert_eq!(super::recovery_step(true, true, false, true), Wait);
        // A live session retries now.
        assert_eq!(super::recovery_step(false, true, false, true), Run);
        // A session that is not live but still names a channel is rescheduled.
        assert_eq!(super::recovery_step(false, false, false, true), Retry);
        // A VOD has no ladder, and a stopped session has nothing to play.
        assert_eq!(super::recovery_step(false, false, true, true), Retire);
        assert_eq!(super::recovery_step(false, false, false, false), Retire);
    }

    #[test]
    fn a_live_load_timeout_takes_the_ladder() {
        assert!(super::load_timeout_recovers(false));
        assert!(!super::load_timeout_recovers(true));
    }

    #[test]
    fn a_rejection_notice_retires_the_oldest_pending_echo() {
        let mut pending = super::VecDeque::new();
        pending.extend(["a", "b", "c"].map(str::to_string));

        assert_eq!(
            super::take_rejected_echo(&mut pending),
            Some("a".to_string())
        );
        assert_eq!(pending.len(), 2);
        assert_eq!(
            super::take_rejected_echo(&mut pending),
            Some("b".to_string())
        );
        assert_eq!(super::take_rejected_echo(&mut super::VecDeque::new()), None);
    }

    #[test]
    fn a_vod_pick_is_not_saved_as_the_live_quality() {
        assert!(super::should_remember_quality(true, false));
        assert!(!super::should_remember_quality(true, true));
        assert!(!super::should_remember_quality(false, false));
    }

    #[test]
    fn only_a_refused_send_notice_drops_the_echo() {
        for id in [
            "msg_slowmode",
            "msg_emoteonly",
            "msg_subsonly",
            "msg_timedout",
            "msg_ratelimit",
        ] {
            assert!(super::rejected_send_notice(id), "{id}");
        }
        for id in ["delete_message_success", "slow_on", "subs_on", "tos_ban"] {
            assert!(!super::rejected_send_notice(id), "{id}");
        }
    }

    #[test]
    fn a_clean_backup_is_not_reopened_on_every_poll() {
        let clean = super::Url::parse("https://video-edge.example/clean.m3u8").unwrap();

        assert!(super::needs_clean_backup(false, false));
        assert!(!super::needs_clean_backup(true, false));
        assert!(super::needs_clean_backup(true, true));

        let normal = super::Url::parse("https://video-edge.example/normal.m3u8").unwrap();
        assert_eq!(super::break_return_url(&normal, true), Some(normal.clone()));
        assert_eq!(super::break_return_url(&normal, false), None);
        assert_ne!(super::break_return_url(&normal, true), Some(clean));
    }

    #[test]
    fn a_late_clean_result_cannot_cross_a_break_boundary() {
        assert!(super::clean_result_is_current(4, 4, 2, 2, true));
        assert!(!super::clean_result_is_current(4, 4, 2, 1, true));
        assert!(!super::clean_result_is_current(4, 4, 2, 2, false));
        assert!(!super::clean_result_is_current(4, 5, 2, 2, true));
    }

    #[test]
    fn the_search_popup_sits_under_the_field_and_grows_with_results() {
        assert_eq!(
            super::channel_search_popup_height(6),
            super::SEARCH_POPUP_PADDING * 2.0
                + super::SEARCH_ROW_HEIGHT * 6.0
                + super::SEARCH_POPUP_GAP * 5.0
                + super::SEARCH_POPUP_BORDER * 2.0
        );
        assert_eq!(
            super::channel_search_popup_height(0),
            super::channel_search_popup_height(1)
        );
        assert_eq!(super::channel_search_top(0.0), 49.0);
        assert!((super::channel_search_left(true) - 50.0).abs() < 0.5);
        assert!(super::channel_search_left(false) > super::channel_search_left(true));
    }

    #[test]
    fn emote_card_keys_are_distinct_from_chat_keys() {
        assert_eq!(super::emote_card_key("abc"), "emote:abc:card");
        assert_eq!(super::emote_card_id("emote:abc:card"), Some("abc"));
        assert_eq!(super::emote_card_id("emote:abc"), None);
    }

    fn quality_variant(
        id: &str,
        bitrate_kbps: u32,
        resolution: Option<(u32, u32)>,
        frame_rate: Option<f32>,
    ) -> super::Variant {
        super::Variant {
            id: id.to_string(),
            bitrate_kbps,
            codecs: String::new(),
            resolution,
            frame_rate,
            url: super::Url::parse("https://video-edge.example/variant.m3u8").unwrap(),
        }
    }

    /// Settings with one channel's picked quality, normalized the way the app
    /// keys channel prefs.
    fn channel_quality_settings(channel: &str, quality: &str) -> super::Settings {
        let mut settings = super::Settings::default();
        settings
            .channel_prefs
            .entry(spectate_store::channel_key(channel))
            .or_default()
            .quality = Some(quality.to_string());
        settings
    }

    fn quality_master() -> super::MasterPlaylist {
        super::MasterPlaylist {
            variants: vec![
                quality_variant("chunked", 9000, Some((2560, 1440)), Some(60.0)),
                quality_variant("1080p60", 6000, Some((1920, 1080)), Some(60.0)),
                quality_variant("720p60", 3000, Some((1280, 720)), Some(60.0)),
                quality_variant("480p", 1200, Some((854, 480)), Some(30.0)),
            ],
        }
    }

    fn picked(master: &super::MasterPlaylist, saved: Option<&str>) -> Option<String> {
        spectate_twitch::pick_variant(master, saved).map(|variant| variant.id.clone())
    }

    /// A quality picked on a channel is the one the next playback there starts
    /// on, whatever case the channel name arrives in.
    #[test]
    fn a_picked_quality_is_the_next_start_for_that_channel() {
        let settings = channel_quality_settings("Tarik", "720p60");
        let master = quality_master();

        let saved = super::start_quality(settings.remember_quality, &settings, "tarik");

        assert_eq!(saved, Some("720p60"));
        assert_eq!(picked(&master, saved).as_deref(), Some("720p60"));
    }

    /// A channel with no choice of its own starts on Auto, even when another
    /// channel has a pick stored.
    #[test]
    fn a_channel_never_picked_starts_on_auto() {
        let settings = channel_quality_settings("tarik", "720p60");
        let master = quality_master();

        let saved = super::start_quality(settings.remember_quality, &settings, "shroud");

        assert_eq!(saved, None, "another channel's pick leaked into this one");
        assert_eq!(picked(&master, saved).as_deref(), Some("chunked"));
    }

    /// The stream changed resolution since the pick, so the saved id is gone.
    /// The closest rendition plays and no warning is raised on the way.
    #[test]
    fn a_remembered_rendition_that_is_gone_falls_back_to_the_closest() {
        let settings = channel_quality_settings("tarik", "720p60");
        let master = super::MasterPlaylist {
            variants: vec![
                quality_variant("1080p60", 6000, Some((1920, 1080)), Some(60.0)),
                quality_variant("480p", 1200, Some((854, 480)), Some(30.0)),
            ],
        };
        let saved = super::start_quality(settings.remember_quality, &settings, "tarik");

        assert_eq!(saved, Some("720p60"));
        assert_eq!(picked(&master, saved).as_deref(), Some("480p"));
    }

    /// The drawer marks the automatic row only while nothing the stream offers
    /// was picked, so a saved id the stream dropped falls back to it.
    #[test]
    fn the_automatic_row_is_active_only_without_a_pick_this_stream_offers() {
        let offered = vec!["chunked".to_string(), "720p60".to_string()];

        assert!(super::quality_auto(false, None, &offered));
        assert!(!super::quality_auto(false, Some("720p60"), &offered));
        assert!(super::quality_auto(false, Some("1080p60"), &offered));
        assert!(!super::quality_auto(true, None, &offered));
    }

    /// Only one chip reads as the choice: the automatic row while it is active,
    /// else the rendition that plays.
    #[test]
    fn one_chip_is_marked_at_a_time() {
        // Automatic on: Best available is marked, the playing rendition is not.
        assert!(super::chip_selected(true, true, false));
        assert!(!super::chip_selected(true, false, true));

        // A rendition picked or saved: it is marked, Best available is not.
        assert!(!super::chip_selected(false, true, false));
        assert!(super::chip_selected(false, false, true));
        assert!(!super::chip_selected(false, false, false));
    }

    /// A stream that no longer offers the saved rendition plays the highest one
    /// it does offer, and the drawer shows Best available rather than a row for
    /// a rendition that is gone.
    #[test]
    fn a_saved_pick_the_stream_dropped_starts_on_best_available() {
        let settings = channel_quality_settings("tarik", "1080p60");
        let master = super::MasterPlaylist {
            variants: vec![
                quality_variant("chunked", 9000, Some((2560, 1440)), Some(60.0)),
                quality_variant("480p", 1200, Some((854, 480)), Some(30.0)),
            ],
        };
        let offered: Vec<String> = master
            .variants
            .iter()
            .map(|variant| variant.id.clone())
            .collect();
        let saved = super::start_quality(settings.remember_quality, &settings, "tarik");

        assert_eq!(saved, Some("1080p60"));
        assert_eq!(picked(&master, saved).as_deref(), Some("chunked"));
        assert!(super::quality_auto(false, saved, &offered));
    }

    /// With the memory off every channel starts on Auto, including one that has
    /// a quality stored.
    #[test]
    fn the_memory_off_starts_every_channel_on_auto() {
        let settings = channel_quality_settings("tarik", "720p60");

        assert_eq!(super::start_quality(false, &settings, "tarik"), None);
        assert_eq!(
            super::start_quality(settings.remember_quality, &settings, "tarik"),
            Some("720p60")
        );
    }

    /// Only a resolve reads the memory, so a running session is never
    /// re-pointed at a saved value: `start_quality` takes settings and nothing
    /// about the session. An automatic rendition step takes the not-remembered
    /// path (see `a_vod_pick_is_not_saved_as_the_live_quality`), so it cannot
    /// rewrite what the next start reads either. This is the strongest check
    /// available without constructing a GPUI app.
    #[test]
    fn the_memory_never_touches_a_running_session() {
        let settings = channel_quality_settings("tarik", "720p60");

        assert_eq!(
            super::start_quality(settings.remember_quality, &settings, "tarik"),
            Some("720p60")
        );
        // Turning the memory off asks no running stream to move, and it keeps
        // the stored picks for when the memory comes back on.
        assert_eq!(super::start_quality(false, &settings, "tarik"), None);
        assert_eq!(
            settings.channel_prefs["tarik"].quality.as_deref(),
            Some("720p60")
        );
    }

    #[test]
    fn quality_rank_puts_video_above_audio_and_1440p_first() {
        let source = quality_variant("chunked", 9000, Some((2560, 1440)), Some(60.0));
        let unnamed_source = quality_variant("chunked", 9000, None, None);
        let full_hd = quality_variant("1080p60", 6000, Some((1920, 1080)), Some(60.0));
        let audio = quality_variant("audio_only", 160, None, None);

        assert!(super::quality_rank(&source) > super::quality_rank(&full_hd));
        assert!(super::quality_rank(&unnamed_source) > super::quality_rank(&full_hd));
        assert!(super::quality_rank(&full_hd) > super::quality_rank(&audio));
    }

    #[test]
    fn the_quality_chip_list_is_built_once_per_session() {
        let variants = vec![
            quality_variant("480p", 900, Some((854, 480)), Some(30.0)),
            quality_variant("chunked", 9000, None, None),
            quality_variant("audio_only", 160, None, None),
        ];
        let session = super::QualityChips::default();

        let first = session.get(&variants);
        let second = session.get(&variants);

        assert!(
            std::sync::Arc::ptr_eq(&first, &second),
            "the second render sorted and labelled the list again"
        );
        assert_eq!(
            first.first().map(|(id, _)| id.as_str()),
            Some("chunked"),
            "the source leads the list"
        );

        // A new session starts with an empty cache and builds its own once.
        let next_session = super::QualityChips::default();
        let rebuilt = next_session.get(&variants);
        assert!(!std::sync::Arc::ptr_eq(&first, &rebuilt));
        assert_eq!(*rebuilt, *first);
    }

    #[test]
    fn the_in_flight_image_cap_fits_the_decoded_byte_budget() {
        let peak = super::IMAGE_LOADS * crate::image_decode::MAX_DECODED_BYTES;
        assert!(
            peak <= super::IMAGE_CACHE_BYTES,
            "{peak} bytes in flight over a {} byte cache",
            super::IMAGE_CACHE_BYTES
        );
        let slots = super::IMAGE_LOADS;
        assert!(slots >= 2, "one slot would serialise every load");
    }

    #[test]
    fn only_the_web_client_id_counts_as_a_web_login() {
        assert!(super::is_web_login(spectate_twitch::CLIENT_ID));
        assert!(!super::is_web_login("pairing-client"));
    }

    #[test]
    fn short_quality_labels_name_the_resolution() {
        let source = quality_variant("chunked", 9000, Some((2560, 1440)), Some(60.0));
        let full_hd = quality_variant("1080p60", 6000, Some((1920, 1080)), Some(59.94));
        let plain = quality_variant("720p", 3000, Some((1280, 720)), None);
        let audio = quality_variant("audio_only", 160, None, None);
        let unnamed = quality_variant("chunked", 5000, None, None);

        assert_eq!(super::variant_short_label(&source), "1440p60");
        assert_eq!(super::variant_short_label(&full_hd), "1080p60");
        assert_eq!(super::variant_short_label(&plain), "720p");
        assert_eq!(super::variant_short_label(&audio), "Audio");
        assert_eq!(super::variant_short_label(&unnamed), "Source");
    }

    #[test]
    fn formats_vod_durations() {
        assert_eq!(super::format_duration(0), "0:00");
        assert_eq!(super::format_duration(65), "1:05");
        assert_eq!(super::format_duration(19_911), "5:31:51");
    }

    #[test]
    fn preview_urls_fill_the_helix_placeholders() {
        assert_eq!(
            super::preview_url("https://static-cdn.jtvnw.net/live_user_a-{width}x{height}.jpg"),
            "https://static-cdn.jtvnw.net/live_user_a-320x180.jpg"
        );
    }

    fn history_entry(id: &str) -> super::VodHistoryEntry {
        super::VodHistoryEntry {
            id: id.to_string(),
            channel: "chan".to_string(),
            title: "title".to_string(),
            length_seconds: 60,
            published_at: String::new(),
            thumbnail_url: String::new(),
            game: None,
        }
    }

    #[test]
    fn watch_history_is_newest_first_and_bounded() {
        let mut history = vec![history_entry("a"), history_entry("b")];
        super::remember_vod(&mut history, history_entry("a"));
        assert_eq!(
            history
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );

        for index in 0..super::VOD_HISTORY_LIMIT + 5 {
            super::remember_vod(&mut history, history_entry(&format!("v{index}")));
        }
        assert_eq!(history.len(), super::VOD_HISTORY_LIMIT);
        assert_eq!(history[0].id, "v54");
    }

    #[test]
    fn muted_ranges_report_the_end_to_skip_to() {
        let segments = [
            super::MutedSegment {
                offset: 10.0,
                duration: 5.0,
            },
            super::MutedSegment {
                offset: 30.0,
                duration: 10.0,
            },
        ];

        assert_eq!(super::muted_end_after(&segments, 9.0), None);
        assert_eq!(super::muted_end_after(&segments, 10.0), Some(15.0));
        assert_eq!(super::muted_end_after(&segments, 14.6), Some(15.0));
        assert_eq!(super::muted_end_after(&segments, 14.9), None);
        assert_eq!(super::muted_end_after(&segments, 15.0), None);
        assert_eq!(super::muted_end_after(&segments, 31.0), Some(40.0));
    }

    #[test]
    fn a_split_muted_stretch_is_skipped_in_one_seek() {
        let segments = [
            super::MutedSegment {
                offset: 10.0,
                duration: 5.0,
            },
            super::MutedSegment {
                offset: 15.0,
                duration: 20.0,
            },
            super::MutedSegment {
                offset: 34.0,
                duration: 6.0,
            },
        ];

        assert_eq!(super::muted_end_after(&segments, 12.0), Some(40.0));
        assert_eq!(super::muted_end_after(&segments, 14.6), Some(40.0));
        assert_eq!(super::muted_end_after(&segments, 20.0), Some(40.0));
        assert_eq!(super::muted_end_after(&segments, 40.0), None);
    }

    #[test]
    fn muted_ranges_cover_their_span() {
        let segments = [super::MutedSegment {
            offset: 10.0,
            duration: 5.0,
        }];

        assert!(!super::muted_at(&segments, 9.9));
        assert!(super::muted_at(&segments, 10.0));
        assert!(super::muted_at(&segments, 14.9));
        assert!(!super::muted_at(&segments, 15.0));
    }

    #[test]
    fn a_saved_position_resumes_only_inside_the_watchable_span() {
        // A middle position resumes.
        assert_eq!(super::resume_position(1000, Some(500.0), true), Some(500.0));
        // The first ten seconds are the start.
        assert_eq!(super::resume_position(1000, Some(5.0), true), None);
        assert_eq!(super::resume_position(1000, Some(9.9), true), None);
        // The last thirty seconds count as finished, from the boundary inward.
        assert_eq!(super::resume_position(1000, Some(999.0), true), None);
        assert_eq!(super::resume_position(1000, Some(970.0), true), None);
        assert_eq!(super::resume_position(1000, Some(969.0), true), Some(969.0));
        assert_eq!(super::resume_position(1000, Some(f64::NAN), true), None);
        // With the setting off every position starts from the beginning.
        assert_eq!(super::resume_position(1000, Some(500.0), false), None);
        assert_eq!(super::resume_position(1000, None, true), None);
        assert_eq!(super::resume_position(0, Some(30.0), true), Some(0.0));
    }

    #[test]
    fn a_resumed_position_goes_through_the_seek_clamp() {
        assert_eq!(super::clamp_seek_target(750.0, 600.0), 600.0);
        assert_eq!(super::clamp_seek_target(-4.0, 600.0), 0.0);
        let resumed = super::resume_position(1000, Some(620.0), true).expect("a middle position");
        assert_eq!(super::clamp_seek_target(resumed, 600.0), 600.0);
    }

    #[test]
    fn a_vod_seek_clamps_to_both_ends() {
        assert_eq!(super::seek_target(10.0, -10.0, 100.0), Some(0.0));
        assert_eq!(super::seek_target(3.0, -10.0, 100.0), Some(0.0));
        assert_eq!(super::seek_target(95.0, 10.0, 100.0), Some(100.0));
        assert_eq!(super::seek_target(50.0, 60.0, 100.0), Some(100.0));
        assert_eq!(super::seek_target(50.0, 10.0, 100.0), Some(60.0));
        assert_eq!(super::seek_target(50.0, -10.0, 100.0), Some(40.0));
    }

    #[test]
    fn a_seek_without_a_length_does_nothing() {
        // Live has no length to clamp against, so a nudge stays put.
        assert_eq!(super::seek_target(0.0, -10.0, 0.0), None);
        assert_eq!(super::seek_target(500.0, 10.0, 0.0), None);
    }

    #[test]
    fn live_seek_back_stops_at_the_dvr_edge() {
        // A window that is still filling, and the start of a full one.
        assert_eq!(super::live_seek_target(false, None, 0.0), None);
        assert_eq!(super::live_seek_target(true, Some(60.0), 120.0), None);
        assert_eq!(super::live_seek_target(true, None, 120.0), Some(10.0));
        assert_eq!(super::live_seek_target(true, Some(55.0), 120.0), Some(60.0));
        // A proxy window shorter than the step caps the offset too.
        assert_eq!(super::live_seek_target(true, Some(0.0), 6.0), Some(6.0));
    }

    #[test]
    fn a_replay_refetches_after_a_jump() {
        assert!(super::replay_needs_reset(false, 0.0, 0.0));
        assert!(super::replay_needs_reset(true, 100.0, 90.0));
        assert!(super::replay_needs_reset(true, 90.0, 100.0));
        assert!(!super::replay_needs_reset(true, 93.9, 90.0));
        assert!(!super::replay_needs_reset(true, 94.0, 90.0));
    }

    #[test]
    fn a_replay_refuses_a_page_while_one_is_in_flight_or_after_the_end() {
        use super::replay_fetch_allowed;

        assert!(replay_fetch_allowed(false, false));
        assert!(!replay_fetch_allowed(true, false));
        assert!(!replay_fetch_allowed(false, true));
        assert!(!replay_fetch_allowed(true, true));
    }

    #[test]
    fn a_failed_replay_page_steps_back_once_at_the_very_end() {
        use super::ReplayRetry::{Retry, SkipAhead, StepBack, Stop};

        assert_eq!(super::replay_retry(0, true, 600.0, true), StepBack);
        assert_eq!(super::replay_retry(1, true, 600.0, true), Stop);
        assert_eq!(super::replay_retry(0, false, 600.0, true), Stop);
        assert_eq!(super::replay_retry(0, true, 100.0, false), Retry);
        assert_eq!(super::replay_retry(1, false, 100.0, false), Retry);
        assert_eq!(super::replay_retry(2, false, 100.0, false), SkipAhead);
    }

    #[test]
    fn the_next_emote_frame_waits_for_the_current_frame() {
        let forty = |_: usize| Duration::from_millis(40);
        let cycle = Duration::from_millis(120);

        // 10ms into the second of three 40ms frames.
        assert_eq!(
            super::next_frame_delay(Duration::from_millis(50), 3, cycle, 1, forty),
            Some(Duration::from_millis(30))
        );
        // A later cycle lands on the same offset.
        assert_eq!(
            super::next_frame_delay(Duration::from_millis(130), 3, cycle, 0, forty),
            Some(Duration::from_millis(30))
        );
    }

    #[test]
    fn a_still_emote_asks_for_no_repaint() {
        assert_eq!(
            super::next_frame_delay(Duration::ZERO, 1, Duration::from_millis(100), 0, |_| {
                Duration::from_millis(100)
            }),
            None
        );
        // A cycle made only of zero delays has no deadline to wake for.
        assert_eq!(
            super::next_frame_delay(Duration::from_millis(5), 3, Duration::ZERO, 0, |_| {
                Duration::ZERO
            }),
            None
        );
    }

    #[test]
    fn a_channel_change_queues_the_debounced_writer_instead_of_saving() {
        let mut dirty = false;
        let mut at = Instant::now() - Duration::from_secs(1);
        super::mark_settings_dirty(&mut dirty, &mut at);

        assert!(dirty);
        assert!(at.elapsed() < Duration::from_millis(100));
        // The click only queues the write, so it is not due on this tick.
        assert!(!super::settings_save_due(
            dirty,
            false,
            at.elapsed(),
            super::SETTINGS_SAVE_DELAY
        ));
    }

    #[test]
    fn only_built_vod_rows_ask_for_a_thumbnail() {
        let archive: Vec<super::Vod> = (0..100)
            .map(|index| super::Vod {
                id: format!("v{index}"),
                title: format!("Stream {index}"),
                length_seconds: 3600,
                published_at: String::new(),
                thumbnail_url: format!("https://example.com/{index}.jpg"),
                game: None,
            })
            .collect();

        // The rows the list builds ask once each.
        let visible: Vec<_> = archive[..6]
            .iter()
            .filter_map(super::vod_thumbnail_request)
            .collect();
        assert_eq!(visible.len(), 6);
        assert!(visible[0].0.starts_with("vod:"));

        // A playing VOD with the panel closed builds no rows, so nothing loads.
        let hidden: Vec<_> = archive[..0]
            .iter()
            .filter_map(super::vod_thumbnail_request)
            .collect();
        assert!(hidden.is_empty());
    }

    #[test]
    fn volume_slider_clamps_and_rounds() {
        assert_eq!(super::volume_at(0.0, 10.0, 100.0), 0.0);
        assert_eq!(super::volume_at(60.0, 10.0, 100.0), 50.0);
        assert_eq!(super::volume_at(75.0, 10.0, 100.0), 65.0);
        assert_eq!(super::volume_at(120.0, 10.0, 100.0), 100.0);
        assert_eq!(super::volume_slider_fraction(65.0), 0.65);
        assert_eq!(super::volume_slider_fraction(100.0), 1.0);
        assert_eq!(super::volume_slider_fraction(130.0), 1.0);
    }

    #[test]
    fn brand_art_decodes_at_the_titlebar_size() {
        let mark = super::brand_image(super::BRAND_MARK_PNG, super::BRAND_MARK_HEIGHT).unwrap();
        let wordmark =
            super::brand_image(super::BRAND_WORDMARK_PNG, super::BRAND_WORDMARK_HEIGHT).unwrap();
        let mark = mark.size(0);
        let wordmark = wordmark.size(0);
        let mark_width = mark.width.0 as f32;
        let mark_height = mark.height.0 as f32;
        let wordmark_width = wordmark.width.0 as f32;
        let wordmark_height = wordmark.height.0 as f32;

        assert_eq!(mark_height, super::BRAND_MARK_HEIGHT * 2.0);
        assert!((mark_width / mark_height - 851.0 / 691.0).abs() < 0.01);
        assert_eq!(wordmark_height, super::BRAND_WORDMARK_HEIGHT * 2.0);
        assert!((wordmark_width / wordmark_height - 1787.0 / 238.0).abs() < 0.01);
    }

    #[test]
    fn pointer_selection_includes_both_ends() {
        assert_eq!(super::drag_selection(2, 4, 8), (2, 5));
        assert_eq!(super::drag_selection(4, 2, 8), (2, 5));
        assert_eq!(super::drag_selection(7, 7, 8), (7, 8));
        assert_eq!(super::drag_selection(8, 2, 8), (2, 8));
        assert_eq!(super::drag_selection(8, 8, 8), (8, 8));
        assert_eq!(super::drag_selection(9, 12, 8), (8, 8));
    }

    #[test]
    fn seek_fraction_clamps_to_the_track() {
        let near = super::seek_fraction(110.0, 100.0, 200.0);
        assert!((near - 0.05).abs() < 1e-6);
        assert_eq!(super::seek_fraction(50.0, 100.0, 200.0), 0.0);
        assert_eq!(super::seek_fraction(400.0, 100.0, 200.0), 1.0);
    }

    #[test]
    fn playback_status_is_blank_unless_previewing() {
        assert_eq!(super::playback_status(false).as_ref(), "");
        assert_eq!(
            super::playback_status(true).as_ref(),
            "Low-quality ad preview"
        );
    }

    #[test]
    fn decoded_resolution_needs_both_dimensions() {
        let mut stats = super::BackendStats::default();
        assert_eq!(super::decoded_resolution(&stats), None);
        stats.width = Some(1920);
        assert_eq!(super::decoded_resolution(&stats), None);
        stats.height = Some(1080);
        assert_eq!(
            super::decoded_resolution(&stats).as_deref(),
            Some("1920x1080")
        );
    }

    #[test]
    fn proxy_stats_rows_reports_off_and_counts() {
        assert_eq!(
            super::proxy_stats_rows(None),
            vec![("Status", "off".to_string())]
        );

        let metrics = super::ProxyMetrics {
            segments_served: 12,
            playlists_served: 3,
            cache_hits: 4,
            cache_misses: 2,
            fetch_failures: 1,
            longest_wait_ms: 250,
        };
        assert_eq!(
            super::proxy_stats_rows(Some(metrics)),
            vec![
                ("Segments", "12".to_string()),
                ("Playlists", "3".to_string()),
                ("Cache hits", "4".to_string()),
                ("Cache misses", "2".to_string()),
                ("Fetch failures", "1".to_string()),
                ("Longest wait", "250 ms".to_string()),
            ]
        );
    }

    #[test]
    fn channel_paste_accepts_urls_and_hashtags() {
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv/Some_Channel?x=1"),
            ("some_channel".to_string(), false)
        );
        assert_eq!(
            super::channel_from_clipboard("#SomeChannel"),
            ("somechannel".to_string(), false)
        );
        assert_eq!(
            super::channel_from_clipboard("some-channel"),
            ("somechannel".to_string(), true)
        );
    }

    #[test]
    fn channel_paste_accepts_a_bare_name() {
        assert_eq!(
            super::channel_from_clipboard("  shroud \n"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_reads_the_path_of_a_www_link() {
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv/shroud"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_reads_the_path_of_an_m_link() {
        assert_eq!(
            super::channel_from_clipboard("https://m.twitch.tv/shroud"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_drops_a_query_string() {
        assert_eq!(
            super::channel_from_clipboard("https://m.twitch.tv/shroud?tt_content=channel"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_drops_an_anchor() {
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv/shroud#videos"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_finds_a_link_inside_prose() {
        assert_eq!(
            super::channel_from_clipboard("watch https://www.twitch.tv/shroud tonight"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_keeps_a_pasted_hashtag() {
        assert_eq!(
            super::channel_from_clipboard("  #Shroud "),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_stops_before_a_videos_segment() {
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv/shroud/videos"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_stops_before_a_clip_segment() {
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv/shroud/clip/GloriousClipSlug"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_ignores_a_trailing_slash() {
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv/shroud/"),
            ("shroud".to_string(), false)
        );
    }

    #[test]
    fn channel_paste_rejects_a_page_link_that_holds_no_channel() {
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv/videos/1234567890"),
            (String::new(), false)
        );
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv/directory"),
            (String::new(), false)
        );
        assert_eq!(
            super::channel_from_clipboard("https://www.twitch.tv"),
            (String::new(), false)
        );
    }

    #[test]
    fn channel_validation_explains_what_is_wrong() {
        assert_eq!(super::channel_validation_message("good_name"), None);
        assert!(super::channel_validation_message("bad name").is_some());
        assert!(super::channel_validation_message(&"a".repeat(26)).is_some());
    }

    /// A link from a phone, a watch page with a query or an anchor, a trailing
    /// slash, or a link picked out of prose all leave the login in the field,
    /// not the address around it.
    #[test]
    fn a_pasted_twitch_link_leaves_only_the_channel_name() {
        for (paste, expected) in [
            ("https://m.twitch.tv/Shroud", "shroud"),
            ("  twitch.tv/shroud/  ", "shroud"),
            ("Watch https://www.twitch.tv/shroud?x=1 now", "shroud"),
            ("https://twitch.tv/shroud#chat", "shroud"),
        ] {
            assert_eq!(
                super::channel_from_clipboard(paste),
                (expected.to_string(), false),
                "{paste}"
            );
        }

        assert_eq!(
            super::channel_from_clipboard("   "),
            (String::new(), false),
            "an empty paste must not invent a channel"
        );
    }

    /// A pasted slug longer than a Twitch login is cut to 25 characters and the
    /// field reports that it changed the text, instead of silently failing.
    #[test]
    fn a_long_paste_is_cut_to_a_usable_channel_name() {
        assert_eq!(
            super::channel_from_clipboard(&"a".repeat(10_000)),
            ("a".repeat(25), true)
        );
        assert_eq!(
            super::channel_from_clipboard(&"b".repeat(26)),
            ("b".repeat(25), true)
        );
        assert_eq!(
            super::channel_from_clipboard(&"c".repeat(25)),
            ("c".repeat(25), false),
            "a login that fits must not report a cut"
        );
    }

    /// Keys typed into the channel field are lowercased and stop at the login
    /// length. A space is dropped quietly; any other unusable character is
    /// reported, so the viewer knows the field changed the name.
    #[test]
    fn a_typed_channel_is_lowercased_and_stops_at_twenty_five() {
        assert_eq!(
            super::sanitize_channel_text("Twitch_TV"),
            ("twitch_tv".to_string(), false)
        );
        assert_eq!(
            super::sanitize_channel_text(&"A".repeat(30)),
            ("a".repeat(25), true)
        );
        assert_eq!(
            super::sanitize_channel_text("a b"),
            ("ab".to_string(), false)
        );
        assert_eq!(
            super::sanitize_channel_text("a-b"),
            ("ab".to_string(), true),
            "a hyphen cannot reach Twitch, so the field must say it dropped it"
        );
    }

    /// The 25 character limit is one message for one extra character, and a
    /// login with a hyphen gets the other message. An empty field is not an
    /// error: it is what the field shows before the viewer types.
    #[test]
    fn the_channel_limit_is_explained_at_the_first_extra_character() {
        assert_eq!(super::channel_validation_message(&"a".repeat(25)), None);
        assert_eq!(
            super::channel_validation_message(&"a".repeat(26)),
            Some("Channel names are at most 25 characters. Use a shorter one.")
        );
        assert_eq!(super::channel_validation_message(""), None);
        assert_eq!(
            super::channel_validation_message("has-hyphen"),
            Some(
                "A channel name uses only letters, numbers, and underscores. Remove any other character."
            )
        );
    }

    /// A saved playhead in the last thirty seconds restarts the VOD, and one
    /// just inside that window still resumes. A stored playhead in the first
    /// ten seconds is the start of the video, not a place to resume from.
    #[test]
    fn a_saved_position_at_the_end_of_a_vod_restarts_from_the_beginning() {
        assert_eq!(super::resume_position(1000, Some(970.0), true), None);
        assert_eq!(super::resume_position(1000, Some(969.9), true), Some(969.9));
        assert_eq!(super::resume_position(1000, Some(10.0), true), Some(10.0));
        assert_eq!(super::resume_position(1000, Some(9.99), true), None);
    }

    /// The panel width row writes whole pixels, so the readout, the stored value
    /// and the laid-out column always agree, and a broken fraction falls back to
    /// the documented default instead of a NaN width.
    #[test]
    fn the_panel_width_slider_commits_whole_pixels() {
        for fraction in [0.0, 0.1, 0.33, 0.5, 0.9, 1.0] {
            let width = super::chat_width_from_fraction(fraction);
            assert_eq!(width, width.round(), "{fraction} produced {width}");
            assert!(
                (spectate_store::MIN_CHAT_WIDTH..=spectate_store::MAX_CHAT_WIDTH).contains(&width),
                "{fraction} produced {width}"
            );
        }
        assert_eq!(super::chat_width_from_fraction(0.5), 330.0);
        assert_eq!(
            super::chat_width_from_fraction(f32::NAN),
            spectate_store::DEFAULT_CHAT_WIDTH
        );
    }

    /// An older settings file can hold a value between whole pixels. A keyboard
    /// step starts from the number the row shows, so one press moves one step
    /// and does not write a fraction back into the store.
    #[test]
    fn an_off_grid_saved_value_steps_from_the_number_on_screen() {
        use super::{SettingsSlider, SliderAction};

        let right = SliderAction::Step {
            forward: true,
            large: false,
        };
        let left = SliderAction::Step {
            forward: false,
            large: false,
        };

        let mut settings = spectate_store::Settings {
            chat_density: 12.4,
            ..spectate_store::Settings::default()
        };
        let width = settings.chat_width;

        press_slider(SettingsSlider::ChatText, &mut settings, right);
        assert_eq!(settings.chat_density, 13.0);
        assert_eq!(settings.chat_width, width);

        settings.chat_width = 300.4;
        press_slider(SettingsSlider::ChatWidth, &mut settings, right);
        assert_eq!(settings.chat_width, 305.0);
        press_slider(SettingsSlider::ChatWidth, &mut settings, left);
        assert_eq!(settings.chat_width, 300.0);
    }

    /// Mute wins over the level, and the three speaker levels meet at their
    /// documented boundaries, so a muted stream never shows a full speaker.
    #[test]
    fn the_volume_icon_reports_mute_before_any_level() {
        use crate::icons;

        assert_eq!(super::volume_icon(80.0, true), icons::SOUND_OFF);
        assert_eq!(super::volume_icon(0.0, false), icons::SOUND_OFF);
        assert_eq!(super::volume_icon(35.0, false), icons::SOUND_MIN);
        assert_eq!(super::volume_icon(35.1, false), icons::SOUND_LOW);
        assert_eq!(super::volume_icon(75.0, false), icons::SOUND_LOW);
        assert_eq!(super::volume_icon(75.1, false), icons::SOUND_HIGH);
    }

    /// Viewer counts stay whole below a thousand, then read as K, then as M.
    #[test]
    fn viewer_counts_switch_units_only_at_a_thousand_and_a_million() {
        assert_eq!(super::format_viewers(0), "0");
        assert_eq!(super::format_viewers(999), "999");
        assert_eq!(super::format_viewers(1_000), "1.0K");
        assert_eq!(super::format_viewers(1_500), "1.5K");
        assert_eq!(super::format_viewers(1_000_000), "1.0M");
        assert_eq!(super::format_viewers(2_450_000), "2.5M");
    }

    #[test]
    fn slide_easing_starts_and_finishes_on_its_ends() {
        assert_eq!(super::ease_out_cubic(0.0), 0.0);
        assert_eq!(super::ease_out_cubic(1.0), 1.0);
        assert!(super::ease_out_cubic(0.5) > 0.5);

        let started = std::time::Instant::now();
        let duration = std::time::Duration::from_millis(200);
        assert!(super::slide_amount(started, 0.0, 1.0, duration).0 < 0.0001);
        let finished =
            super::slide_amount(started.checked_sub(duration).unwrap(), 0.0, 1.0, duration);
        assert_eq!(finished.0, 1.0);
        assert!(finished.1);
    }

    #[test]
    fn a_collapsing_sidebar_keeps_the_expanded_layout_until_settled() {
        assert!(!super::should_lay_out_rail(true, true));
        assert!(super::should_lay_out_rail(true, false));
        assert!(!super::should_lay_out_rail(false, true));
        assert!(!super::should_lay_out_rail(false, false));
    }

    #[test]
    fn the_follow_card_has_one_fixed_geometry() {
        assert_eq!(super::FOLLOW_CARD_WIDTH, 240.0);
        assert_eq!(super::FOLLOW_CARD_HEIGHT, 213.0);
        assert_eq!(
            super::FOLLOW_CARD_HEIGHT,
            super::FOLLOW_CARD_IMAGE_HEIGHT + super::FOLLOW_CARD_BODY_HEIGHT
        );
    }

    #[test]
    fn the_settings_sheet_fits_the_smallest_window() {
        let (width, height) = super::settings_sheet_size(640.0, 480.0);
        assert!(width < 640.0 && height < 480.0);
        assert_eq!(super::settings_sheet_size(2560.0, 1440.0), (760.0, 560.0));
    }

    #[test]
    fn the_settings_card_reaches_its_rest_state() {
        assert_eq!(super::settings_card_opacity(0.0), 0.0);
        assert_eq!(super::settings_card_opacity(1.0), 1.0);
        assert!((super::settings_card_scale(0.0) - 0.96).abs() < 0.000_001);
        assert_eq!(super::settings_card_scale(1.0), 1.0);
        assert_eq!(super::settings_card_lift(0.0), 8.0);
        assert_eq!(super::settings_card_lift(1.0), 0.0);

        // The frame clock hands over exactly 1.0 when the slide finishes, so a
        // finished sheet cannot be left half faded or half grown.
        let duration = super::SETTINGS_OPEN_ANIMATION;
        let started = std::time::Instant::now()
            .checked_sub(duration)
            .expect("a clock that can step back");
        for (from, to) in [(0.0, 1.0), (1.0, 0.0)] {
            let (value, done) = super::slide_amount(started, from, to, duration);
            assert_eq!(value, to);
            assert!(done);
            assert_eq!(super::settings_card_opacity(value), to);
            assert_eq!(
                super::settings_card_lift(value),
                if to == 1.0 { 0.0 } else { 8.0 }
            );
        }
    }

    #[test]
    fn the_settings_backdrop_only_closes_outside_the_card() {
        for (width, height) in [(640.0, 480.0), (2560.0, 1440.0)] {
            for amount in [0.5, 1.0] {
                let card = super::settings_card_bounds(width, height, amount);
                let left = f32::from(card.origin.x);
                let top = f32::from(card.origin.y);
                let right = left + f32::from(card.size.width);
                let bottom = top + f32::from(card.size.height);
                let mid_x = (left + right) * 0.5;
                let mid_y = (top + bottom) * 0.5;

                for position in [
                    super::point(super::px(mid_x), super::px(mid_y)),
                    super::point(super::px(left + 1.0), super::px(top + 1.0)),
                    super::point(super::px(right - 1.0), super::px(top + 1.0)),
                    super::point(super::px(left + 1.0), super::px(bottom - 1.0)),
                    super::point(super::px(right - 1.0), super::px(bottom - 1.0)),
                ] {
                    assert!(
                        super::settings_click_hits_card(position, width, height, amount),
                        "{width}x{height} at {amount}: a press on the painted card must not close the sheet"
                    );
                }

                for position in [
                    super::point(super::px(left - 1.0), super::px(mid_y)),
                    super::point(super::px(right + 1.0), super::px(mid_y)),
                    super::point(super::px(mid_x), super::px(top - 1.0)),
                    super::point(super::px(mid_x), super::px(bottom + 1.0)),
                ] {
                    assert!(
                        !super::settings_click_hits_card(position, width, height, amount),
                        "{width}x{height} at {amount}: a press on the backdrop must close the sheet"
                    );
                }

                // The render and the hit test both use the animated bounds, so
                // the strip a half-grown card has not reached is backdrop.
                if amount < 1.0 {
                    let settled = super::settings_card_bounds(width, height, 1.0);
                    let position = super::point(
                        super::px(
                            f32::from(settled.origin.x) + f32::from(settled.size.width) - 1.0,
                        ),
                        super::px(mid_y),
                    );
                    assert!(!super::settings_click_hits_card(
                        position, width, height, amount
                    ));
                }
            }
        }
    }

    #[test]
    fn every_settings_section_has_its_own_nav_entry() {
        use super::SettingsSection;
        let labels: Vec<&str> = SettingsSection::ALL
            .iter()
            .map(|section| section.label())
            .collect();
        assert_eq!(labels, ["Account", "Playback", "Chat", "Diagnostics"]);
        let ids: std::collections::BTreeSet<&str> = SettingsSection::ALL
            .iter()
            .map(|section| section.id())
            .collect();
        assert_eq!(ids.len(), SettingsSection::ALL.len());
    }

    /// The sheet's Tab order is the order it paints its rows in, top to bottom.
    /// A focused row carries one id, and its focus handle comes from one body
    /// slot. This reads the paint functions' source: the ids' positions there
    /// are the painted order, and the `settings_body_focus[slot]` line a row's
    /// handle comes from ties that row to the slot the tab list walks. A merge
    /// that moves a row without moving its slot, or renumbers a slot, fails.
    #[test]
    fn the_tab_order_follows_the_painted_order_in_every_settings_section() {
        use super::{AccountRow, SettingsSection, settings_control_slots};
        use spectate_store::{DEFAULT_CHAT_TIMESTAMPS, DEFAULT_CHAT_WIDTH, MAX_CHAT_SCALE};

        fn paint_fn_name(section: SettingsSection) -> &'static str {
            match section {
                SettingsSection::Account => "fn settings_account",
                SettingsSection::Playback => "fn settings_playback",
                SettingsSection::Chat => "fn settings_chat",
                SettingsSection::Diagnostics => "fn settings_diagnostics",
            }
        }

        /// A section's paint function, from its signature to the next method.
        fn paint_body(section: SettingsSection) -> &'static str {
            let source = include_str!("ui.rs");
            let start = source
                .find(paint_fn_name(section))
                .expect("the paint function is gone");
            let body = &source[start..];
            let end = body[1..]
                .find("\n    fn ")
                .map_or(body.len(), |offset| offset + 1);
            &body[..end]
        }

        /// Where each of these rows sits in its paint function. A later
        /// position paints lower on screen.
        fn painted(section: SettingsSection, ids: &[&str]) -> Vec<usize> {
            let body = paint_body(section);
            ids.iter()
                .map(|id| {
                    body.find(&format!("\"{id}\""))
                        .unwrap_or_else(|| panic!("{} does not paint {id}", section.label()))
                })
                .collect()
        }

        /// Assert that the rows named here are painted in the order given, top
        /// to bottom.
        fn assert_painted_in_order(section: SettingsSection, ids: &[&str]) {
            let positions = painted(section, ids);
            assert!(
                positions.windows(2).all(|pair| pair[0] < pair[1]),
                "{} paints these rows in another order: {ids:?}",
                section.label()
            );
        }

        /// The body slot each focus handle in a paint function comes from, by
        /// the handle's variable name.
        fn handle_slots(section: SettingsSection) -> Vec<(String, usize)> {
            const FROM: &str = "self.settings_body_focus[";
            let body = paint_body(section);
            let mut slots = Vec::new();
            let mut rest = body;
            while let Some(index) = rest.find(FROM) {
                let after = &rest[index + FROM.len()..];
                let close = after.find(']').expect("a slot index without a close");
                let slot = after[..close].parse().expect("a slot that is not a number");
                let before = &rest[..index];
                let name = before
                    .rfind("let ")
                    .map(|start| &before[start + "let ".len()..])
                    .and_then(|line| line.split_whitespace().next())
                    .expect("a slot without a handle");
                slots.push((name.to_string(), slot));
                rest = &after[close..];
            }
            slots
        }

        /// The slot of the handle a painted row takes focus with: the nearest
        /// focus handle after the row's id.
        fn row_slot(section: SettingsSection, id: &str, handles: &[(String, usize)]) -> usize {
            let body = paint_body(section);
            let row = body
                .find(&format!("\"{id}\""))
                .unwrap_or_else(|| panic!("{} does not paint {id}", section.label()));
            handles
                .iter()
                .filter_map(|(name, slot)| {
                    body[row..].find(&format!("&{name}")).map(|at| (at, *slot))
                })
                .min()
                .map(|(_, slot)| slot)
                .unwrap_or_else(|| panic!("{id} takes no focus handle"))
        }

        /// The tab list and the painted rows name the same controls in the same
        /// order. A reset folds in beside its row, so its slot is left out here
        /// and pinned by the slot vectors below.
        fn assert_tab_order_matches_paint(
            section: SettingsSection,
            settings: &spectate_store::Settings,
            account: AccountRow,
            rows: &[&str],
        ) {
            let handles = handle_slots(section);
            let paint_order: Vec<usize> = rows
                .iter()
                .map(|id| row_slot(section, id, &handles))
                .collect();
            let resets: Vec<usize> = handles
                .iter()
                .filter(|(name, _)| name.ends_with("_reset_focus"))
                .map(|(_, slot)| *slot)
                .collect();
            let walked: Vec<usize> = settings_control_slots(section, settings, account)
                .into_iter()
                .filter(|slot| !resets.contains(slot))
                .collect();
            assert_eq!(
                walked,
                paint_order,
                "{} walks {walked:?} but paints {rows:?}",
                section.label()
            );
        }

        /// No control is reachable twice.
        fn assert_no_repeat(slots: &[usize]) {
            let mut sorted = slots.to_vec();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(
                sorted.len(),
                slots.len(),
                "{slots:?} visits a control twice"
            );
        }

        let settings = spectate_store::Settings::default();
        let signed_in = AccountRow::SignedIn;

        // The identity line paints Switch account before Log out, and the
        // signed-out row paints one login button and no switch.
        assert_painted_in_order(
            SettingsSection::Account,
            &[
                "settings-switch",
                "settings-logout",
                "settings-login-as",
                "settings-login-other",
                "settings-login",
                "settings-export",
                "settings-import",
                "settings-reset-settings",
            ],
        );
        for (account, rows) in [
            (
                AccountRow::SignedIn,
                &[
                    "settings-switch",
                    "settings-logout",
                    "settings-export",
                    "settings-import",
                    "settings-reset-settings",
                ][..],
            ),
            (
                AccountRow::Remembered,
                &[
                    "settings-login-as",
                    "settings-login-other",
                    "settings-export",
                    "settings-import",
                    "settings-reset-settings",
                ][..],
            ),
            (
                AccountRow::SignedOut,
                &[
                    "settings-login",
                    "settings-export",
                    "settings-import",
                    "settings-reset-settings",
                ][..],
            ),
        ] {
            assert_tab_order_matches_paint(SettingsSection::Account, &settings, account, rows);
        }
        assert_eq!(
            settings_control_slots(SettingsSection::Account, &settings, AccountRow::SignedIn),
            [1, 0, 2, 3, 4]
        );
        assert_eq!(
            settings_control_slots(SettingsSection::Account, &settings, AccountRow::Remembered),
            [0, 1, 2, 3, 4]
        );
        assert_eq!(
            settings_control_slots(SettingsSection::Account, &settings, AccountRow::SignedOut),
            [0, 2, 3, 4]
        );

        // The quality memory row sits above decode and delivery, and the
        // startup, VOD, and taskbar switches come last.
        assert_painted_in_order(
            SettingsSection::Playback,
            &[
                "settings-remember-quality",
                "settings-hardware-decode",
                "settings-hls-proxy",
                "settings-resume-channel",
                "settings-vod-resume",
                "settings-flash-live",
            ],
        );
        let playback_rows = [
            "settings-remember-quality",
            "settings-hardware-decode",
            "settings-hls-proxy",
            "settings-resume-channel",
            "settings-vod-resume",
            "settings-flash-live",
        ];
        assert_tab_order_matches_paint(
            SettingsSection::Playback,
            &settings,
            signed_in,
            &playback_rows,
        );
        assert_eq!(
            settings_control_slots(SettingsSection::Playback, &settings, signed_in),
            [0, 1, 3, 4, 5, 6]
        );
        let mut hardware_off = settings.clone();
        hardware_off.hardware_decode = !spectate_store::DEFAULT_HARDWARE_DECODE;
        assert_eq!(
            settings_control_slots(SettingsSection::Playback, &hardware_off, signed_in),
            [0, 1, 2, 3, 4, 5, 6]
        );
        assert_tab_order_matches_paint(
            SettingsSection::Playback,
            &hardware_off,
            signed_in,
            &playback_rows,
        );

        // Chat paints text, then width, then the timestamps switch.
        assert_painted_in_order(
            SettingsSection::Chat,
            &[
                "settings-chat-text-slider",
                "settings-chat-width-slider",
                "settings-timestamps",
            ],
        );
        let chat_rows = [
            "settings-chat-text-slider",
            "settings-chat-width-slider",
            "settings-timestamps",
        ];
        assert_tab_order_matches_paint(SettingsSection::Chat, &settings, signed_in, &chat_rows);
        assert_eq!(
            settings_control_slots(SettingsSection::Chat, &settings, signed_in),
            [0, 1, 2]
        );
        let mut chat_changed = settings.clone();
        chat_changed.chat_density = MAX_CHAT_SCALE;
        chat_changed.chat_width = DEFAULT_CHAT_WIDTH + 60.0;
        chat_changed.chat_timestamps = !DEFAULT_CHAT_TIMESTAMPS;
        assert_eq!(
            settings_control_slots(SettingsSection::Chat, &chat_changed, signed_in),
            [0, 3, 1, 4, 2, 5]
        );
        assert_tab_order_matches_paint(SettingsSection::Chat, &chat_changed, signed_in, &chat_rows);

        // Diagnostics paints the update button, the log folder button, then
        // the copy diagnostics button.
        assert_painted_in_order(
            SettingsSection::Diagnostics,
            &[
                "settings-check-updates",
                "settings-open-log",
                "settings-copy-diagnostics",
            ],
        );
        assert_eq!(
            settings_control_slots(SettingsSection::Diagnostics, &settings, signed_in),
            [0, 1, 2]
        );
        assert_tab_order_matches_paint(
            SettingsSection::Diagnostics,
            &settings,
            signed_in,
            &[
                "settings-check-updates",
                "settings-open-log",
                "settings-copy-diagnostics",
            ],
        );

        for section in SettingsSection::ALL {
            for account in [
                AccountRow::SignedIn,
                AccountRow::Remembered,
                AccountRow::SignedOut,
            ] {
                assert_no_repeat(&settings_control_slots(section, &settings, account));
            }
        }
    }

    #[test]
    fn every_settings_section_has_a_real_control() {
        use super::{AccountRow, SettingsSection, settings_control_slots};
        let settings = spectate_store::Settings::default();
        for section in SettingsSection::ALL {
            assert!(
                !settings_control_slots(section, &settings, AccountRow::SignedIn).is_empty(),
                "{} has no control",
                section.label()
            );
        }
        // The signed-in identity line paints the switch-account action before
        // Log out, then the settings file pair.
        assert_eq!(
            settings_control_slots(SettingsSection::Account, &settings, AccountRow::SignedIn),
            [1, 0, 2, 3, 4]
        );
        assert_eq!(
            settings_control_slots(SettingsSection::Chat, &settings, AccountRow::SignedIn),
            [0, 1, 2]
        );

        // A slider away from its default adds a reset right after it.
        let mut changed = settings.clone();
        changed.chat_density = spectate_store::MAX_CHAT_SCALE;
        changed.chat_width = spectate_store::DEFAULT_CHAT_WIDTH + 60.0;
        assert_eq!(
            settings_control_slots(SettingsSection::Chat, &changed, AccountRow::SignedIn),
            [0, 3, 1, 4, 2]
        );
    }

    /// A press on a reset is a colour and nothing more: it must not write, it
    /// must not survive the button coming up, and only a completed click on the
    /// control restores the documented default.
    #[test]
    fn a_reset_press_ends_with_the_button_and_writes_nothing() {
        use super::{ResetPress, SettingReset};
        use spectate_store::{DEFAULT_CHAT_SCALE, MAX_CHAT_SCALE};

        let mut settings = spectate_store::Settings {
            chat_density: MAX_CHAT_SCALE,
            ..spectate_store::Settings::default()
        };

        let press = ResetPress::start(SettingReset::ChatText);
        assert!(press.is_on(SettingReset::ChatText));
        assert!(!press.is_on(SettingReset::ChatWidth));
        // Holding the button is not a write.
        assert!((settings.chat_density - MAX_CHAT_SCALE).abs() <= f32::EPSILON);
        // Nor is any pointer event while it is held.
        assert!(press.after_pointer(true).is_on(SettingReset::ChatText));

        // The release, wherever it lands, ends the press and still writes
        // nothing: a release beside the control is not a click.
        let released = press.after_pointer(false);
        assert!(!released.is_on(SettingReset::ChatText));
        assert!((settings.chat_density - MAX_CHAT_SCALE).abs() <= f32::EPSILON);

        // The completed click is what writes, and it writes the default.
        SettingReset::ChatText.apply(&mut settings);
        assert_eq!(settings.chat_density, DEFAULT_CHAT_SCALE);
        assert!(!SettingReset::ChatText.changes(&settings));
    }

    /// The ring on a row control belongs to the keyboard cursor alone, so a
    /// mouse press can never leave one behind on a control it is no longer
    /// over, and a press that never reaches the keyboard cursor cannot size
    /// or colour anything.
    #[test]
    fn the_keyboard_cursor_is_the_only_thing_that_rings_a_row_control() {
        use super::{
            AccountRow, SETTINGS_LEADING_TARGETS, SettingsSection, settings_control_slots,
            settings_slot_keyboard_focus,
        };

        // Four section entries and the close button come first in the tab
        // order, so the body's first control is the sixth target.
        assert_eq!(
            SETTINGS_LEADING_TARGETS,
            SettingsSection::ALL.len() + 1,
            "the leading targets must match the nav column and the close button"
        );

        let settings = spectate_store::Settings::default();
        let slots = settings_control_slots(SettingsSection::Chat, &settings, AccountRow::SignedIn);
        assert_eq!(slots, [0, 1, 2]);
        assert!(settings_slot_keyboard_focus(
            SETTINGS_LEADING_TARGETS,
            &slots,
            0
        ));
        assert!(settings_slot_keyboard_focus(
            SETTINGS_LEADING_TARGETS + 1,
            &slots,
            1
        ));
        assert!(settings_slot_keyboard_focus(
            SETTINGS_LEADING_TARGETS + 2,
            &slots,
            2
        ));
        // Past the last control, and on the nav entries and the close button,
        // no row control is focused.
        assert!(!settings_slot_keyboard_focus(
            SETTINGS_LEADING_TARGETS + 3,
            &slots,
            2
        ));
        for focus in 0..SETTINGS_LEADING_TARGETS {
            assert!(!settings_slot_keyboard_focus(focus, &slots, 0));
        }

        // A reset joins the order right after the control it restores.
        let mut changed = settings.clone();
        changed.chat_density = spectate_store::MAX_CHAT_SCALE;
        let slots = settings_control_slots(SettingsSection::Chat, &changed, AccountRow::SignedIn);
        assert_eq!(slots, [0, 3, 1, 2]);
        assert!(settings_slot_keyboard_focus(
            SETTINGS_LEADING_TARGETS + 1,
            &slots,
            3
        ));
        assert!(!settings_slot_keyboard_focus(
            SETTINGS_LEADING_TARGETS + 1,
            &slots,
            0
        ));
    }

    fn stored_login(scopes: &[&str], refresh: Option<&str>) -> super::AuthState {
        super::AuthState::from_stored(crate::auth::StoredAuth {
            token: spectate_twitch::AccessToken::new("access"),
            client_id: "abc123".to_string(),
            user_id: "42".to_string(),
            login: "viewer".to_string(),
            display_name: "Viewer".to_string(),
            avatar_url: String::new(),
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
            refresh_token: refresh.map(spectate_twitch::AccessToken::new),
        })
    }

    /// Pairing asks Twitch for the follow scope, so its logins load followed
    /// channels. A session token only reads them when it happens to carry the
    /// scope, and its mode is still reported as a session token.
    #[test]
    fn only_a_login_with_the_follow_scope_loads_followed_channels() {
        let pairing = stored_login(spectate_twitch::LOGIN_SCOPES, Some("refresh"));
        assert!(pairing.can_follow);
        assert_eq!(pairing.mode(), super::LoginMethod::Pairing);

        let session_token = stored_login(&["chat:read"], None);
        assert!(!session_token.can_follow);
        assert_eq!(session_token.mode(), super::LoginMethod::Token);
    }

    #[test]
    fn the_account_line_names_the_mode_and_what_it_misses() {
        assert_eq!(
            super::account_mode_caption(super::LoginMethod::Pairing, true, "2014-09-12", 12),
            "Pairing code · Since 2014, 12 followed"
        );
        assert_eq!(
            super::account_mode_caption(super::LoginMethod::Token, false, "", 0),
            "Session token · 2K playback · no followed channels"
        );
        assert_eq!(
            super::account_mode_status(super::LoginMethod::Pairing, true),
            "Pairing code · no 2K"
        );
        assert_eq!(
            super::account_mode_status(super::LoginMethod::Token, false),
            "Session token · no followed channels"
        );
    }

    #[test]
    fn account_caption_reads_the_profile_year_and_follow_count() {
        assert_eq!(
            super::account_caption("2014-09-12T01:23:45Z", 145),
            "Since 2014, 145 followed"
        );
        assert_eq!(
            super::account_caption("2014-09-12", 1),
            "Since 2014, 1 followed"
        );
    }

    /// A profile without a usable date still shows the count, never a blank or
    /// an invented year.
    #[test]
    fn account_caption_drops_a_missing_or_malformed_date() {
        assert_eq!(super::account_caption("", 145), "145 followed");
        assert_eq!(super::account_caption("unknown", 145), "145 followed");
        assert_eq!(super::account_caption("14-09-12", 145), "145 followed");
        assert_eq!(super::profile_year("2014-09-12T01:23:45Z"), Some(2014));
        assert_eq!(super::profile_year("999"), None);
    }

    #[test]
    fn account_caption_names_an_empty_follow_list() {
        assert_eq!(
            super::account_caption("2014-09-12T01:23:45Z", 0),
            "Since 2014, no follows"
        );
        assert_eq!(super::account_caption("", 0), "no follows");
    }

    /// Sign-out keeps the remembered identity. A failed sign-in from the
    /// signed-out state drops it, and a failed switch while signed in keeps the
    /// account that is still active.
    #[test]
    fn a_failed_sign_in_forgets_the_remembered_identity() {
        assert!(super::login_failure_forgets_identity(false, true));
        assert!(!super::login_failure_forgets_identity(true, true));
        assert!(!super::login_failure_forgets_identity(false, false));
    }

    #[test]
    fn the_settings_scrollbar_thumb_tracks_the_body() {
        assert_eq!(super::settings_scroll_thumb(400.0, 0.0, 0.0), (0.0, 0.0));

        let (top, height) = super::settings_scroll_thumb(400.0, 200.0, 0.0);
        assert_eq!(top, 0.0);
        assert!(height > 0.0 && height < 400.0);

        let (end_top, end_height) = super::settings_scroll_thumb(400.0, 200.0, 200.0);
        assert_eq!(end_height, height);
        assert_eq!(end_top, 400.0 - height);

        // A very long body still leaves a thumb that can be grabbed.
        let (_, short) = super::settings_scroll_thumb(400.0, 100_000.0, 0.0);
        assert_eq!(short, 24.0);
    }

    #[test]
    fn the_chat_width_setting_stays_in_range() {
        for width in [240.0, 300.0, 420.0] {
            assert_eq!(
                super::chat_width_from_fraction(super::chat_width_fraction(width)),
                width
            );
        }
        assert_eq!(super::chat_width_from_fraction(2.0), 420.0);
        assert_eq!(super::chat_width_from_fraction(-1.0), 240.0);
    }

    /// The slider that broke: dragging the width slider wrote the text size
    /// because the drag path had its own hard-coded call. Both paths now go
    /// through one edit, and this checks that each edit moves only its field.
    #[test]
    fn each_settings_slider_edits_only_its_own_setting() {
        use super::{SettingsSlider, SliderEdit, apply_slider_edit, slider_edit};

        let mut settings = spectate_store::Settings::default();
        let text = settings.chat_density;
        let width = settings.chat_width;

        assert!(matches!(
            slider_edit(SettingsSlider::ChatText, 0.5),
            SliderEdit::ChatText(_)
        ));
        assert!(matches!(
            slider_edit(SettingsSlider::ChatWidth, 0.5),
            SliderEdit::ChatWidth(_)
        ));

        apply_slider_edit(&mut settings, slider_edit(SettingsSlider::ChatWidth, 0.5));
        assert_eq!(settings.chat_width, 330.0);
        assert_eq!(settings.chat_density, text);

        apply_slider_edit(&mut settings, slider_edit(SettingsSlider::ChatText, 1.0));
        assert_eq!(settings.chat_density, spectate_store::MAX_CHAT_SCALE);
        assert_eq!(settings.chat_width, 330.0);
        assert_ne!(settings.chat_width, width);
    }

    /// Keep is the answer that writes nothing, so the saved file is byte for
    /// byte what it was. Accept returns the store's defaults.
    #[test]
    fn keeping_a_reset_leaves_the_saved_file_untouched() {
        use spectate_store::{Settings, load, save};

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("spectate-reset-ui-{nanos}"));
        let path = dir.join("settings.json");
        let saved = Settings {
            volume: 25.0,
            chat_density: 15.0,
            hardware_decode: false,
            ..Settings::default()
        };
        save(&path, &saved).unwrap();
        let before = std::fs::read(&path).unwrap();

        assert!(super::reset_answered(false, &saved).is_none());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(load(&path).unwrap(), saved);

        let next = super::reset_answered(true, &saved).unwrap();
        assert_eq!(next.volume, Settings::default().volume);
        assert_eq!(next.chat_density, Settings::default().chat_density);
        assert!(next.hardware_decode);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The row's line and the dialog body are the promise a reset must keep. This resets a profile
    /// that has every record, then checks each kept group and the word the
    /// line uses for it against the same answer.
    #[test]
    fn the_reset_line_names_what_a_reset_keeps() {
        use spectate_store::{ChannelPrefs, LastIdentity, Settings, VodHistoryEntry};

        let mut before = Settings {
            channel: "Tarik".to_string(),
            twitch_client_id: "abc123".to_string(),
            volume: 25.0,
            ..Settings::default()
        };
        before.last_identity = Some(LastIdentity {
            login: "viewer".to_string(),
            display_name: "Viewer".to_string(),
            avatar_url: "https://example.test/avatar.png".to_string(),
            created_at: "2014-09-12T01:23:45Z".to_string(),
        });
        before.favorite_channels.insert("tarik".to_string());
        before.channel_prefs.insert(
            "tarik".to_string(),
            ChannelPrefs {
                quality: Some("720p60".to_string()),
                volume: Some(40.0),
                muted: Some(false),
                ..ChannelPrefs::default()
            },
        );
        before
            .vod_positions
            .insert("2943617316".to_string(), 1800.0);
        before.vod_history.push(VodHistoryEntry {
            id: "2943617316".to_string(),
            channel: "shroud".to_string(),
            title: "Late night raid".to_string(),
            length_seconds: 7200,
            published_at: "2026-11-20T02:00:00Z".to_string(),
            thumbnail_url: "https://example.test/thumb.jpg".to_string(),
            game: None,
        });

        let kept = super::reset_answered(true, &before).unwrap();

        for (stays, word) in [
            (
                kept.last_identity == before.last_identity
                    && kept.twitch_client_id == before.twitch_client_id,
                "login",
            ),
            (
                kept.channel == before.channel
                    && kept.favorite_channels == before.favorite_channels
                    && kept.channel_prefs == before.channel_prefs,
                "channels",
            ),
            (kept.vod_history == before.vod_history, "history"),
            (kept.vod_positions == before.vod_positions, "VOD positions"),
        ] {
            assert!(stays, "the reset dropped what the line promises: {word}");
            assert!(
                super::RESET_SETTINGS_LINE.contains(word)
                    && super::RESET_CONFIRM_BODY.contains(word),
                "the row line or the dialog does not name {word}"
            );
        }
        assert_eq!(kept.volume, spectate_store::MAX_VOLUME);
    }

    /// Every reset lands on the value the store documents, changes only its
    /// own field, and is offered only while it would change something. Those
    /// constants are also what serde uses for a missing field, so a reset and
    /// a fresh install cannot drift apart.
    #[test]
    fn each_reset_restores_its_documented_default() {
        use super::SettingReset;

        let resets = [
            SettingReset::ChatText,
            SettingReset::ChatWidth,
            SettingReset::ChatTimestamps,
            SettingReset::HardwareDecode,
        ];
        let defaults = spectate_store::Settings::default();
        assert_eq!(defaults.chat_density, spectate_store::DEFAULT_CHAT_SCALE);
        assert_eq!(defaults.chat_width, spectate_store::DEFAULT_CHAT_WIDTH);
        assert_eq!(
            defaults.chat_timestamps,
            spectate_store::DEFAULT_CHAT_TIMESTAMPS
        );
        assert_eq!(
            defaults.hardware_decode,
            spectate_store::DEFAULT_HARDWARE_DECODE
        );

        for reset in resets {
            assert!(
                !reset.changes(&defaults),
                "{reset:?} is offered at its own default"
            );
        }

        let mut settings = defaults.clone();
        settings.chat_density = spectate_store::MAX_CHAT_SCALE;
        settings.chat_width = spectate_store::MAX_CHAT_WIDTH;
        settings.chat_timestamps = true;
        settings.hardware_decode = false;
        // An unrelated field stays off its default, so a reset that wrote more
        // than its own setting would show up here.
        settings.volume = 55.0;

        for reset in resets {
            assert!(
                reset.changes(&settings),
                "{reset:?} is missing while off its default"
            );
        }
        for reset in resets {
            reset.apply(&mut settings);
        }

        assert_eq!(settings.chat_density, spectate_store::DEFAULT_CHAT_SCALE);
        assert_eq!(settings.chat_width, spectate_store::DEFAULT_CHAT_WIDTH);
        assert_eq!(
            settings.chat_timestamps,
            spectate_store::DEFAULT_CHAT_TIMESTAMPS
        );
        assert_eq!(
            settings.hardware_decode,
            spectate_store::DEFAULT_HARDWARE_DECODE
        );
        assert_eq!(settings.volume, 55.0);
    }

    #[test]
    fn a_reset_is_offered_only_while_it_would_change_the_value() {
        use super::SettingReset;

        let mut settings = spectate_store::Settings::default();
        assert!(!SettingReset::ChatText.changes(&settings));
        settings.chat_density = spectate_store::DEFAULT_CHAT_SCALE + 1.0;
        assert!(SettingReset::ChatText.changes(&settings));
        SettingReset::ChatText.apply(&mut settings);
        assert!(!SettingReset::ChatText.changes(&settings));

        // A width inside the setter's half-pixel tolerance is a write the
        // setter drops, so the row must not offer a reset for it.
        settings.chat_width = spectate_store::DEFAULT_CHAT_WIDTH + 0.4;
        assert!(!SettingReset::ChatWidth.changes(&settings));
        settings.chat_width = spectate_store::DEFAULT_CHAT_WIDTH + 0.5;
        assert!(SettingReset::ChatWidth.changes(&settings));
        SettingReset::ChatWidth.apply(&mut settings);
        assert!(!SettingReset::ChatWidth.changes(&settings));

        assert!(!SettingReset::ChatTimestamps.changes(&settings));
        settings.chat_timestamps = true;
        assert!(SettingReset::ChatTimestamps.changes(&settings));
        SettingReset::ChatTimestamps.apply(&mut settings);
        assert!(!SettingReset::ChatTimestamps.changes(&settings));

        assert!(!SettingReset::HardwareDecode.changes(&settings));
        settings.hardware_decode = false;
        assert!(SettingReset::HardwareDecode.changes(&settings));
        SettingReset::HardwareDecode.apply(&mut settings);
        assert!(!SettingReset::HardwareDecode.changes(&settings));
    }

    /// The text row reads in whole pixels, so the slider commits whole pixels:
    /// the readout, the stored value, and the rendered chat text are the same
    /// number, and the reset is offered only when that number differs.
    #[test]
    fn the_text_slider_commits_whole_pixels() {
        use super::{SettingsSlider, SliderEdit, slider_edit};

        for fraction in [0.0, 0.05, 0.2, 0.5, 0.73, 1.0] {
            let SliderEdit::ChatText(scale) = slider_edit(SettingsSlider::ChatText, fraction)
            else {
                panic!("the text slider must edit the text size");
            };
            assert_eq!(scale, scale.round(), "{fraction} produced {scale}");
            assert!(
                (spectate_store::MIN_CHAT_SCALE..=spectate_store::MAX_CHAT_SCALE).contains(&scale),
                "{fraction} produced {scale}"
            );
        }
    }

    /// A held button only drives the slider whose track took the press. gpui
    /// reports the left button for the whole window, so without this guard a
    /// press that began on the label or the reset would write a value once the
    /// pointer crossed a track.
    #[test]
    fn a_drag_only_moves_the_slider_it_started_on() {
        use super::{SettingsSlider, slider_accepts_drag};

        assert!(!slider_accepts_drag(None, SettingsSlider::ChatText));
        assert!(!slider_accepts_drag(None, SettingsSlider::ChatWidth));
        assert!(slider_accepts_drag(
            Some(SettingsSlider::ChatText),
            SettingsSlider::ChatText
        ));
        assert!(slider_accepts_drag(
            Some(SettingsSlider::ChatWidth),
            SettingsSlider::ChatWidth
        ));
        assert!(!slider_accepts_drag(
            Some(SettingsSlider::ChatWidth),
            SettingsSlider::ChatText
        ));
    }

    /// The held press ends on a release, on a window that goes inactive, and on
    /// a pointer that leaves the window, because none of those can deliver the
    /// rest of the drag. A move keeps the press, so the pointer can leave the
    /// track and come back without the value jumping to the pointer.
    #[test]
    fn a_slider_press_ends_on_every_kind_of_release() {
        use super::{
            SettingsSlider, SliderPointer, next_slider_drag, pointer_over_window,
            slider_accepts_drag,
        };

        let text = super::next_slider_drag(None, SliderPointer::Press(SettingsSlider::ChatText));
        assert_eq!(text, Some(SettingsSlider::ChatText));

        let held = next_slider_drag(text, SliderPointer::Move);
        assert_eq!(held, Some(SettingsSlider::ChatText));
        assert!(slider_accepts_drag(held, SettingsSlider::ChatText));

        let width = next_slider_drag(held, SliderPointer::Press(SettingsSlider::ChatWidth));
        assert_eq!(width, Some(SettingsSlider::ChatWidth));
        assert!(!slider_accepts_drag(width, SettingsSlider::ChatText));

        let released = next_slider_drag(held, SliderPointer::Release);
        assert_eq!(released, None);
        assert!(!slider_accepts_drag(released, SettingsSlider::ChatText));
        assert!(!slider_accepts_drag(
            next_slider_drag(None, SliderPointer::Move),
            SettingsSlider::ChatWidth
        ));

        // The pointer over the window keeps the press; outside it, or on a
        // window that is not active, the press cannot be held any longer.
        assert!(pointer_over_window(0.0, 0.0, 1200.0, 800.0));
        assert!(pointer_over_window(1199.0, 799.0, 1200.0, 800.0));
        assert!(!pointer_over_window(-1.0, 400.0, 1200.0, 800.0));
        assert!(!pointer_over_window(400.0, 801.0, 1200.0, 800.0));
    }

    /// The Tab order is one list with no repeated stop, one entry per shell
    /// control, and chips numbered from zero. A control that is not painted is
    /// not in the list, because the list is built from the same conditions the
    /// paint code uses.
    #[test]
    fn the_tab_order_has_no_repeats_and_no_hidden_stops() {
        use super::{FocusStop, ShellControl, focus_order};

        let player = super::player_bar_keys::ALL;
        let stops = focus_order(&player, true, 3, true, &ShellControl::ALL);

        let mut seen = Vec::new();
        for stop in &stops {
            assert!(!seen.contains(stop), "{stop:?} appears twice");
            seen.push(*stop);
        }
        assert_eq!(
            stops.len(),
            1 + player.len() + 1 + 3 + 1 + ShellControl::ALL.len()
        );
        for control in ShellControl::ALL {
            assert_eq!(
                stops
                    .iter()
                    .filter(|stop| **stop == FocusStop::Shell(control))
                    .count(),
                1,
                "{control:?} is missing or repeated"
            );
        }

        // Nothing painted means nothing to stop on.
        assert_eq!(
            focus_order(&[], false, 0, false, &[]),
            vec![FocusStop::Field]
        );
    }

    /// Every branch of the login card has its own controls, and each branch's
    /// stop list holds each painted control once, starts on the tab group, and
    /// ends on Close. A control from another branch is never a stop.
    #[test]
    fn the_login_card_stops_cover_every_visible_control_once() {
        use super::{LoginControl, LoginMethod, login_method_step, login_stops};

        let token = login_stops(LoginMethod::Token, true, false);
        assert_eq!(
            token,
            vec![
                LoginControl::Method,
                LoginControl::OpenTwitch,
                LoginControl::Paste,
                LoginControl::LogIn,
                LoginControl::UsePairing,
                LoginControl::Cancel,
                LoginControl::Close,
            ]
        );
        assert!(!token.contains(&LoginControl::GetCode));
        assert!(!token.contains(&LoginControl::CopyCode));

        let setup = login_stops(LoginMethod::Pairing, false, false);
        assert_eq!(
            setup,
            vec![
                LoginControl::Method,
                LoginControl::OpenAppConsole,
                LoginControl::Paste,
                LoginControl::SaveClientId,
                LoginControl::UseToken,
                LoginControl::Cancel,
                LoginControl::Close,
            ]
        );
        assert!(!setup.contains(&LoginControl::LogIn));

        let code = login_stops(LoginMethod::Pairing, true, true);
        assert_eq!(
            code,
            vec![
                LoginControl::Method,
                LoginControl::CopyCode,
                LoginControl::Activate,
                LoginControl::NewCode,
                LoginControl::ChangeClientId,
                LoginControl::Cancel,
                LoginControl::Close,
            ]
        );

        let waiting = login_stops(LoginMethod::Pairing, true, false);
        assert_eq!(
            waiting,
            vec![
                LoginControl::Method,
                LoginControl::GetCode,
                LoginControl::UseToken,
                LoginControl::ChangeClientId,
                LoginControl::Cancel,
                LoginControl::Close,
            ]
        );

        for stops in [token, setup, code, waiting] {
            let mut seen = Vec::new();
            for stop in &stops {
                assert!(!seen.contains(stop), "{stop:?} appears twice");
                seen.push(*stop);
            }
            assert_eq!(stops.first(), Some(&LoginControl::Method));
            assert_eq!(stops.last(), Some(&LoginControl::Close));
        }

        // Left and Right change the tab, both ways round. Any other key
        // leaves it alone.
        assert_eq!(
            login_method_step(LoginMethod::Pairing, "right"),
            Some(LoginMethod::Token)
        );
        assert_eq!(
            login_method_step(LoginMethod::Token, "left"),
            Some(LoginMethod::Pairing)
        );
        assert_eq!(
            login_method_step(LoginMethod::Pairing, "left"),
            Some(LoginMethod::Token)
        );
        assert_eq!(login_method_step(LoginMethod::Token, "enter"), None);
    }

    /// One keyboard press on a slider, through the same edit a drag uses.
    fn press_slider(
        kind: super::SettingsSlider,
        settings: &mut spectate_store::Settings,
        action: super::SliderAction,
    ) {
        let fraction = super::slider_key_fraction(kind, settings, action);
        super::apply_slider_edit(settings, super::slider_edit(kind, fraction));
    }

    /// The keyboard is the pointer path's twin: a press becomes a slider edit,
    /// so a key moves only the setting its own slider names, and Home and End
    /// land on the ends of the row's range.
    #[test]
    fn the_text_slider_steps_without_touching_the_panel_width() {
        use super::{SettingsSlider, SliderAction};
        use spectate_store::{MAX_CHAT_SCALE, MIN_CHAT_SCALE};

        let right = SliderAction::Step {
            forward: true,
            large: false,
        };
        let left = SliderAction::Step {
            forward: false,
            large: false,
        };
        let right_large = SliderAction::Step {
            forward: true,
            large: true,
        };
        let left_large = SliderAction::Step {
            forward: false,
            large: true,
        };

        let mut settings = spectate_store::Settings::default();
        let width = settings.chat_width;

        press_slider(SettingsSlider::ChatText, &mut settings, right);
        assert_eq!(settings.chat_density, 13.0);
        assert_eq!(
            settings.chat_width, width,
            "a text step moved the panel width"
        );

        press_slider(SettingsSlider::ChatText, &mut settings, left);
        assert_eq!(settings.chat_density, 12.0);
        press_slider(SettingsSlider::ChatText, &mut settings, right_large);
        assert_eq!(settings.chat_density, 14.0);
        press_slider(SettingsSlider::ChatText, &mut settings, left_large);
        assert_eq!(settings.chat_density, 12.0);

        press_slider(SettingsSlider::ChatText, &mut settings, SliderAction::Max);
        assert_eq!(settings.chat_density, MAX_CHAT_SCALE);
        press_slider(SettingsSlider::ChatText, &mut settings, right);
        assert_eq!(
            settings.chat_density, MAX_CHAT_SCALE,
            "a text step left the range"
        );

        press_slider(SettingsSlider::ChatText, &mut settings, SliderAction::Min);
        assert_eq!(settings.chat_density, MIN_CHAT_SCALE);
        press_slider(SettingsSlider::ChatText, &mut settings, left);
        assert_eq!(
            settings.chat_density, MIN_CHAT_SCALE,
            "a text step left the range"
        );
        assert_eq!(
            settings.chat_width, width,
            "a text step moved the panel width"
        );
    }

    #[test]
    fn the_width_slider_steps_without_touching_the_text_size() {
        use super::{SettingsSlider, SliderAction};
        use spectate_store::{MAX_CHAT_WIDTH, MIN_CHAT_WIDTH};

        let right = SliderAction::Step {
            forward: true,
            large: false,
        };
        let left = SliderAction::Step {
            forward: false,
            large: false,
        };
        let right_large = SliderAction::Step {
            forward: true,
            large: true,
        };
        let left_large = SliderAction::Step {
            forward: false,
            large: true,
        };

        let mut settings = spectate_store::Settings::default();
        let text = settings.chat_density;

        press_slider(SettingsSlider::ChatWidth, &mut settings, right);
        assert_eq!(settings.chat_width, 305.0);
        assert_eq!(
            settings.chat_density, text,
            "a width step moved the text size"
        );

        press_slider(SettingsSlider::ChatWidth, &mut settings, left);
        assert_eq!(settings.chat_width, 300.0);
        press_slider(SettingsSlider::ChatWidth, &mut settings, right_large);
        assert_eq!(settings.chat_width, 320.0);
        press_slider(SettingsSlider::ChatWidth, &mut settings, left_large);
        assert_eq!(settings.chat_width, 300.0);

        press_slider(SettingsSlider::ChatWidth, &mut settings, SliderAction::Max);
        assert_eq!(settings.chat_width, MAX_CHAT_WIDTH);
        press_slider(SettingsSlider::ChatWidth, &mut settings, right);
        assert_eq!(
            settings.chat_width, MAX_CHAT_WIDTH,
            "a width step left the range"
        );

        press_slider(SettingsSlider::ChatWidth, &mut settings, SliderAction::Min);
        assert_eq!(settings.chat_width, MIN_CHAT_WIDTH);
        press_slider(SettingsSlider::ChatWidth, &mut settings, left);
        assert_eq!(
            settings.chat_width, MIN_CHAT_WIDTH,
            "a width step left the range"
        );
        assert_eq!(
            settings.chat_density, text,
            "a width step moved the text size"
        );
    }

    /// One keyboard press read through the sheet's own routing, so the test
    /// covers the key the window sees and not only the action it becomes.
    fn press_key(kind: super::SettingsSlider, settings: &mut spectate_store::Settings, key: &str) {
        let Some((kind, action)) = super::slider_key_move(Some(kind), key, false) else {
            panic!("{key} must move its own slider");
        };
        press_slider(kind, settings, action);
    }

    /// Home and End land on the ends of the row that holds the keyboard, and
    /// leave the other row where it was.
    #[test]
    fn home_and_end_reach_the_ends_of_both_sliders() {
        use super::SettingsSlider;
        use spectate_store::{MAX_CHAT_SCALE, MAX_CHAT_WIDTH, MIN_CHAT_SCALE, MIN_CHAT_WIDTH};

        let mut settings = spectate_store::Settings::default();
        let width = settings.chat_width;

        press_key(SettingsSlider::ChatText, &mut settings, "home");
        assert_eq!(settings.chat_density, MIN_CHAT_SCALE);
        assert_eq!(
            settings.chat_width, width,
            "a text press moved the panel width"
        );

        press_key(SettingsSlider::ChatText, &mut settings, "end");
        assert_eq!(settings.chat_density, MAX_CHAT_SCALE);
        assert_eq!(
            settings.chat_width, width,
            "a text press moved the panel width"
        );

        let text = settings.chat_density;
        press_key(SettingsSlider::ChatWidth, &mut settings, "home");
        assert_eq!(settings.chat_width, MIN_CHAT_WIDTH);
        assert_eq!(
            settings.chat_density, text,
            "a width press moved the text size"
        );

        press_key(SettingsSlider::ChatWidth, &mut settings, "end");
        assert_eq!(settings.chat_width, MAX_CHAT_WIDTH);
        assert_eq!(
            settings.chat_density, text,
            "a width press moved the text size"
        );
    }

    /// The key reaches the focused slider only. With no slider holding the
    /// keyboard, Home and End move nothing.
    #[test]
    fn home_and_end_do_nothing_on_a_slider_that_is_not_focused() {
        use super::{SettingsSlider, SliderAction, slider_key_move};

        for key in ["home", "end", "left", "right", "pageup"] {
            assert!(
                slider_key_move(None, key, false).is_none(),
                "{key} moved an unfocused slider"
            );
            assert!(
                slider_key_move(None, key, true).is_none(),
                "{key} moved an unfocused slider"
            );
        }

        // The guard lets a key through to the slider it names, so the test
        // would catch a guard that refused every press.
        assert!(matches!(
            slider_key_move(Some(SettingsSlider::ChatWidth), "home", false),
            Some((SettingsSlider::ChatWidth, SliderAction::Min))
        ));
        assert!(matches!(
            slider_key_move(Some(SettingsSlider::ChatWidth), "end", true),
            Some((SettingsSlider::ChatWidth, SliderAction::Max))
        ));
    }

    /// A stored value from an older build can sit outside the range. Home and
    /// End still write the clamped end of the row.
    #[test]
    fn a_home_or_end_press_writes_the_clamped_value() {
        use super::SettingsSlider;
        use spectate_store::{MAX_CHAT_SCALE, MAX_CHAT_WIDTH, MIN_CHAT_SCALE, MIN_CHAT_WIDTH};

        let mut settings = spectate_store::Settings {
            chat_width: MAX_CHAT_WIDTH + 50.0,
            ..Default::default()
        };
        press_key(SettingsSlider::ChatWidth, &mut settings, "end");
        assert_eq!(settings.chat_width, MAX_CHAT_WIDTH);

        settings.chat_density = MIN_CHAT_SCALE - 3.0;
        press_key(SettingsSlider::ChatText, &mut settings, "home");
        assert_eq!(settings.chat_density, MIN_CHAT_SCALE);

        settings.chat_density = MAX_CHAT_SCALE + 3.0;
        press_key(SettingsSlider::ChatText, &mut settings, "end");
        assert_eq!(settings.chat_density, MAX_CHAT_SCALE);

        settings.chat_width = MIN_CHAT_WIDTH - 50.0;
        press_key(SettingsSlider::ChatWidth, &mut settings, "home");
        assert_eq!(settings.chat_width, MIN_CHAT_WIDTH);
    }

    /// The player volume slider reads 0 to 100, so Home and End land on the
    /// ends of the track and every other key leaves it alone.
    #[test]
    fn the_volume_slider_end_keys_are_the_two_ends() {
        assert_eq!(super::volume_end("home"), Some(0.0));
        assert_eq!(super::volume_end("end"), Some(super::VOLUME_MAX));
        assert_eq!(super::volume_end("up"), None);
        assert_eq!(super::volume_end("left"), None);
        assert_eq!(super::volume_end("m"), None);

        assert_eq!(
            super::volume_slider_fraction(super::volume_end("end").unwrap()),
            1.0
        );
        assert_eq!(
            super::volume_slider_fraction(super::volume_end("home").unwrap()),
            0.0
        );
    }

    #[test]
    fn chat_send_times_read_as_a_local_clock() {
        assert_eq!(super::chat_clock(0, 0), "00:00");
        assert_eq!(super::chat_clock(12 * 3_600_000, 0), "12:00");
        assert_eq!(super::chat_clock(0, 3_600), "01:00");
        assert_eq!(super::chat_clock(0, -3_600), "23:00");
        assert_eq!(super::chat_clock(1_760_000_000_000, 0), "08:53");
        // The same instant is an hour later once the offset moves for DST.
        assert_eq!(super::chat_clock(1_760_000_000_000, 3_600), "09:53");
    }

    #[test]
    fn a_channel_switch_clears_the_emote_owners() {
        let mut owners = std::collections::HashMap::from([
            ("25".to_string(), Some("first-channel".to_string())),
            ("1902".to_string(), None),
        ]);

        super::clear_emote_owners(&mut owners);

        assert!(owners.is_empty());
    }

    #[test]
    fn the_audio_rendition_is_the_only_audio_only_choice() {
        assert!(super::audio_only_for("audio_only"));
        assert!(!super::audio_only_for("chunked"));
        assert!(!super::audio_only_for("720p60"));
    }

    #[test]
    fn settings_save_waits_for_the_debounce_window() {
        let delay = std::time::Duration::from_millis(500);
        assert!(!super::settings_save_due(
            false,
            false,
            std::time::Duration::from_secs(1),
            delay
        ));
        assert!(!super::settings_save_due(
            true,
            true,
            std::time::Duration::from_secs(1),
            delay
        ));
        assert!(super::settings_save_due(
            true,
            false,
            std::time::Duration::from_millis(500),
            delay
        ));
    }

    /// A drag changes the rectangle on every pixel. Each change marks the
    /// settings, and the debounce writes the file once, after the window stops.
    #[test]
    fn a_window_drag_writes_once_when_it_settles() {
        use crate::placement;
        use spectate_store::WindowSize;

        let start = WindowSize {
            width: 1200.0,
            height: 800.0,
            x: Some(0.0),
            y: Some(0.0),
            maximized: false,
        };
        let mut saved = Some(start);
        let mut dirty = false;
        let mut dirty_at = Instant::now();
        let mut writes = 0;

        for step in 1..=400 {
            let next = WindowSize {
                width: 1200.0 + step as f32,
                ..start
            };
            if placement::saves_geometry(saved, next) {
                saved = Some(next);
                super::mark_settings_dirty(&mut dirty, &mut dirty_at);
            }
            // The 250ms poll runs while the window is still moving, so the
            // write is never due in the middle of the drag.
            if super::settings_save_due(
                dirty,
                false,
                Duration::from_millis(250),
                super::SETTINGS_SAVE_DELAY,
            ) {
                writes += 1;
                dirty = false;
            }
        }

        assert_eq!(writes, 0);
        assert!(super::settings_save_due(
            dirty,
            false,
            super::SETTINGS_SAVE_DELAY,
            super::SETTINGS_SAVE_DELAY,
        ));
        writes += 1;
        dirty = false;

        // Recording the settled rectangle again queues no second write.
        assert!(!placement::saves_geometry(saved, saved.unwrap()));
        assert!(!dirty);
        assert_eq!(writes, 1);
    }

    fn stream_info(live: bool, started_at: Option<u64>) -> super::StreamMetadata {
        super::StreamMetadata {
            channel: "pge4".to_string(),
            display_name: None,
            exists: true,
            live,
            title: None,
            game: None,
            viewers: None,
            started_at,
        }
    }

    #[test]
    fn uptime_reads_minutes_and_hours() {
        assert_eq!(super::format_uptime(0), "0m");
        assert_eq!(super::format_uptime(59), "0m");
        assert_eq!(super::format_uptime(14 * 60 + 30), "14m");
        assert_eq!(super::format_uptime(3_600), "1h 00m");
        assert_eq!(super::format_uptime(3_600 + 5 * 60), "1h 05m");
        assert_eq!(super::format_uptime(6 * 3_600 + 43 * 60), "6h 43m");
    }

    #[test]
    fn the_uptime_follows_the_stream_start() {
        assert_eq!(
            super::stream_uptime_seconds(&stream_info(true, Some(1_000)), 1_600),
            Some(600)
        );
        assert_eq!(
            super::stream_uptime_seconds(&stream_info(true, Some(1_000)), 900),
            Some(0)
        );
        assert_eq!(
            super::stream_uptime_seconds(&stream_info(false, Some(1_000)), 1_600),
            None
        );
        assert_eq!(
            super::stream_uptime_seconds(&stream_info(true, None), 1_600),
            None
        );
    }

    #[test]
    fn the_followed_cursor_clamps_at_both_ends() {
        assert_eq!(super::next_follow_index(None, 1, 0), None);
        assert_eq!(super::next_follow_index(None, -1, 0), None);
        assert_eq!(super::next_follow_index(None, 1, 4), Some(0));
        assert_eq!(super::next_follow_index(None, -1, 4), Some(3));
        assert_eq!(super::next_follow_index(Some(1), 1, 4), Some(2));
        assert_eq!(super::next_follow_index(Some(1), -1, 4), Some(0));
        assert_eq!(super::next_follow_index(Some(0), -1, 4), Some(0));
        assert_eq!(super::next_follow_index(Some(3), 1, 4), Some(3));
        assert_eq!(super::next_follow_index(Some(9), 1, 4), Some(3));
    }

    fn followed_channel(login: &str, live: bool, viewers: u64) -> super::FollowedChannel {
        super::FollowedChannel {
            id: login.to_string(),
            login: login.to_string(),
            name: login.to_string(),
            avatar_url: String::new(),
            live,
            title: None,
            game: None,
            viewers,
            thumbnail_url: None,
        }
    }

    #[test]
    fn favourites_lead_their_own_half_of_the_followed_list() {
        let favorites =
            std::collections::BTreeSet::from(["live-fav".to_string(), "offline-fav".to_string()]);
        let mut followed = vec![
            followed_channel("busy", true, 9000),
            followed_channel("live-fav", true, 20),
            followed_channel("zulu", false, 0),
            followed_channel("offline-fav", false, 0),
            followed_channel("alpha", false, 0),
        ];

        super::sort_followed_channels(&favorites, &mut followed);

        let logins: Vec<&str> = followed
            .iter()
            .map(|channel| channel.login.as_str())
            .collect();
        assert_eq!(logins, ["live-fav", "busy", "offline-fav", "alpha", "zulu"]);
    }

    #[test]
    fn a_muted_range_covers_its_own_half_open_span() {
        let segments = [super::MutedSegment {
            offset: 60.0,
            duration: 30.0,
        }];

        assert_eq!(super::muted_range_at(&segments, 59.5), None);
        assert_eq!(super::muted_range_at(&segments, 60.0), Some((60.0, 90.0)));
        assert_eq!(super::muted_range_at(&segments, 89.5), Some((60.0, 90.0)));
        assert_eq!(super::muted_range_at(&segments, 90.0), None);
    }

    #[test]
    fn the_splash_holds_for_the_first_follow_refresh_then_fades_out() {
        assert_eq!(super::splash_amount(std::time::Duration::ZERO, None), 1.0);
        assert_eq!(super::splash_amount(super::BOOT_CEILING, None), 1.0);
        assert_eq!(
            super::splash_amount(super::BOOT_CEILING + super::BOOT_FADE, None),
            0.0
        );

        let ready = std::time::Duration::from_millis(1200);
        let fade_start = ready + super::BOOT_SETTLE;
        assert_eq!(super::splash_amount(ready, Some(ready)), 1.0);
        let half = super::splash_amount(fade_start + super::BOOT_FADE / 2, Some(ready));
        assert!(half > 0.0 && half < 1.0);
        assert_eq!(
            super::splash_amount(fade_start + super::BOOT_FADE, Some(ready)),
            0.0
        );

        // A fast login still keeps the splash's minimum hold.
        let early = std::time::Duration::from_millis(100);
        assert_eq!(
            super::splash_amount(std::time::Duration::from_millis(500), Some(early)),
            1.0
        );

        // Readiness past the ceiling still fades at the ceiling.
        let late = super::BOOT_CEILING + std::time::Duration::from_secs(2);
        assert_eq!(super::splash_amount(super::BOOT_CEILING, Some(late)), 1.0);
        assert_eq!(
            super::splash_amount(super::BOOT_CEILING + super::BOOT_FADE, Some(late)),
            0.0
        );
    }

    #[test]
    fn chat_is_available_on_live_and_replayed_vods_only() {
        assert!(super::chat_available_for(false, false, false));
        assert!(super::chat_available_for(false, true, true));
        assert!(!super::chat_available_for(false, true, false));
        assert!(!super::chat_available_for(true, false, true));
    }

    #[test]
    fn fullscreen_chat_ignores_the_normal_chat_state() {
        assert!(super::chat_visible_in(true, true, false));
        assert!(!super::chat_visible_in(true, false, true));
        assert!(super::chat_visible_in(false, true, true));
        assert!(!super::chat_visible_in(false, true, false));
    }

    #[test]
    fn fullscreen_chat_column_excludes_the_archive_list() {
        assert!(super::fullscreen_chat_column(true, false, false));
        assert!(!super::fullscreen_chat_column(true, true, false));
        assert!(!super::fullscreen_chat_column(true, false, true));
        assert!(!super::fullscreen_chat_column(false, false, false));
    }

    #[test]
    fn a_drag_from_elsewhere_does_not_open_the_scrub_preview() {
        assert!(super::scrub_preview_on_move(false, false));
        assert!(super::scrub_preview_on_move(true, true));
        assert!(!super::scrub_preview_on_move(true, false));
    }

    #[test]
    fn the_fill_button_survives_every_width_tier() {
        use super::PlayerBarLayout::{Compact, Full, Short, Tiny};

        assert_eq!(Full.fill_label(false), Some("Fill"));
        assert_eq!(Short.fill_label(false), Some("Fill"));
        assert_eq!(Compact.fill_label(false), Some("Fill"));
        assert_eq!(Tiny.fill_label(false), None);
        assert_eq!(Full.fill_label(true), Some("Exit fill"));
        assert_eq!(Tiny.fill_label(true), None);
    }

    #[test]
    fn player_bar_shortens_before_it_hides_controls() {
        use super::PlayerBarLayout::{Compact, Full, Short, Tiny};

        assert_eq!(super::player_bar_layout(super::PLAYER_BAR_FULL_WIDTH), Full);
        assert_eq!(
            super::player_bar_layout(super::PLAYER_BAR_FULL_WIDTH - 1.0),
            Short
        );
        assert_eq!(
            super::player_bar_layout(super::PLAYER_BAR_SHORT_WIDTH),
            Short
        );
        assert_eq!(
            super::player_bar_layout(super::PLAYER_BAR_SHORT_WIDTH - 1.0),
            Compact
        );
        assert_eq!(
            super::player_bar_layout(super::PLAYER_BAR_COMPACT_WIDTH),
            Compact
        );
        assert_eq!(
            super::player_bar_layout(super::PLAYER_BAR_COMPACT_WIDTH - 1.0),
            Tiny
        );
        assert_eq!(super::player_bar_layout(300.0), Tiny);
    }

    #[test]
    fn a_narrow_vod_channel_bar_uses_short_actions() {
        assert!(super::channel_bar_is_compact(899.0));
        assert!(!super::channel_bar_is_compact(
            super::CHANNEL_BAR_COMPACT_WIDTH
        ));
        assert!(!super::channel_bar_is_compact(1200.0));
    }

    #[test]
    fn a_compact_channel_bar_uses_a_short_chat_label() {
        assert_eq!(super::channel_chat_label(true, false), "Chat");
        assert_eq!(super::channel_chat_label(true, true), "Chat");
        assert_eq!(super::channel_chat_label(false, false), "Show chat");
        assert_eq!(super::channel_chat_label(false, true), "Hide chat");
    }

    #[test]
    fn the_channel_identity_keeps_its_minimum_width_in_either_sidebar_state() {
        // 640 is the narrowest window, and chat is off below 900, so the
        // channel bar row is the window less the sidebar. The row's padding,
        // avatar, and gaps are fixed next to the identity's own minimum.
        for sidebar in [super::SIDEBAR_COLLAPSED_WIDTH, super::SIDEBAR_WIDTH] {
            let identity = 640.0 - sidebar - 2.0 * 18.0 - 46.0 - 2.0 * 14.0;
            assert!(
                identity >= super::CHANNEL_BAR_IDENTITY_MIN_WIDTH,
                "sidebar {sidebar} left the identity {identity}"
            );
        }
    }

    #[test]
    fn chat_follows_only_at_the_end_of_the_list() {
        assert!(super::chat_is_at_bottom(10, 10));
        assert!(!super::chat_is_at_bottom(9, 10));
        assert!(super::chat_is_at_bottom(0, 0));
    }

    #[test]
    fn animated_emotes_share_one_frame_timeline() {
        let delay = std::time::Duration::from_millis(20);
        let total = std::time::Duration::from_millis(60);
        let frame = |elapsed_ms| {
            super::animated_frame(
                std::time::Duration::from_millis(elapsed_ms),
                3,
                total,
                |_| delay,
            )
        };

        assert_eq!(frame(0), 0);
        assert_eq!(frame(19), 0);
        assert_eq!(frame(20), 1);
        assert_eq!(frame(45), 2);
        assert_eq!(frame(60), 0);
        assert_eq!(frame(65), 0);
        assert_eq!(super::animated_frame(delay, 1, total, |_| delay), 0);
        assert_eq!(
            super::animated_frame(delay, 3, std::time::Duration::ZERO, |_| delay),
            0
        );
    }

    #[test]
    fn the_return_button_counts_new_messages() {
        assert_eq!(super::chat_return_label(0), "Back to latest");
        assert_eq!(super::chat_return_label(1), "1 new message");
        assert_eq!(super::chat_return_label(12), "12 new messages");
    }

    #[test]
    fn the_splash_bar_sweeps_and_returns() {
        assert_eq!(super::splash_bar_left(std::time::Duration::ZERO), 0.0);
        let half = super::SPLASH_BAR_CYCLE / 2;
        assert_eq!(
            super::splash_bar_left(half),
            super::SPLASH_BAR_WIDTH - super::SPLASH_BAR_FILL
        );
        assert_eq!(super::splash_bar_left(super::SPLASH_BAR_CYCLE), 0.0);
        let quarter = super::splash_bar_left(super::SPLASH_BAR_CYCLE / 4);
        assert!(quarter > 0.0 && quarter < super::SPLASH_BAR_WIDTH - super::SPLASH_BAR_FILL);
    }

    #[test]
    fn the_muted_label_names_the_whole_stretch() {
        let segments = [
            super::MutedSegment {
                offset: 10.0,
                duration: 5.0,
            },
            super::MutedSegment {
                offset: 15.0,
                duration: 20.0,
            },
            super::MutedSegment {
                offset: 34.0,
                duration: 6.0,
            },
            super::MutedSegment {
                offset: 100.0,
                duration: 10.0,
            },
        ];
        let merged = super::merge_muted(&segments);

        assert_eq!(super::muted_range_at(&merged, 12.0), Some((10.0, 40.0)));
        assert_eq!(super::muted_range_at(&merged, 36.0), Some((10.0, 40.0)));
        assert_eq!(super::muted_range_at(&merged, 105.0), Some((100.0, 110.0)));
        assert_eq!(super::muted_range_at(&merged, 50.0), None);
    }

    #[test]
    fn the_reload_allowance_is_two_per_window() {
        let now = Instant::now();

        assert_eq!(super::next_reload(None, now), Some((now, 1)));
        assert_eq!(super::next_reload(Some((now, 1)), now), Some((now, 2)));
        assert_eq!(
            super::next_reload(Some((now, 2)), now),
            None,
            "a third reload falls back to the full recovery"
        );

        let later = now + Duration::from_secs(31);
        assert_eq!(
            super::next_reload(Some((now, 2)), later),
            Some((later, 1)),
            "a spent allowance refills after the window"
        );
    }

    #[test]
    fn an_offline_channel_ends_the_recovery_ladder() {
        assert!(super::definitive_failure(&spectate_twitch::Error::Offline));
        assert!(super::definitive_failure(&spectate_twitch::Error::NotFound));
        assert!(!super::definitive_failure(&spectate_twitch::Error::Http(
            "reset".to_string()
        )));
        assert!(!super::definitive_failure(&spectate_twitch::Error::Status(
            503,
            String::new()
        )));
    }

    #[test]
    fn a_live_end_of_file_asks_for_a_reconnect() {
        let mut attempts = 0;

        assert!(super::live_end_reached(
            "eof-reached",
            true,
            false,
            false,
            true
        ));
        assert!(super::next_live_end_attempt(&mut attempts));
        assert_eq!(attempts, 1);
    }

    #[test]
    fn a_failed_reconnect_keeps_retrying_until_the_cap() {
        let mut attempts = 0;

        for expected in 1..=super::LIVE_END_RETRIES {
            assert!(super::next_live_end_attempt(&mut attempts));
            assert_eq!(attempts, expected);
        }

        assert!(
            !super::next_live_end_attempt(&mut attempts),
            "the attempt after the cap must give up"
        );
        assert_eq!(attempts, super::LIVE_END_RETRIES);
    }

    #[test]
    fn a_healthy_stretch_gives_the_live_end_retries_back() {
        let mut attempts = super::LIVE_END_RETRIES;

        // The poll clears the count once playback has been healthy.
        super::live_end_reset(&mut attempts);

        assert!(super::next_live_end_attempt(&mut attempts));
        assert_eq!(attempts, 1);
    }

    #[test]
    fn a_vod_end_of_file_keeps_its_own_path() {
        assert!(
            !super::live_end_reached("eof-reached", true, true, false, true),
            "a VOD must not take the live reconnect path"
        );
        assert!(
            !super::live_end_reached("eof-reached", true, false, true, true),
            "a load in flight already owns the attempt"
        );
        assert!(
            !super::live_end_reached("eof-reached", false, false, false, true),
            "only a true eof-reached is an end"
        );
        assert!(
            !super::live_end_reached("pause", true, false, false, true),
            "another property must not reconnect"
        );
    }

    #[test]
    fn hold_frame_paths_are_unique_pngs() {
        let first = super::hold_frame_path();
        let second = super::hold_frame_path();

        assert_ne!(first, second, "two reconnects must not share a file");
        assert_eq!(first.extension().and_then(|ext| ext.to_str()), Some("png"));
        assert!(
            first
                .to_string_lossy()
                .contains(&std::process::id().to_string()),
            "two runs must not share a file"
        );
    }

    fn copy_message(
        name: &str,
        login: &str,
        text: &str,
        sent_at: Option<u64>,
    ) -> super::ChatMessage {
        super::ChatMessage {
            id: format!("{login}:{text}"),
            author: spectate_chat::Author {
                name: name.to_string(),
                login: login.to_string(),
                color: None,
                badges: Vec::new(),
            },
            text: text.to_string(),
            emotes: Vec::new(),
            sent_at,
        }
    }

    #[test]
    fn a_copied_message_carries_the_name_and_text() {
        let message = copy_message("TheUser", "theuser", "Kappa Hello", Some(1_760_000_000_000));

        assert_eq!(
            super::chat_copy_text(&message, false, 0),
            "TheUser: Kappa Hello"
        );
    }

    #[test]
    fn a_raid_row_is_never_the_copy_target() {
        let mut rows: std::collections::VecDeque<super::ChatRow> =
            std::collections::VecDeque::new();
        rows.push_back(super::ChatRow::Message(copy_message(
            "TheUser",
            "theuser",
            "hello",
            Some(1),
        )));
        rows.push_back(super::ChatRow::Raid(spectate_chat::RaidNotice {
            display_name: "Raider".to_string(),
            login: "raider".to_string(),
            viewers: Some(4),
            color: None,
        }));

        assert_eq!(
            super::chat_copy_target(&rows, None).map(|message| message.text.as_str()),
            Some("hello")
        );
    }

    #[test]
    fn a_timestamp_joins_the_copy_only_when_the_chat_shows_one() {
        let message = copy_message("TheUser", "theuser", "Kappa Hello", Some(1_760_000_000_000));

        assert_eq!(
            super::chat_copy_text(&message, true, 0),
            "08:53 TheUser: Kappa Hello"
        );

        let no_time = copy_message("TheUser", "theuser", "Kappa Hello", None);
        assert_eq!(
            super::chat_copy_text(&no_time, true, 0),
            "TheUser: Kappa Hello"
        );
    }

    #[test]
    fn a_copied_username_is_the_login_not_the_display_name() {
        let message = copy_message("TheUser", "theuser", "hello", None);

        assert_eq!(super::chat_copy_username(&message), "theuser");
    }

    #[test]
    fn the_copy_target_is_the_clicked_message_or_the_newest() {
        let mut messages = std::collections::VecDeque::new();
        messages.push_back(super::ChatRow::Message(copy_message(
            "A", "a", "first", None,
        )));
        messages.push_back(super::ChatRow::Message(copy_message(
            "B", "b", "second", None,
        )));
        messages.push_back(super::ChatRow::Message(copy_message(
            "C", "c", "third", None,
        )));

        let focused = super::chat_copy_target(&messages, Some("b:second")).expect("clicked row");
        assert_eq!(focused.text, "second");

        let newest = super::chat_copy_target(&messages, None).expect("newest row");
        assert_eq!(newest.text, "third");

        let gone = super::chat_copy_target(&messages, Some("missing")).expect("newest row");
        assert_eq!(gone.text, "third");

        assert!(super::chat_copy_target(&std::collections::VecDeque::new(), None).is_none());
    }

    /// The Hardware decode row reaches the player through the options every
    /// start uses.
    #[test]
    fn the_hardware_decode_row_sets_the_player_option() {
        let mut settings = spectate_store::Settings::default();
        let path = std::path::PathBuf::from("mpv.exe");

        settings.hardware_decode = false;
        let options = super::playback_options(path.clone(), 7, &settings);
        assert!(!options.hardware_decode);
        assert_eq!(options.wid, Some(7));

        settings.hardware_decode = true;
        assert!(super::playback_options(path, 7, &settings).hardware_decode);
    }

    /// The Local proxy row decides whether a live start opens the proxy. A
    /// debug run can also be opted in with the environment variable, so the
    /// off case is only asserted without it.
    #[test]
    fn the_local_proxy_row_decides_whether_the_proxy_starts() {
        let on = spectate_store::Settings {
            hls_proxy: true,
            ..Default::default()
        };
        assert!(super::hls_proxy_enabled(&on));

        let off = spectate_store::Settings {
            hls_proxy: false,
            ..Default::default()
        };
        if std::env::var_os("SPECTATE_HLS_PROXY").is_none() {
            assert!(!super::hls_proxy_enabled(&off));
        }
    }

    /// The Chat text size row is the scale the chat renders its text at.
    #[test]
    fn the_chat_text_row_sets_the_rendered_text_size() {
        let mut settings = spectate_store::Settings::default();

        for scale in [11.0, 13.0, 15.0] {
            settings.chat_density = scale;
            assert_eq!(
                super::ChatDensity::new(settings.chat_density).font_size(),
                scale
            );
        }
    }

    /// The Chat panel width row is the width of the chat column, held inside
    /// the column's own range.
    #[test]
    fn the_chat_width_row_sets_the_chat_column_width() {
        let stored = spectate_store::Settings {
            chat_width: 360.0,
            ..Default::default()
        };
        assert_eq!(super::chat_column_width(&stored, 300.0), 360.0);

        let wide = spectate_store::Settings {
            chat_width: 900.0,
            ..Default::default()
        };
        assert_eq!(
            super::chat_column_width(&wide, 300.0),
            spectate_store::MAX_CHAT_WIDTH
        );

        let broken = spectate_store::Settings {
            chat_width: f32::NAN,
            ..Default::default()
        };
        assert_eq!(super::chat_column_width(&broken, 280.0), 280.0);
    }

    /// The host is a window with mpv's output inside it. Before the first
    /// frame that output is an unpainted window, so a loaded file hides the
    /// host and only a playback restart may show it again.
    #[test]
    fn the_host_hides_until_mpv_has_a_frame() {
        assert_eq!(
            super::host_change(&super::Event::FileLoaded),
            super::HostChange::Hide
        );
        assert_eq!(
            super::host_change(&super::Event::PlaybackRestart),
            super::HostChange::Show
        );
        assert_eq!(
            super::host_change(&super::Event::EndFile {
                reason: "eof".to_string()
            }),
            super::HostChange::Keep
        );
        assert_eq!(
            super::host_change(&super::Event::Other("seek".to_string())),
            super::HostChange::Keep
        );
    }

    /// The Timestamps row is what puts a send time in front of a message, and
    /// a message with no server time never gets one.
    #[test]
    fn the_timestamps_row_is_what_shows_a_send_time() {
        let sent_at = 1_700_000_000_000;

        assert_eq!(super::chat_send_time(false, Some(sent_at), 0), None);
        assert_eq!(super::chat_send_time(true, None, 0), None);
        assert_eq!(
            super::chat_send_time(true, Some(sent_at), 0),
            Some(super::chat_clock(sent_at, 0))
        );
    }
}

#[cfg(test)]
mod diagnostics_tests {
    use super::{diagnostic_log_tail, redact_diagnostics};

    fn held_secrets() -> Vec<String> {
        vec!["tok_secret_123".to_string(), "client_id_456".to_string()]
    }

    #[test]
    fn a_token_in_the_middle_of_a_line_is_redacted() {
        assert_eq!(
            redact_diagnostics("GET /playlist?token=tok_secret_123&x=1 ok", &held_secrets()),
            "GET /playlist?token=[redacted]&x=1 ok"
        );
    }

    #[test]
    fn a_client_id_is_redacted() {
        assert_eq!(
            redact_diagnostics("client=client_id_456 sent", &held_secrets()),
            "client=[redacted] sent"
        );
    }

    #[test]
    fn an_oauth_string_is_redacted_without_the_app_holding_it() {
        assert_eq!(
            redact_diagnostics("Authorization OAuth oauth:abcDEF123 rest", &[]),
            "Authorization OAuth oauth:[redacted] rest"
        );
    }

    #[test]
    fn a_line_without_a_secret_is_unchanged() {
        assert_eq!(
            redact_diagnostics("channel resolved name=some_channel", &held_secrets()),
            "channel resolved name=some_channel"
        );
    }

    #[test]
    fn the_log_tail_keeps_the_last_twenty_lines() {
        let log = (1..=25)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");

        let tail = diagnostic_log_tail(&log, &held_secrets());

        assert_eq!(tail.lines().count(), 20);
        assert!(
            tail.starts_with("line 6\n"),
            "the oldest kept line is line 6"
        );
        assert!(tail.ends_with("line 25"));
    }
}

#[cfg(test)]
mod login_open_tests {
    use super::{AuthFailure, LoginReason, LoginStart, login_start};

    #[test]
    fn a_refused_expired_or_missing_token_opens_the_token_field() {
        for reason in [
            LoginReason::RefusedToken,
            LoginReason::ExpiredToken,
            LoginReason::MissingToken,
        ] {
            assert_eq!(
                login_start(reason),
                LoginStart::TokenField,
                "wrong tab for {reason:?}"
            );
        }
    }

    #[test]
    fn a_normal_open_keeps_the_pairing_tab() {
        for reason in [LoginReason::FirstRun, LoginReason::SwitchAccount] {
            assert_eq!(
                login_start(reason),
                LoginStart::Pairing,
                "wrong tab for {reason:?}"
            );
        }
    }

    #[test]
    fn a_pasted_refusal_is_not_worded_as_an_expired_session() {
        assert_eq!(
            AuthFailure::TokenRefused.to_string(),
            "Twitch refused this token. Paste a new one."
        );
        assert_eq!(
            AuthFailure::ExpiredNoRefresh.to_string(),
            "Twitch session expired. Paste a new session token."
        );
    }
}
