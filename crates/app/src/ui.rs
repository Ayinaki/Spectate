use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Application, ClickEvent, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Render, SharedString, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, px, rgb, size,
};
use spectate_player::{Event, Mpv, MpvOptions, VideoBackend};
use spectate_store::{Settings, WindowSize};
use spectate_twitch::Client;

use crate::placement::{self, PlacementMode};
use crate::win32;

const CHANNEL_MAX_LEN: usize = 25;
const TOP_BAR_HEIGHT: f32 = 60.0;
const STATUS_BAR_HEIGHT: f32 = 28.0;

pub fn run(settings: Settings, settings_path: PathBuf) {
    Application::new().run(move |cx: &mut App| {
        let mode = placement::mode();
        let placed = placement::initial_bounds(cx, mode, settings.window);
        let (window_bounds, display_id) = match placed {
            Some((bounds, display_id)) => (Some(WindowBounds::Windowed(bounds)), Some(display_id)),
            None => (None, None),
        };

        let options = WindowOptions {
            window_bounds,
            display_id,
            window_min_size: Some(size(px(640.0), px(480.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("Spectate".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| SpectateApp::new(settings, settings_path, mode, window, cx))
        });

        match opened {
            Ok(_) => {
                tracing::info!(?mode, "window opened");
                cx.activate(true);
            }
            Err(err) => {
                tracing::error!(error = %err, "could not open window");
                cx.quit();
            }
        }
    });
}

struct SpectateApp {
    settings: Settings,
    settings_path: PathBuf,
    channel_input: String,
    status: SharedString,
    status_is_error: bool,
    resolve_generation: u64,
    focus_handle: FocusHandle,
    bounds_subscription: Option<Subscription>,
    mpv: Option<Mpv>,
    mpv_path: PathBuf,
    hwnd: Option<isize>,
    video_fitted: bool,
    playing_channel: Option<String>,
}

impl SpectateApp {
    fn new(
        settings: Settings,
        settings_path: PathBuf,
        placement: PlacementMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let channel_input = settings.channel.clone();
        let status = if settings.channel.is_empty() {
            SharedString::from("Type a channel name, then press Enter.")
        } else {
            SharedString::from(format!("Saved channel: {}", settings.channel))
        };

        let hwnd = win32::window_handle(window);
        if hwnd.is_none() {
            tracing::warn!("GPUI window has no Win32 handle");
        }

        let mpv_path = mpv_path();
        tracing::debug!(path = %mpv_path.display(), "mpv executable");

        let mut app = Self {
            settings,
            settings_path,
            channel_input,
            status,
            status_is_error: false,
            resolve_generation: 0,
            focus_handle: cx.focus_handle(),
            bounds_subscription: None,
            mpv: None,
            mpv_path,
            hwnd,
            video_fitted: false,
            playing_channel: None,
        };

        app.bounds_subscription =
            Some(cx.observe_window_bounds(window, move |this, window, _cx| {
                // The forced placement is a development aid, so its size must never
                // become the saved release size.
                if placement == PlacementMode::Saved {
                    this.record_window_size(window);
                }
                this.fit_video();
            }));

        // Keeps mpv events and the child-window fit off the render path.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this.update(cx, |this, cx| this.poll_mpv(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        if std::env::var_os("SPECTATE_AUTOPLAY").is_some() {
            let channel = app.settings.channel.clone();
            if !channel.is_empty() {
                app.status = SharedString::from(format!("Resolving {channel}..."));
                app.start_resolve(channel, cx);
            }
        }

        let bounds = window.bounds();
        tracing::info!(
            x = f32::from(bounds.origin.x),
            y = f32::from(bounds.origin.y),
            width = f32::from(bounds.size.width),
            height = f32::from(bounds.size.height),
            "window bounds"
        );

        app.focus_handle.focus(window);
        app
    }

    fn record_window_size(&mut self, window: &Window) {
        let bounds = window.bounds();
        let Some(size) = (WindowSize {
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
        })
        .sane() else {
            return;
        };

        if self.settings.window == Some(size) {
            return;
        }

        self.settings.window = Some(size);
        if let Err(err) = spectate_store::save(&self.settings_path, &self.settings) {
            tracing::warn!(error = %err, "could not save window size");
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        match keystroke.key.as_str() {
            "backspace" => {
                if self.channel_input.pop().is_some() {
                    cx.notify();
                }
            }
            "enter" => self.commit(cx),
            "escape" => {
                self.channel_input = self.settings.channel.clone();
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
                if text.chars().any(char::is_control) {
                    return;
                }
                if self.channel_input.chars().count() >= CHANNEL_MAX_LEN {
                    return;
                }

                self.channel_input.push_str(text);
                cx.notify();
            }
        }
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        let channel = match spectate_twitch::normalize_channel(&self.channel_input) {
            Ok(channel) => channel,
            Err(_) => {
                self.status =
                    SharedString::from("Channel names use 1-25 letters, numbers, or underscores.");
                self.status_is_error = true;
                cx.notify();
                return;
            }
        };

        self.channel_input = channel.clone();
        self.settings.channel = channel.clone();

        match spectate_store::save(&self.settings_path, &self.settings) {
            Ok(()) => {
                tracing::info!(channel = %channel, "settings saved");
                self.status = SharedString::from(format!("Resolving {channel}..."));
                self.status_is_error = false;
            }
            Err(err) => {
                tracing::error!(error = %err, "could not save settings");
                self.status = SharedString::from(format!("Could not save settings: {err}"));
                self.status_is_error = true;
                cx.notify();
                return;
            }
        }

        self.stop_playback();
        self.start_resolve(channel, cx);
        cx.notify();
    }

    fn start_resolve(&mut self, channel: String, cx: &mut Context<Self>) {
        self.resolve_generation += 1;
        let generation = self.resolve_generation;

        cx.spawn(async move |this, cx| {
            // Blocking HTTP runs on GPUI's background pool, never the UI thread.
            let resolved = cx
                .background_executor()
                .spawn(async move { Client::new().resolve(&channel) })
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
                            bitrate_kbps = resolved.selected.bitrate_kbps,
                            "channel resolved"
                        );
                        this.start_playback(&resolved.selected.url, &resolved.channel, cx);
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "could not resolve channel");
                        this.status = SharedString::from(format!("Could not resolve: {err}"));
                        this.status_is_error = true;
                    }
                }

                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_playback(
        &mut self,
        url: &spectate_player::Url,
        channel: &str,
        cx: &mut Context<Self>,
    ) {
        self.playing_channel = Some(channel.to_string());
        self.status = SharedString::from(format!("Tuning {channel}..."));
        self.status_is_error = false;

        let Some(hwnd) = self.hwnd else {
            self.status = SharedString::from("No native window handle for video.");
            self.status_is_error = true;
            cx.notify();
            return;
        };

        let load = self.mpv.as_mut().map(|mpv| mpv.load(url, false));
        match load {
            Some(Ok(())) => {
                self.fit_video();
                cx.notify();
                return;
            }
            Some(Err(err)) => {
                tracing::warn!(error = %err, "mpv load failed, restarting");
                self.mpv = None;
                self.video_fitted = false;
            }
            None => {}
        }

        let mut options = MpvOptions::new(self.mpv_path.clone());
        options.wid = Some(hwnd as u64);

        match Mpv::spawn(options) {
            Ok(mut mpv) => {
                if let Err(err) = mpv.load(url, false) {
                    tracing::error!(error = %err, "could not load stream after starting mpv");
                    self.status = SharedString::from(format!("Could not load stream: {err}"));
                    self.status_is_error = true;
                    self.mpv = None;
                    self.video_fitted = false;
                    cx.notify();
                    return;
                }

                self.mpv = Some(mpv);
                self.video_fitted = false;
                self.fit_video();
            }
            Err(err) => {
                tracing::error!(error = %err, "could not start mpv");
                self.status = SharedString::from(format!("Could not start mpv: {err}"));
                self.status_is_error = true;
            }
        }

        cx.notify();
    }

    fn stop_playback(&mut self) {
        if let Some(mpv) = self.mpv.as_mut()
            && let Err(err) = mpv.stop()
        {
            tracing::warn!(error = %err, "could not stop mpv");
        }

        self.playing_channel = None;
        self.video_fitted = false;
    }

    fn fit_video(&mut self) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        if self.mpv.is_none() {
            return;
        }

        if let Some(rect) = win32::fit_mpv_child(hwnd, TOP_BAR_HEIGHT, STATUS_BAR_HEIGHT) {
            if !self.video_fitted {
                tracing::info!(
                    width = rect.width,
                    height = rect.height,
                    top = rect.top,
                    no_activate = rect.no_activate,
                    "mpv video fitted"
                );
            }
            self.video_fitted = true;
        }
    }

    fn poll_mpv(&mut self, cx: &mut Context<Self>) {
        let mut events = Vec::new();
        if let Some(mpv) = self.mpv.as_ref() {
            while let Some(event) = mpv.try_event() {
                events.push(event);
            }
        }

        let mut notify = false;

        for event in events {
            match event {
                Event::FileLoaded => {
                    let stats = self.mpv.as_ref().map(|mpv| mpv.stats()).unwrap_or_default();
                    let detail = match (stats.width, stats.height) {
                        (Some(width), Some(height)) => format!("{width}x{height}"),
                        _ => "playing".to_string(),
                    };

                    if let Some(channel) = self.playing_channel.as_deref() {
                        self.status = SharedString::from(format!("{channel}: {detail}"));
                    }
                    self.status_is_error = false;

                    tracing::info!(
                        channel = self.playing_channel.as_deref().unwrap_or("?"),
                        width = ?stats.width,
                        height = ?stats.height,
                        fps = ?stats.fps,
                        codec = ?stats.video_codec,
                        "playback started"
                    );

                    self.fit_video();
                    notify = true;
                }
                Event::EndFile { reason } => {
                    if reason != "stop" && reason != "quit" {
                        tracing::warn!(reason = %reason, "mpv ended the file");
                        self.status = if reason == "eof" {
                            SharedString::from("Stream ended.")
                        } else {
                            SharedString::from(format!("Playback stopped: {reason}"))
                        };
                        self.status_is_error = reason != "eof";
                        notify = true;
                    }
                }
                Event::PropertyChange { .. } => {}
                Event::Reply { error, .. } => {
                    if error != "success" {
                        tracing::debug!(error = %error, "mpv reply");
                    }
                }
                Event::Other(name) => {
                    tracing::debug!(event = %name, "mpv event");
                }
            }
        }

        if self.mpv.is_some() && !self.video_fitted {
            self.fit_video();
        }

        if notify {
            cx.notify();
        }
    }
}

