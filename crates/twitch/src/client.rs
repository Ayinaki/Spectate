use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rand::Rng;
use url::Url;

use crate::{
    AccessToken, CLIENT_ID, ChannelHit, ChannelProfile, ChatEmote, Credentials, DEVICE_URL,
    DeviceCode, DevicePoll, DeviceToken, Error, FollowedChannel, GQL_URL, HELIX_URL,
    MasterPlaylist, MediaPlaylist, MutedSegment, OAUTH_TOKEN_URL, PlaybackToken, PlayerType,
    Storyboard, StreamMetadata, TokenInfo, TokenValidation, USER_AGENT, User, VALIDATE_URL,
    Variant, Vod, device_request, device_token_request, merge_followed, metadata_request,
    normalize_channel, parse_chat_emotes, parse_device_code, parse_device_poll, parse_device_token,
    parse_followed, parse_master, parse_media, parse_metadata, parse_profile, parse_search,
    parse_seek_previews, parse_storyboard_info, parse_streams, parse_token_response,
    parse_token_value, parse_users, parse_validation, parse_vod_muted, parse_vod_token_response,
    parse_vods, pick_matching_variant, pick_variant, profile_request, refresh_request,
    search_request, storyboard_request, token_request, usher_url, vod_muted_request,
    vod_token_request, vod_usher_url, vods_request,
};

#[derive(Debug, Clone)]
pub struct Resolved {
    pub channel: String,
    pub info: TokenInfo,
    pub master: MasterPlaylist,
    /// The master's text. The local proxy rewrites it and keeps the
    /// `#EXT-X-MEDIA` lines and the variant attributes verbatim.
    pub master_text: String,
    pub selected: Variant,
    /// Whether Twitch issued the playback token for a web viewer session.
    /// False means an anonymous fallback or a non-web login, either of which
    /// can hide 2K.
    pub web_session: bool,
}

/// Blocking client. The app runs it on GPUI's background executor.
pub struct Client {
    agent: ureq::Agent,
    /// The viewer's Twitch session, when one is available. Twitch lists its
    /// 2K/1440p renditions only to a signed-in web session.
    auth: Option<AccessToken>,
    /// Whether `auth` is a web login. A pairing token can play but is capped.
    web_login: bool,
    /// Set by the app when this request's result is no longer wanted.
    cancel: Option<Arc<AtomicBool>>,
}

/// Metadata and profile reads are small and independent of playback.
const METADATA_TIMEOUT: Duration = Duration::from_secs(8);

