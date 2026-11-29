use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, Application, ClickEvent, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Render, SharedString, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, px, rgb, size,
};
use spectate_store::{Settings, WindowSize};
use spectate_twitch::Client;

use crate::placement::{self, PlacementMode};

const CHANNEL_MAX_LEN: usize = 25;

pub fn run(settings: Settings, settings_path: PathBuf, log_path: Option<PathBuf>) {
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
            cx.new(|cx| SpectateApp::new(settings, settings_path, log_path, mode, window, cx))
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
    log_path: Option<PathBuf>,
    channel_input: String,
    status: SharedString,
    status_is_error: bool,
    resolve_generation: u64,
    focus_handle: FocusHandle,
    bounds_subscription: Option<Subscription>,
}

impl SpectateApp {
    fn new(
        settings: Settings,
        settings_path: PathBuf,
        log_path: Option<PathBuf>,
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

        let mut app = Self {
            settings,
            settings_path,
            log_path,
            channel_input,
            status,
            status_is_error: false,
            resolve_generation: 0,
            focus_handle: cx.focus_handle(),
            bounds_subscription: None,
        };

        // The forced placement is a development aid, so its size must never
        // become the saved release size.
        if placement == PlacementMode::Saved {
            app.bounds_subscription =
                Some(cx.observe_window_bounds(window, |this, window, _cx| {
                    this.record_window_size(window);
                }));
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
                        this.status = SharedString::from(format!(
                            "{}: {} variants, best {} at {} kbps",
                            resolved.channel,
                            resolved.master.variants.len(),
                            resolved.selected.id,
                            resolved.selected.bitrate_kbps,
                        ));
                        this.status_is_error = false;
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

        let log_line = match &self.log_path {
            Some(path) => format!("log       {}", path.display()),
            None => "log       disabled".to_string(),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .p(px(24.0))
            .bg(rgb(0x0e0e10))
            .text_color(rgb(0xefeff1))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(22.0))
                            .font_weight(FontWeight::BOLD)
                            .child("Spectate"),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(rgb(0x8a8a8f))
                            .child("One channel. Native video. No browser."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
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
                            .h(px(40.0))
                            .px(px(12.0))
                            .text_size(px(14.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(if focused {
                                rgb(0x9147ff)
                            } else {
                                rgb(0x3a3a3d)
                            })
                            .bg(rgb(0x18181b))
                            .child(field),
                    )
                    .child(
                        div()
                            .id("save-channel")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.commit(cx)))
                            .flex()
                            .items_center()
                            .h(px(40.0))
                            .px(px(16.0))
                            .text_size(px(14.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x9147ff))
                            .hover(|style| style.bg(rgb(0xa970ff)))
                            .child("Save"),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(status_color)
                    .child(self.status.clone()),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .text_size(px(11.0))
                    .text_color(rgb(0x5c5c61))
                    .child(format!("settings  {}", self.settings_path.display()))
                    .child(log_line),
            )
    }
}