impl Render for SpectateApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let empty = self.channel_input.is_empty();
        let status_color = if self.status_is_error {
            rgb(0xff7a7a)
        } else {
            rgb(0x8a8a8f)
        };

        let mut field = div().flex().items_center().gap(px(2.0));
        if empty {
            if !focused {
                field = field.child(div().text_color(rgb(0x6b6b70)).child("channel name"));
            }
        } else {
            field = field.child(SharedString::from(self.channel_input.clone()));
        }
        if focused {
            field = field.child(div().w(px(1.0)).h(px(18.0)).bg(rgb(0xefeff1)));
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0e0e10))
            .text_color(rgb(0xefeff1))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .h(px(TOP_BAR_HEIGHT))
                    .px(px(16.0))
                    .bg(rgb(0x18181b))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::BOLD)
                            .child("Spectate"),
                    )
                    .child(
                        div()
                            .id("channel-input")
                            .track_focus(&self.focus_handle)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                    this.focus_handle.focus(window);
                                    cx.notify();
                                }),
                            )
                            .on_key_down(cx.listener(Self::on_key_down))
                            .flex()
                            .flex_1()
                            .items_center()
                            .h(px(36.0))
                            .px(px(12.0))
                            .text_size(px(14.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(if focused {
                                rgb(0x9147ff)
                            } else {
                                rgb(0x3a3a3d)
                            })
                            .bg(rgb(0x0e0e10))
                            .child(field),
                    )
                    .child(
                        div()
                            .id("save-channel")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.commit(cx)))
                            .flex()
                            .items_center()
                            .h(px(36.0))
                            .px(px(16.0))
                            .text_size(px(14.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x9147ff))
                            .hover(|style| style.bg(rgb(0xa970ff)))
                            .child("Save"),
                    ),
            )
            .child(div().flex_1().bg(rgb(0x000000)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(STATUS_BAR_HEIGHT))
                    .px(px(16.0))
                    .bg(rgb(0x18181b))
                    .text_size(px(12.0))
                    .text_color(status_color)
                    .child(self.status.clone()),
            )
    }
}

fn mpv_path() -> PathBuf {
    std::env::var_os("SPECTATE_MPV")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let local = PathBuf::from("tools/mpv/mpv.exe");
            if local.exists() {
                local
            } else {
                PathBuf::from("mpv.exe")
            }
        })
}
