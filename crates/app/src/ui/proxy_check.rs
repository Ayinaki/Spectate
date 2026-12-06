//! A debug-build self check for the local HLS proxy.
//!
//! `SPECTATE_HLS_PROXY_CHECK=1` (with `SPECTATE_HLS_PROXY=1`) drives the real
//! playback path: it observes playback starting through the loopback proxy,
//! switches quality, stops playback, and injects a proxy fault so the app's
//! fatal fallback to the direct stream runs. Each step logs one line; the app
//! quits when the check ends or fails. Release builds do not compile it.

use std::net::TcpStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::Context;

use super::{SpectateApp, hls_proxy_enabled};

const STEP: Duration = Duration::from_secs(2);
const START_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Waiting,
    Restoring,
    Stopping,
    Injecting,
    Falling,
    Done,
}

struct Check {
    stage: Stage,
    at: Instant,
    since: Instant,
    original: Option<String>,
    channel: Option<String>,
    port: Option<u16>,
}

impl Default for Check {
    fn default() -> Self {
        let now = Instant::now();

        Self {
            stage: Stage::Waiting,
            at: now,
            since: now,
            original: None,
            channel: None,
            port: None,
        }
    }
}

static CHECK: Mutex<Option<Check>> = Mutex::new(None);

/// Tick the self check. It does nothing unless the flag is set.
pub(super) fn tick(app: &mut SpectateApp, cx: &mut Context<SpectateApp>) {
    if !enabled() {
        return;
    }

    let Ok(mut state) = CHECK.lock() else {
        return;
    };
    let check = state.get_or_insert_with(Check::default);

    match check.poll(app, cx) {
        Ok(()) => {}
        Err(err) => {
            tracing::error!(error = %err, "HLS proxy check failed");
            cx.quit();
        }
    }
    if check.stage == Stage::Done {
        cx.quit();
    }
}

fn enabled() -> bool {
    std::env::var("SPECTATE_HLS_PROXY_CHECK").is_ok_and(|value| value == "1")
}

impl Check {
    fn poll(&mut self, app: &mut SpectateApp, cx: &mut Context<SpectateApp>) -> Result<(), String> {
        match self.stage {
            Stage::Waiting => self.wait(app),
            Stage::Restoring if Instant::now() >= self.at => self.restore(app, cx),
            Stage::Stopping if Instant::now() >= self.at => self.stop(app, cx),
            Stage::Injecting if Instant::now() >= self.at => self.inject(app, cx),
            Stage::Falling if Instant::now() >= self.at => self.fallback(app),
            _ => Ok(()),
        }
    }

    fn wait(&mut self, app: &mut SpectateApp) -> Result<(), String> {
        if !hls_proxy_enabled(&app.settings) {
            return Err("the local HLS proxy is not enabled for this launch".to_string());
        }
        if self.since.elapsed() >= START_TIMEOUT {
            return Err("playback never started through the proxy".to_string());
        }
        if !app.video_ready {
            return Ok(());
        }

        let Some(proxy) = app.proxy.as_ref() else {
            return Err("playback is ready without a proxy".to_string());
        };
        let Some(port) = proxy.playlist_url().port() else {
            return Err("the proxy playlist has no loopback port".to_string());
        };

        self.port = Some(port);
        tracing::info!(
            port,
            "HLS proxy check: playback started through the loopback proxy"
        );
        self.stage = Stage::Restoring;
        self.at = Instant::now() + STEP;

        Ok(())
    }