impl Client {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(5)))
            // Statuses are handled in one place so the body reaches the error.
            .http_status_as_error(false)
            .build();

        Self {
            agent: config.into(),
            auth: None,
            web_login: false,
            cancel: None,
        }
    }

    /// A client for stream metadata and channel profiles. These requests are
    /// small, so a slow one should not hold a background worker for the full
    /// 20 second playback timeout.
    pub fn for_metadata() -> Self {
        Self::with_global_timeout(METADATA_TIMEOUT)
    }

    /// Build a client with a shorter global timeout. The connect timeout stays
    /// at five seconds, capped by the global timeout for tiny budgets.
    pub fn with_global_timeout(timeout: Duration) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .timeout_connect(Some(Duration::from_secs(5).min(timeout)))
            .http_status_as_error(false)
            .build();

        Self {
            agent: config.into(),
            auth: None,
            web_login: false,
            cancel: None,
        }
    }

    /// Attach a cancellation flag. Once it is set, a retry stops and the
    /// request returns `Error::Cancelled`; an in-flight blocking call still
    /// runs to its own timeout.
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// A clone of this client that stops retrying when `cancel` is set. The
    /// connection pool and auth are shared; only the cancellation is new. The
    /// proxy uses one per break so an ended break cannot keep resolving.
    pub fn cancellable(&self, cancel: Arc<AtomicBool>) -> Self {
        Self {
            agent: self.agent.clone(),
            auth: self.auth.clone(),
            web_login: self.web_login,
            cancel: Some(cancel),
        }
    }

    /// Attribute playback token requests to a Twitch web session. Only a web
    /// login unlocks 2K; a pairing token can still play but is capped. A token
    /// the web client rejects falls back to the anonymous listing, so this
    /// never breaks playback; it only decides whether 2K renditions appear.
    pub fn with_auth(mut self, token: AccessToken, web_login: bool) -> Self {
        self.auth = Some(token);
        self.web_login = web_login;
        self
    }

    /// Anonymous channel and stream metadata. This is separate from playback:
    /// a failure here must not take the video down.
    pub fn stream_metadata(&self, channel: &str) -> Result<StreamMetadata, Error> {
        let channel = normalize_channel(channel)?;
        let body = metadata_request(&channel)?;
        let text = self.post_text(GQL_URL, &body)?;

        parse_metadata(&text, &channel)
    }

    /// Anonymous channel search through the web client. Returns live and
    /// offline channels in Twitch's order, at most ten. A failure leaves the
    /// channel field usable; nothing depends on it.
    pub fn search_channels(&self, query: &str, limit: usize) -> Result<Vec<ChannelHit>, Error> {
        let body = search_request(query)?;
        let text = self.post_text(GQL_URL, &body)?;

        parse_search(&text, limit)
    }

    /// Check a viewer token with Twitch. The response carries the client id
    /// that issued it, which is the one Helix expects alongside it.
    pub fn validate_token(&self, token: &AccessToken) -> Result<TokenValidation, Error> {
        let result = self.with_retry(|| {
            self.agent
                .get(VALIDATE_URL)
                .header("Authorization", format!("OAuth {}", token.as_str()))
                .header("User-Agent", USER_AGENT)
                .call()
                .map_err(Error::from)
                .and_then(read_body)
        });

        match result {
            Ok(text) => parse_validation(&text),
            Err(err) => Err(auth_error(err)),
        }
    }

    /// Begin the device code grant. The response carries the code the viewer
    /// types at `twitch.tv/activate`.
    pub fn device_login_start(&self, client_id: &str) -> Result<DeviceCode, Error> {
        let text = self.post_form(DEVICE_URL, &device_request(client_id))?;

        parse_device_code(&text)
    }

    /// One poll of the device code grant. Twitch answers 400 until the viewer
    /// approves, so the body decides between pending, slow down, and failure.
    pub fn device_login_poll(
        &self,
        client_id: &str,
        device_code: &str,
    ) -> Result<DevicePoll, Error> {
        let (status, text) = self.post_form_raw(
            OAUTH_TOKEN_URL,
            &device_token_request(client_id, device_code),
        )?;

        if status != 200 && status != 400 {
            return Err(Error::Status(status, snippet(&text)));
        }

        parse_device_poll(&text)
    }

    /// Public clients refresh without a secret. Twitch rotates the refresh
    /// token, so the caller must save the returned one. The grant is never
    /// retried: a rotated token that was consumed by the first request cannot
    /// be replayed, and a retry would look like a revocation.
    pub fn refresh_token(
        &self,
        refresh: &AccessToken,
        client_id: &str,
    ) -> Result<DeviceToken, Error> {
        self.refresh_token_at(OAUTH_TOKEN_URL, refresh, client_id)
    }

    fn refresh_token_at(
        &self,
        url: &str,
        refresh: &AccessToken,
        client_id: &str,
    ) -> Result<DeviceToken, Error> {
        let (status, text) =
            self.post_form_raw(url, &refresh_request(client_id, refresh.as_str()))?;

        if (200..300).contains(&status) {
            return parse_device_token(&text);
        }

        Err(refresh_error(status, &text))
    }

    pub fn viewer(&self, token: &AccessToken, client_id: &str) -> Result<User, Error> {
        let url = Url::parse(&format!("{HELIX_URL}/users"))?;
        let text = self.helix_get(&url, Some(token), client_id)?;

        parse_users(&text)?
            .into_iter()
            .next()
            .ok_or_else(|| Error::Twitch("the login did not resolve to a Twitch user".to_string()))
    }

    /// The viewer's followed channels joined with their profile images and
    /// live streams. Helix pages follows 100 at a time; five pages is a
    /// deliberate cap, not a claim to every follow on a huge account.
    pub fn followed_channels(&self, creds: &Credentials) -> Result<Vec<FollowedChannel>, Error> {
        let mut followed = Vec::new();
        let mut cursor: Option<String> = None;

        for _ in 0..5 {
            let mut url = Url::parse(&format!("{HELIX_URL}/channels/followed"))?;
            {
                let mut query = url.query_pairs_mut();
                query.append_pair("user_id", &creds.user_id);
                query.append_pair("first", "100");
                if let Some(cursor) = cursor.as_deref() {
                    query.append_pair("after", cursor);
                }
            }

            let text = self.helix_get(&url, Some(&creds.token), &creds.client_id)?;
            let (page, next) = parse_followed(&text)?;
            followed.extend(page);
            match next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }

        if followed.is_empty() {
            return Ok(Vec::new());
        }

        let mut users = Vec::new();
        for chunk in followed.chunks(100) {
            let mut url = Url::parse(&format!("{HELIX_URL}/users"))?;
            {
                let mut query = url.query_pairs_mut();
                for entry in chunk {
                    query.append_pair("id", &entry.id);
                }
            }
            users.extend(parse_users(&self.helix_get(
                &url,
                Some(&creds.token),
                &creds.client_id,
            )?)?);
        }

        let mut streams = Vec::new();
        for chunk in followed.chunks(100) {
            let mut url = Url::parse(&format!("{HELIX_URL}/streams"))?;
            {
                let mut query = url.query_pairs_mut();
                for entry in chunk {
                    query.append_pair("user_id", &entry.id);
                }
                query.append_pair("first", "100");
            }
            streams.extend(parse_streams(&self.helix_get(
                &url,
                Some(&creds.token),
                &creds.client_id,
            )?)?);
        }

        Ok(merge_followed(followed, users, streams))
    }

    /// The viewed channel's own Twitch emotes through
    /// `GET /helix/chat/emotes?broadcaster_id=`. A token with only the chat
    /// scopes can read these; no extra scope is needed.
    pub fn channel_chat_emotes(
        &self,
        creds: &Credentials,
        broadcaster_id: &str,
    ) -> Result<Vec<ChatEmote>, Error> {
        self.chat_emotes(creds, "chat/emotes", "broadcaster_id", broadcaster_id)
    }

    /// The viewer's emotes through `GET /helix/chat/emotes/user`, sub emotes
    /// included. The endpoint needs `user:read:emotes`; a token without it
    /// comes back as `Error::Unauthorized`.
    pub fn viewer_chat_emotes(&self, creds: &Credentials) -> Result<Vec<ChatEmote>, Error> {
        self.chat_emotes(creds, "chat/emotes/user", "user_id", &creds.user_id)
    }

    /// Both emote reads page 100 at a time. Ten pages is a deliberate cap, the
    /// same shape as the followed list: a viewer with more sub emotes than that
    /// sees the first thousand.
    fn chat_emotes(
        &self,
        creds: &Credentials,
        path: &str,
        id_key: &str,
        id: &str,
    ) -> Result<Vec<ChatEmote>, Error> {
        if id.is_empty() {
            return Err(Error::Twitch(
                "the emote request needs a channel id".to_string(),
            ));
        }

        let mut emotes = Vec::new();
        let mut cursor: Option<String> = None;

        for _ in 0..10 {
            let mut url = Url::parse(&format!("{HELIX_URL}/{path}"))?;
            {
                let mut query = url.query_pairs_mut();
                query.append_pair(id_key, id);
                query.append_pair("first", "100");
                if let Some(cursor) = cursor.as_deref() {
                    query.append_pair("after", cursor);
                }
            }

            let body = self.helix_get(&url, Some(&creds.token), &creds.client_id)?;
            let (page, next) = parse_chat_emotes(body.as_bytes())?;
            emotes.extend(page);
            match next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }

        Ok(emotes)
    }

    /// Avatar, join date, partner state, and stream tags for the channel page.
    /// Twitch's public GQL serves this without a viewer token; anonymous Helix
    /// calls with the site client id are rejected.
    pub fn channel_profile(&self, channel: &str) -> Result<ChannelProfile, Error> {
        let login = normalize_channel(channel)?;
        let body = profile_request(&login)?;
        let text = self.post_text(GQL_URL, &body)?;

        parse_profile(&text, &login)
    }

    /// The token and whether it came from the saved web session. A false flag
    /// means Twitch answered anonymously, so 2K renditions may be missing.
    pub fn playback_token(
        &self,
        channel: &str,
        player_type: PlayerType,
    ) -> Result<(PlaybackToken, bool), Error> {
        let body = token_request(channel, player_type)?;
        self.gql_playback(&body, parse_token_response)
    }

    pub fn vod_playback_token(&self, video_id: &str) -> Result<(PlaybackToken, bool), Error> {
        let body = vod_token_request(video_id, PlayerType::Site)?;
        self.gql_playback(&body, parse_vod_token_response)
    }

    /// Up to 100 recent archived broadcasts for a channel, newest first.
    pub fn channel_vods(&self, channel: &str) -> Result<Vec<Vod>, Error> {
        let body = vods_request(channel)?;
        let text = self.post_text(GQL_URL, &body)?;

        parse_vods(&text)
    }

    /// Muted ranges for the VOD seek bar. This is separate from playback:
    /// a failure here leaves the video playing without red ranges.
    pub fn vod_muted_segments(&self, video_id: &str) -> Result<Vec<MutedSegment>, Error> {
        let body = vod_muted_request(video_id)?;
        let text = self.post_text(GQL_URL, &body)?;

        parse_vod_muted(&text, video_id)
    }

    /// Seek preview sheets for a VOD. Preview failures never block playback.
    /// The info file and every sheet stay on Twitch's HTTPS CDNs, so a
    /// compromised response cannot point the image fetcher at a LAN host.
    pub fn vod_storyboard(&self, video_id: &str) -> Result<Storyboard, Error> {
        let body = storyboard_request(video_id)?;
        let text = self.post_text(GQL_URL, &body)?;
        let info_url = parse_seek_previews(&text)?;

        if !crate::storyboard::is_twitch_media_url(&info_url) {
            return Err(Error::Twitch(
                "seek previews are not served from Twitch".to_string(),
            ));
        }

        let info = self.get_text(&info_url)?;
        let storyboard = parse_storyboard_info(&info, &info_url)?;

        if storyboard
            .images
            .iter()
            .any(|url| !crate::storyboard::is_twitch_media_url(url))
        {
            return Err(Error::Twitch(
                "seek previews are not served from Twitch".to_string(),
            ));
        }

        Ok(storyboard)
    }

    pub fn master_playlist(&self, url: &Url) -> Result<MasterPlaylist, Error> {
        let (_, master) = self.master_playlist_text(url)?;

        Ok(master)
    }

    pub fn master_playlist_text(&self, url: &Url) -> Result<(String, MasterPlaylist), Error> {
        let text = self.get_text(url)?;
        let master = parse_master(&text, url)?;

        Ok((text, master))
    }

    /// Fetch a media segment body. Twitch's CDN serves segments without the
    /// playback token; the local proxy hands the bytes to mpv.
    pub fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        self.with_retry(|| {
            self.agent
                .get(url.as_str())
                .header("User-Agent", USER_AGENT)
                .call()
                .map_err(Error::from)
                .and_then(read_bytes)
        })
    }

    /// One segment fetch with no retry. mpv already owns the retry budget for
    /// a stalled proxy request, and a second attempt can outlive its timeout.
    pub fn bytes_once(&self, url: &Url) -> Result<Vec<u8>, Error> {
        self.check_cancel()?;
        self.agent
            .get(url.as_str())
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(Error::from)
            .and_then(read_bytes)
    }

    pub fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let text = self.get_text(url)?;

        parse_media(&text, url)
    }

    /// One media playlist fetch with no retry, for the proxy poll. A retry
    /// here doubles the time the window can be blocked.
    pub fn media_playlist_once(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        self.check_cancel()?;
        let text = self
            .agent
            .get(url.as_str())
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(Error::from)
            .and_then(read_body)?;

        parse_media(&text, url)
    }

    /// Fetch the live master playlist. The usher answers a 404 with
    /// `Can not find channel` when the account exists but has no live stream,
    /// so that status is the offline answer rather than a transport failure. A
    /// VOD keeps its own 404 meaning and does not use this.
    fn live_master_playlist(&self, url: &Url) -> Result<(String, MasterPlaylist), Error> {
        self.master_playlist_text(url).map_err(offline_when_404)
    }

    /// Resolve a channel through GQL, usher, and the master playlist.
    pub fn resolve(&self, channel: &str) -> Result<Resolved, Error> {
        self.resolve_quality(channel, None)
    }

    /// Resolve with a saved rendition. An id that is gone falls back to the
    /// highest bitrate, which keeps a channel usable after Twitch changes it.
    pub fn resolve_quality(
        &self,
        channel: &str,
        saved_quality: Option<&str>,
    ) -> Result<Resolved, Error> {
        let channel = normalize_channel(channel)?;
        let (token, web_session) = self.playback_token(&channel, PlayerType::Site)?;
        let info = parse_token_value(&token.value)?;
        let master_url = usher_url(&channel, &token, false)?;
        let (master_text, master) = self.live_master_playlist(&master_url)?;
        let selected = pick_variant(&master, saved_quality)
            .cloned()
            .ok_or(Error::NoVariants)?;

        Ok(Resolved {
            channel,
            info,
            master,
            master_text,
            selected,
            web_session,
        })
    }

    /// Resolve a VOD through its own token and usher endpoint. The channel is
    /// only needed for the UI and the saved channel; the token carries the
    /// video id.
    pub fn resolve_vod(
        &self,
        video_id: &str,
        channel: &str,
        saved_quality: Option<&str>,
    ) -> Result<Resolved, Error> {
        let channel = normalize_channel(channel)?;
        let (token, web_session) = self.vod_playback_token(video_id)?;
        let master_url = vod_usher_url(video_id, &token)?;
        let (master_text, master) = self.master_playlist_text(&master_url)?;
        let selected = pick_variant(&master, saved_quality)
            .cloned()
            .ok_or(Error::NoVariants)?;

        Ok(Resolved {
            info: TokenInfo {
                channel: channel.clone(),
                channel_id: None,
            },
            channel,
            master,
            master_text,
            selected,
            web_session,
        })
    }

    /// Resolve a fresh session with another player type. Ad decisions are per
    /// session, so a new session can be clean while the current one carries a
    /// break. The caller must check its media playlist before switching.
    pub fn resolve_backup(
        &self,
        channel: &str,
        wanted: &Variant,
        player_type: PlayerType,
    ) -> Result<Resolved, Error> {
        let channel = normalize_channel(channel)?;
        let (token, web_session) = self.playback_token(&channel, player_type)?;
        let info = parse_token_value(&token.value)?;
        let master_url = usher_url(&channel, &token, false)?;
        let (master_text, master) = self.live_master_playlist(&master_url)?;
        let selected = pick_matching_variant(&master, wanted)
            .cloned()
            .ok_or(Error::NoVariants)?;

        Ok(Resolved {
            channel,
            info,
            master,
            master_text,
            selected,
            web_session,
        })
    }

    /// Resolve the picture-by-picture master. Kept for the low-quality
    /// fallback path; it omits `play_session_id`.
    pub fn resolve_clean(&self, channel: &str, wanted: &Variant) -> Result<Resolved, Error> {
        let channel = normalize_channel(channel)?;
        let (token, web_session) = self.playback_token(&channel, PlayerType::PictureInPicture)?;
        let info = parse_token_value(&token.value)?;
        let master_url = usher_url(&channel, &token, true)?;
        let (master_text, master) = self.live_master_playlist(&master_url)?;
        let selected = pick_matching_variant(&master, wanted)
            .cloned()
            .ok_or(Error::NoVariants)?;

        Ok(Resolved {
            channel,
            info,
            master,
            master_text,
            selected,
            web_session,
        })
    }

    fn post_form(&self, url: &str, body: &str) -> Result<String, Error> {
        self.with_retry(|| {
            self.agent
                .post(url)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .header("User-Agent", USER_AGENT)
                .send(body)
                .map_err(Error::from)
                .and_then(read_body)
        })
    }

    fn post_form_raw(&self, url: &str, body: &str) -> Result<(u16, String), Error> {
        self.check_cancel()?;
        let mut response = self
            .agent
            .post(url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("User-Agent", USER_AGENT)
            .send(body)
            .map_err(Error::from)?;
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string()?;

        Ok((status, text))
    }

    fn post_text(&self, url: &str, body: &str) -> Result<String, Error> {
        self.with_retry(|| {
            self.agent
                .post(url)
                .header("Client-ID", CLIENT_ID)
                .header("Content-Type", "text/plain; charset=UTF-8")
                .header("User-Agent", USER_AGENT)
                .send(body)
                .map_err(Error::from)
                .and_then(read_body)
        })
    }

    /// Fetch a playback token with the viewer's web session when there is one.
    /// Twitch lists 2K/1440p renditions only for a web session; a token from
    /// the pairing flow is not accepted here, so a rejected attempt retries
    /// anonymously instead of taking playback down.
    fn gql_playback(
        &self,
        body: &str,
        parse: fn(&str) -> Result<PlaybackToken, Error>,
    ) -> Result<(PlaybackToken, bool), Error> {
        let Some(auth) = self.auth.as_ref() else {
            return parse(&self.post_text(GQL_URL, body)?).map(|token| (token, false));
        };

        match self.post_gql_auth(body, auth) {
            Ok(text) => match parse(&text) {
                Ok(token) => Ok((token, self.web_login)),
                // Twitch can answer a rejected session with a 200 and no
                // token. Retry anonymously so the stream still plays.
                Err(_) => parse(&self.post_text(GQL_URL, body)?).map(|token| (token, false)),
            },
            Err(Error::Status(401 | 403, _)) => {
                parse(&self.post_text(GQL_URL, body)?).map(|token| (token, false))
            }
            Err(err) => Err(err),
        }
    }

    fn post_gql_auth(&self, body: &str, auth: &AccessToken) -> Result<String, Error> {
        self.with_retry(|| {
            self.agent
                .post(GQL_URL)
                .header("Client-ID", CLIENT_ID)
                .header("Content-Type", "text/plain; charset=UTF-8")
                .header("Authorization", format!("OAuth {}", auth.as_str()))
                .header("User-Agent", USER_AGENT)
                .send(body)
                .map_err(Error::from)
                .and_then(read_body)
        })
    }

    fn get_text(&self, url: &Url) -> Result<String, Error> {
        self.with_retry(|| {
            self.agent
                .get(url.as_str())
                .header("User-Agent", USER_AGENT)
                .call()
                .map_err(Error::from)
                .and_then(read_body)
        })
    }

    fn helix_get(
        &self,
        url: &Url,
        token: Option<&AccessToken>,
        client_id: &str,
    ) -> Result<String, Error> {
        let result = self.with_retry(|| {
            let mut request = self
                .agent
                .get(url.as_str())
                .header("Client-ID", client_id)
                .header("User-Agent", USER_AGENT);
            if let Some(token) = token {
                request = request.header("Authorization", format!("Bearer {}", token.as_str()));
            }
            request.call().map_err(Error::from).and_then(read_body)
        });

        result.map_err(auth_error)
    }

    fn check_cancel(&self) -> Result<(), Error> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
        {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    /// One retry on transport errors and 5xx, with a short jittered pause.
    /// Cancellation is checked before each attempt and around the pause.
    fn with_retry<T>(&self, attempt: impl Fn() -> Result<T, Error>) -> Result<T, Error> {
        let mut retried = false;

        loop {
            self.check_cancel()?;
            match attempt() {
                Ok(value) => return Ok(value),
                Err(err) if !retried && retryable(&err) => {
                    retried = true;
                    self.backoff()?;
                }
                Err(err) => return Err(err),
            }
        }
    }

    fn backoff(&self) -> Result<(), Error> {
        let millis = 250 + rand::rng().random_range(0..250u64);
        let deadline = std::time::Instant::now() + Duration::from_millis(millis);
        while std::time::Instant::now() < deadline {
            self.check_cancel()?;
            std::thread::sleep(Duration::from_millis(25));
        }
        self.check_cancel()
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

/// The usher's answer when a channel has no live stream.
fn offline_when_404(err: Error) -> Error {
    match err {
        Error::Status(404, _) => Error::Offline,
        other => other,
    }
}

fn read_body(mut response: ureq::http::Response<ureq::Body>) -> Result<String, Error> {
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string()?;

    if (200..300).contains(&status) {
        Ok(text)
    } else {
        Err(Error::Status(status, snippet(&text)))
    }
}

fn read_bytes(mut response: ureq::http::Response<ureq::Body>) -> Result<Vec<u8>, Error> {
    let status = response.status().as_u16();
    let bytes = response.body_mut().read_to_vec()?;

    // A segment or init body must be a full 200. A 204 has no body, and a 206
    // would be a partial section the proxy did not ask for.
    if status == 200 {
        Ok(bytes)
    } else {
        Err(Error::Status(
            status,
            snippet(&String::from_utf8_lossy(&bytes)),
        ))
    }
}

/// Error bodies are short JSON, but a misrouted host can answer with a whole
/// HTML page. Keep one line and cap it so it fits a status label.
fn snippet(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= 160 {
        return collapsed;
    }

    let mut short: String = collapsed.chars().take(160).collect();
    short.push_str("...");
    short
}

fn auth_error(err: Error) -> Error {
    match err {
        Error::Status(401, _) => Error::Unauthorized,
        other => other,
    }
}

/// A refresh response that Twitch actually rejected is a dead login. Every
/// other status is temporary and must not clear the saved session.
fn refresh_error(status: u16, text: &str) -> Error {
    let body = snippet(text);
    let lower = body.to_ascii_lowercase();
    let rejected = matches!(status, 400 | 401)
        && ["invalid_grant", "invalid refresh token", "invalid client"]
            .iter()
            .any(|needle| lower.contains(needle));

    if rejected {
        Error::RefreshRejected
    } else {
        Error::Status(status, body)
    }
}

fn retryable(err: &Error) -> bool {
    match err {
        // A rate limit is temporary. One jittered retry is the whole budget;
        // the callers that can afford a longer wait schedule their own backoff.
        Error::Status(status, _) => *status == 429 || *status >= 500,
        Error::Http(_) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn the_usher_404_is_the_offline_answer() {
        // The exact body the live usher sends for an account with no stream.
        let body = r#"[{"error":"Can not find channel"}]"#.to_string();

        assert!(matches!(
            offline_when_404(Error::Status(404, body)),
            Error::Offline
        ));
        assert!(matches!(
            offline_when_404(Error::Status(503, String::new())),
            Error::Status(503, _)
        ));
        assert!(matches!(
            offline_when_404(Error::Http("reset".to_string())),
            Error::Http(_)
        ));
    }

    #[test]
    fn a_cancelled_client_does_not_start_an_attempt() {
        let cancel = Arc::new(AtomicBool::new(true));
        let client = Client::new().with_cancel(cancel);

        let result = client.with_retry(|| -> Result<(), Error> {
            panic!("a cancelled request must not run");
        });

        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn cancellation_after_a_retryable_error_skips_the_backoff() {
        let cancel = Arc::new(AtomicBool::new(false));
        let client = Client::new().with_cancel(cancel.clone());

        let result = client.with_retry(|| -> Result<(), Error> {
            cancel.store(true, Ordering::Relaxed);
            Err(Error::Http("temporary".to_string()))
        });

        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn unauthorized_status_maps_to_the_login_error() {
        assert!(matches!(
            auth_error(Error::Status(401, "no".to_string())),
            Error::Unauthorized
        ));
        assert!(!matches!(
            auth_error(Error::Status(404, "no".to_string())),
            Error::Unauthorized
        ));
    }

    #[test]
    fn error_bodies_are_collapsed_and_capped() {
        assert_eq!(snippet("a\n b\t c"), "a b c");
        let long = snippet(&"x".repeat(400));
        assert_eq!(long.chars().count(), 163);
        assert!(long.ends_with("..."));
    }

    #[test]
    fn only_transport_server_and_rate_limit_errors_retry() {
        assert!(retryable(&Error::Http("connection reset".to_string())));
        assert!(retryable(&Error::Status(503, String::new())));
        assert!(retryable(&Error::Status(429, String::new())));
        assert!(!retryable(&Error::Status(404, String::new())));
    }

    #[test]
    fn a_revoked_refresh_is_kept_distinct_from_a_temporary_failure() {
        assert!(matches!(
            refresh_error(400, r#"{"message":"Invalid refresh token"}"#),
            Error::RefreshRejected
        ));
        assert!(matches!(
            refresh_error(401, "invalid_grant"),
            Error::RefreshRejected
        ));
        assert!(matches!(
            refresh_error(400, "invalid client"),
            Error::RefreshRejected
        ));
        assert!(matches!(
            refresh_error(503, "service unavailable"),
            Error::Status(503, _)
        ));
        assert!(matches!(
            refresh_error(400, "malformed request"),
            Error::Status(400, _)
        ));
    }

    #[test]
    fn a_refresh_transport_error_never_looks_like_a_revocation() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);

        let result = Client::new().refresh_token_at(
            &format!("http://{address}/token"),
            &AccessToken::new("refresh-token"),
            "client-id",
        );
        assert!(matches!(result, Err(Error::Http(_))));
    }

    /// One request against a local socket. This is the refresh grant without
    /// Twitch, so the status and body decide the error exactly as in prod.
    fn refresh_endpoint(status: &str, body: &str) -> String {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // Read the whole request before answering. Closing with the body
            // still in flight makes Windows reset the connection and the
            // client sees an error instead of the response.
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(read) = stream.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
                let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break;
                }
            }
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        });

        format!("http://{address}/token")
    }

    #[test]
    fn a_refresh_response_rotates_both_tokens() {
        let url = refresh_endpoint(
            "200 OK",
            r#"{"access_token":"new-access","refresh_token":"new-refresh","expires_in":3600,"scope":[],"token_type":"bearer"}"#,
        );

        let token = Client::new()
            .refresh_token_at(&url, &AccessToken::new("old-refresh"), "client-id")
            .unwrap();

        assert_eq!(token.access_token.as_str(), "new-access");
        assert_eq!(
            token.refresh_token.as_ref().map(AccessToken::as_str),
            Some("new-refresh")
        );
    }

    #[test]
    fn a_rejected_refresh_over_the_wire_is_a_revocation() {
        let url = refresh_endpoint(
            "400 Bad Request",
            r#"{"status":400,"message":"Invalid refresh token"}"#,
        );

        let result =
            Client::new().refresh_token_at(&url, &AccessToken::new("old-refresh"), "client-id");

        assert!(matches!(result, Err(Error::RefreshRejected)));
    }

    #[test]
    fn a_client_can_be_cloned_with_cancellation() {
        let client = Client::new();
        let cancelled = client.cancellable(Arc::new(AtomicBool::new(true)));
        let result =
            cancelled.media_playlist_once(&Url::parse("https://example.test/a.m3u8").unwrap());
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn a_truncated_segment_body_is_a_transport_error() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let mut seen = 0;
            while !request[..seen]
                .windows(4)
                .any(|window| window == b"\r\n\r\n")
            {
                match stream.read(&mut request[seen..]) {
                    Ok(0) | Err(_) => return,
                    Ok(read) => seen += read,
                }
                if seen == request.len() {
                    break;
                }
            }
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nContent-Length: 500\r\nConnection: close\r\n\r\n",
            );
            let _ = stream.write_all(&[0x47_u8; 100]);
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Write);
            std::thread::sleep(Duration::from_millis(50));
        });

        let client = Client::with_global_timeout(Duration::from_secs(2));
        let url = Url::parse(&format!("http://{address}/part.ts")).unwrap();
        let result = client.bytes_once(&url);

        assert!(
            matches!(result, Err(Error::Http(_))),
            "a body shorter than its Content-Length must be a transport error: {result:?}"
        );
    }

    /// The retry budget is one attempt after the first. A repeated failure
    /// must return, not loop: the count and the elapsed time both prove it.
    #[test]
    fn a_repeated_failure_gets_one_retry_and_then_returns() {
        let client = Client::new();
        let attempts = std::cell::Cell::new(0);
        let started = std::time::Instant::now();

        let result = client.with_retry(|| -> Result<(), Error> {
            attempts.set(attempts.get() + 1);
            Err(Error::Status(503, String::new()))
        });

        assert!(matches!(result, Err(Error::Status(503, _))));
        assert_eq!(attempts.get(), 2, "one retry, then the error is returned");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the backoff is a pause, not a wait: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_failure_that_cannot_recover_is_not_retried() {
        let client = Client::new();
        let attempts = std::cell::Cell::new(0);

        let result = client.with_retry(|| -> Result<(), Error> {
            attempts.set(attempts.get() + 1);
            Err(Error::Status(404, String::new()))
        });

        assert!(matches!(result, Err(Error::Status(404, _))));
        assert_eq!(attempts.get(), 1);
    }
}