    fn restore(
        &mut self,
        app: &mut SpectateApp,
        cx: &mut Context<SpectateApp>,
    ) -> Result<(), String> {
        let Some(old) = self.port else {
            return Err("the check has no proxy port".to_string());
        };
        let (selected, next) = {
            let session = app.session.as_ref().ok_or("no live session")?;
            let selected = session.selected.clone();
            let next = session
                .master
                .variants
                .iter()
                .find(|variant| variant.id != selected)
                .cloned();

            (selected, next)
        };
        let Some(next) = next else {
            tracing::warn!("HLS proxy check: one rendition, skipping the quality switch");
            self.stage = Stage::Stopping;
            self.at = Instant::now() + STEP;

            return Ok(());
        };

        self.original = Some(selected);
        app.select_quality(next.id.clone(), cx);
        let port = app
            .proxy
            .as_ref()
            .and_then(|proxy| proxy.playlist_url().port())
            .ok_or("the quality switch did not start a proxy")?;
        if port == old {
            return Err("the quality switch kept the old proxy port".to_string());
        }
        closed(old)?;
        tracing::info!(port, "HLS proxy check: quality switch started a new proxy");
        self.port = Some(port);
        self.stage = Stage::Stopping;
        self.at = Instant::now() + STEP;

        Ok(())
    }

    fn stop(&mut self, app: &mut SpectateApp, cx: &mut Context<SpectateApp>) -> Result<(), String> {
        let Some(port) = self.port else {
            return Err("the check has no proxy port".to_string());
        };
        let original = self
            .original
            .take()
            .ok_or("no selected rendition to restore")?;

        // Restore the viewer's quality and the session's direct URL without
        // starting another stream.
        let (channel, normal_url) = app
            .session
            .as_ref()
            .ok_or("no live session to restore")
            .and_then(|session| {
                let variant = session
                    .master
                    .variants
                    .iter()
                    .find(|variant| variant.id == original)
                    .ok_or("the original rendition is missing")?;

                Ok((session.channel.clone(), variant.url.clone()))
            })?;

        app.settings.quality = Some(original.clone());
        app.settings
            .channel_prefs
            .entry(spectate_store::channel_key(&channel))
            .or_default()
            .quality = Some(original.clone());
        if let Some(session) = app.session.as_mut() {
            session.selected = original;
            session.normal_url = normal_url;
            session.clean_backup = false;
        }
        app.persist_settings("quality");
        app.stop_playback(cx);
        if app.proxy.is_some() {
            return Err("stopping playback kept the proxy".to_string());
        }
        closed(port)?;
        tracing::info!("HLS proxy check: stopping playback closed the proxy");
        self.stage = Stage::Injecting;
        self.at = Instant::now() + STEP;

        Ok(())
    }

    fn inject(
        &mut self,
        app: &mut SpectateApp,
        cx: &mut Context<SpectateApp>,
    ) -> Result<(), String> {
        let (channel, master_text, master, variant) = {
            let session = app.session.as_ref().ok_or("no live session")?;
            let variant = session
                .master
                .variants
                .iter()
                .find(|variant| variant.id == session.selected)
                .cloned()
                .ok_or("the selected rendition is missing")?;

            (
                session.channel.clone(),
                session.master_text.clone(),
                session.master.clone(),
                variant,
            )
        };

        self.channel = Some(channel.clone());
        app.proxy_fault = Some(Duration::from_millis(400));
        let url = app
            .start_hls_proxy_with(&channel, &master_text, &master, &variant)
            .ok_or("the fault proxy did not start")?;
        app.start_playback(&url, &channel, cx);
        tracing::info!("HLS proxy check: injected a proxy fault");
        self.stage = Stage::Falling;
        self.at = Instant::now() + Duration::from_secs(4);

        Ok(())
    }

    fn fallback(&mut self, app: &mut SpectateApp) -> Result<(), String> {
        let channel = self.channel.as_deref().unwrap_or_default();

        if app.proxy.is_some() {
            return Err("the injected fault did not stop the proxy".to_string());
        }
        if !app.video_ready {
            return Err("the direct stream did not start after the fatal proxy".to_string());
        }
        if app.playing_channel.as_deref() != Some(channel) {
            return Err(format!(
                "the app restarted {:?} instead of {channel}",
                app.playing_channel
            ));
        }
        tracing::info!("HLS proxy check: fatal proxy fallback restarted the direct stream");
        tracing::info!("HLS proxy check: done");
        self.stage = Stage::Done;

        Ok(())
    }
}

fn closed(port: u16) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(2);

    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    Err(format!("the proxy socket on port {port} stayed open"))
}
