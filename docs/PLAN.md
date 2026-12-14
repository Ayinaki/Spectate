# Spectate: plan

Last updated: 2026-12-11.
Status: v1 implemented. Chat sending, its local echo, and the 20-per-30-second budget are implemented but have not been checked live. The remaining four follow-ups are also in: a chat text-scale slider, a clickable elapsed/remaining VOD time label, per-channel audio precedence, and VOD playback speed. They have not been checked live. Speed is hidden only at the Tiny player-bar tier. M0 to M4 are in the tree: anonymous playback, channel-bar stream metadata, quality switching, fullscreen, chat with native and 7TV emotes, chat sending, full-quality ad-session switching with a labelled 360p preview fallback, stats, settings, and reconnect. The identity slice pulled forward from v2 is also in: a Twitch pairing-code login (the device code grant), a pasted session token as fallback, rotating refresh tokens, DPAPI-sealed storage, an account row, and a followed-channel sidebar. A live run verified metadata, resolution, playback, quality switching, F11/Esc, chat transport, 7TV set loading, ad-session switching, the window rectangles, invalid-token handling, and the public GQL profile query. The pairing login has not completed against a real Twitch account. Long-duration runs, DPI movement between monitors, a busy animated-emote pass, and refresh recovery still need checking. The chrome is borderless with its own top bar, and settings remember the window's size and place, the sidebar state, each channel's quality and volume, and VOD positions. The quality drawer's first row is Best available, which is the app's automatic pick: a channel with no saved rendition starts there, picking a specific rendition saves it for that channel and the next watch starts on it, and picking Best available clears the channel's saved rendition. The Playback section can turn that memory off, and the per-channel map keeps the 200 most recently used channels. M4 is the local HLS proxy, on by default in release builds and off in a debug build unless `SPECTATE_HLS_PROXY=1` or the setting turns it on; the direct path remains the fallback. A split view runs one proxy per pane, each bound to its own loopback port: the second pane's proxy is started with the pane, restarted with its quality or channel, and stopped when the split closes, and the first pane's proxy keeps running. Two live passes caught a real ad break each: a 60 second seek back works through the proxy, and a later pass measured the playback stall inside a break at one 100 ms sample, under the 500 ms exit criterion, with detection to clean at 504 ms, so M4 is met on that sample (see M4). The player bar also has a sleep timer, which pauses playback after 15, 30, 60, or 90 minutes and leaves the stream connected. It dies only when it fires, when the viewer cancels it, or when a channel switch starts a new session; a manual pause does not clear it, and it is not saved. The alhazen backend in M5 remains later work.

## What v1 is

One window that plays one live Twitch channel, with chat, at the quality and delay you choose.

v1 is done when all of these are true on a normal Windows machine:

1. Launch, type a channel, playback starts. No browser process, no web view.
2. The quality picker lists what Twitch reports for that channel and switching does not restart the app.
3. Chat scrolls in a virtualized side panel, with native and 7TV emotes; it follows the newest message while it is scrolled to the bottom, a wheel scroll up pauses the follow behind a Chat paused due to scroll pill and a return button with the number of new messages, scrolling back or the button follows again, and resting on a 7TV emote opens a hover card. All copies of an animated emote share one clock, and only visible rows and their overdraw animate.
4. F11 gives a borderless fullscreen video on the current monitor, the player bar can bring the chat back as a column, and Esc returns.
5. An ad break does not interrupt playback when a clean full-quality session is available.
6. Settings survive a restart.
7. A 30 minute session does not drift into buffering.

That is the whole product. Everything else is later.

## Scope

| Version | In |
| --- | --- |
| v1 | One stream or one VOD, quality picker, play/pause, volume, mute, VOD seek bar with muted ranges, borderless fullscreen, chat read with native and 7TV emotes, a scrolling chat list with a 7TV hover card, optional VOD chat replay, ad break handling, settings, stats overlay |
| v2 | Channel search and audio-only shipped; the delay choice is the Live delay setting (0.1.19). Chat send, pairing login, token paste fallback, and followed channels shipped early and are in the tree. |
| v3 | Local HLS proxy for clean ad transitions shipped, and the short DVR window landed in 0.1.18. 7TV badges, paints, and personal emotes remain. |
| v4 | Multi-stream grid, per-stream audio, chat target picker |
| Never | Browsing the directory as a full site, VOD library, clips management, moderation tools, mobile |

VOD playback is pulled forward from the backlog. The top bar's History button opens the watch history: the last 50 VODs that actually started, newest first, each row showing its channel and saved position, and a click resumes it in the same mpv window. Reopening a VOD with a saved position asks whether to continue or start over; the first ten seconds count as the start and the last thirty as finished, and a Resume VODs switch turns the question off (0.1.17). Right-clicking a row offers Remove from watch history; it drops the row but leaves the saved position, so the channel's archive list still resumes that video. The panel header's Clear all empties the list after a confirm and also keeps the saved positions. A folded History list above the followed channels also keeps each channel watched for 30 seconds or more, newest 200, with a filter box and a Record watch history switch (0.1.18). The channel bar's VODs button and an offline followed row open the channel's archive list, up to 100 newest archives, newest first. It is a list, not a library: chat replay is an option, off by default. The player bar's Chat replay toggle, beside Skip muted and only on a VOD, shows the chat panel and replays that VOD's comments in time with playback; a VOD-only speed button cycles 0.5x, 0.75x, 1x, 1.25x, 1.5x, and 2x through mpv's speed property; speed is in the Compact player-bar tier and hidden only on Tiny; the client asks Twitch's web GQL for comments by offset, pages forward as the playhead advances, drops the queue and refetches after a seek of more than four seconds, and stops at the VOD's end or when the toggle goes off. It loads the channel's 7TV set, so replay messages use 7TV emotes too, and the replay chat stays read-only. Clicking an author highlights that user locally with a Highlight @name chip. The channel bar's quality control stays available, and a VOD quality switch keeps the playhead where it was and stays paused if the VOD was paused. Clicking the video surface toggles pause, as does the player bar button. Resting the pointer on the seek bar opens a preview popup above it: the app asks the web player for the VOD's `seekPreviewsURL`, reads the storyboard info JSON, and lazily loads the high-quality sheets. The popup is a non-activating window because mpv covers the main window; it shows the tile and the hovered time, follows the pointer, and closes when the pointer leaves the bar. When a Twitch muted range covers the hovered time, the popup also names the range, as Muted 1:20:00 to 1:25:00, in the brand purple. Twitch can split one mute into touching nodes; the app merges touching or overlapping ranges, with a 0.25 second tail tolerance, before painting or skipping, so the label names the whole stretch. A VOD's position is saved every five seconds while it plays and again on stop or when the app closes, keyed by video id in settings, and resumed after mpv reports the file loaded. A position within ten seconds of the end is discarded, so a finished VOD starts at the beginning next time. The player bar under the video has icon controls for play/pause, 10 second jumps, mute, fullscreen, stop, fill, and Chat in fullscreen, a draggable volume slider, a Skip muted toggle, a seek bar, and the playback state, plus the decoded resolution when the pane is wide enough. Live playback adds Go live, which re-resolves the current channel and starts its fresh live edge without clearing chat or the rest of the layout. A percent seek is unreliable on an open-ended live playlist with no finite duration, and a long pause can outlive the URL from the original resolve. If the fresh resolve fails, the stored clean URL is a fallback and the existing reconnect path takes over. A live load starts two segments before the end of the playlist, about four seconds, so the next segment arrives before playback reaches that end and stalls. The Live control seeks to that same margin instead of the last frame. A VOD puts Previous and Next in the channel bar's actions row with the quality picker and the VODs button instead of the player bar, labelled Previous VOD and Next VOD, and Previous and Next at narrow widths; each appears only when the open archive has that neighbour, they step through the channel's archive order newest first, the open archive list is reused as the sequence, and otherwise the channel's latest 100 archives are fetched. Both buttons share that row, height and baseline with the Quality and VODs actions, so the four controls line up as one group. Skip muted seeks exactly past the whole muted stretch, joining ranges Twitch split into touching parts. The player bar's control glyphs are Iconoir SVGs embedded from `assets/icons` rather than font characters, and the volume icon changes with the level. The volume slider's thumb and percentage label share the full 0 to 100 range; the 10 second jump buttons keep their labels. Skip muted is saved in settings; while it is on and a VOD is playing, the 250ms poll seeks to the end of the Twitch muted range under the playhead, with a one second cooldown so the stale position cannot issue the same seek twice. On a VOD the seek bar paints Twitch's muted ranges in the brand purple. A VOD session skips live chat transport, ad polling, and live-end recovery; chat replay loads the channel's 7TV set only while it is on. Only the rows on screen are built, and only their thumbnails load. The list is a right-column panel that replaces chat, and it slides into the right column over 200ms instead of appearing in one frame; the video pane follows the animated width, the chat and the history swap in place when the chat already shows, and closing it slides out when the chat is hidden.

## Decisions

### 1. mpv window before an integrated surface

mpv gets a window handle with `--wid=<HWND>` and draws into it. It already handles live HLS, MPEG-TS, fMP4, H.264, HEVC, AV1, hardware decode, and cache tuning on Windows. The player requests `--hwdec=auto-safe` by default; the settings sheet's Playback section has a Hardware decode switch that sets the property to `no` at runtime for comparison, and the choice is saved. That deletes the two hardest parts of the extension: the MPEG-TS-to-fMP4 remuxer and the MediaSource buffer manager.

The cost is real: the video is a separate native window. GPUI cannot paint on top of it. The v1 player bar lives in a reserved strip at the bottom of the video area, and the mpv window is fitted above it. mpv's OSC and a transparent always-on-top overlay window remain later options if the reserved strip feels wrong.

The app gives mpv an owned, click-through video window with `--wid` and positions it inside the GPUI shell. The shell is responsive: the Following sidebar is 220px at 1100px and wider, a 60px avatar rail below that, and absent when signed out below 1100px; chat is 300px and visible at 900px and wider, hidden below; the top bar compacts below 760px; the player bar is 76px; the channel bar is 100px and the tag row is 30px; below 560px of height the channel bar is 88px and the tag row is removed. The tag row only takes space when the channel actually has tags. The pure rules live in `crates/app/src/layout.rs` and are tested at 640x480, 900x600, and 1280x720. GPUI renders through DirectComposition on a window without a redirection bitmap, so a child HWND is not composited and the video was invisible; the separate owned window is above the GPUI window and mpv creates its `mpv` child inside it. The z-order is explicit: `SetWindowPos` treats `hWndInsertAfter` as below, so passing the owner left the video under the opaque GPUI window and the video looked black until the app was clicked. The video is now inserted above its owner, after the window currently above the owner. The video window stays visible while Spectate is in the background, so the app can be watched on a second monitor; it hides while the owning window is minimized, while Settings, the login panel, the shortcuts panel or the quick switcher covers the shell, and in audio-only playback. mpv creates its output window inside the host before it has a frame, and a window with no frame is a hole onto the desktop, which is the gray seen while a stream buffers or reconnects. The host therefore stays hidden from the start of a load until mpv reports `playback-restart`, the event it sends once the first frame is rendered, and the shell's black video area shows meanwhile; a moving `time-pos` shows the host for a player that sends no restart. The show resizes the host by two pixels and restores it, because a same-size show leaves mpv's output unpainted; the restore and redraw run on a short-lived thread and coalesce, so the shell does not sleep. MPV startup runs on the background executor with a playback generation and a cancellation flag, so a slow pipe connect cannot block the shell or replace a newer session. A live run played 1920x1080 at 59.94 fps in a 620x840 area. Debug builds move the console window to the top of the app's display at startup, so a development run leaves the primary monitor clear.

The window reopens at the saved place and size, and still maximized if it was; a saved rectangle that no longer fits any monitor opens centred on the primary at 1600x900. The window is created hidden and shown only after GPUI has drawn one frame, so its first visible frame is the splash and never an empty window over the desktop or under a maximize transition. On launch the window shows a splash with the brand mark and wordmark centred on the app background, held while the first follow refresh runs, so the login, followed channels, avatars, and stream titles are loading behind it, then faded out over about 260ms while the shell appears underneath; a slow refresh can keep the splash up longer. An indeterminate bar under the wordmark, a 168x3 track with a 56px fill that sweeps back and forth every 1.1 seconds, shows that the launch is still working; it is not a percentage. The last watched channel is looked up once behind the shell, and the channel field stays usable meanwhile: a live channel opens and plays, an offline one gets one calm line and no retry, and a name Twitch no longer knows is dropped and said once. The Playback section's Reopen the last channel switch turns this off. Its Move to the next live channel when a stream ends switch, off by default, hands playback to the next live followed channel in the sidebar order when the watched stream goes offline; it fills only an idle pane, the one whose stream just ended, so a split never loses the channel the viewer picked in the other pane; it waits ten seconds after a pause, seek, or channel switch, refreshes a followed list older than 30 seconds before it picks, and says when no other followed channel is live. The shell is Twitch-shaped but not a clone: the left column lists the saved channel and, when signed in, every fetched followed channel in a scrolling column with avatars, live state, game, and viewers. Offline followed channels are dimmed and labelled VODs; clicking one opens its archive list instead of starting a stream. Right-clicking any followed channel opens a context menu with Add to favourites or Remove from favourites and Open VODs, plus Reset to global settings when that channel has its own quality, volume, or mute; Open VODs opens that channel's archive list without starting a stream. Favourites are saved in settings as normalized logins: live favourites sort above the other live channels in the live group by viewers, and offline favourites sort above the offline group, which keeps its name order. A favourited row marks itself with an easy-to-see star in the brand purple: left of the name when the sidebar is expanded, and in the avatar's top corner in the collapsed rail. The menu opens in its own non-activating window beside the sidebar above the video, so it sits clear of the followed rows and is not cut off at the edge of the sidebar or the video; it closes on a click in the app window, on the followed list scrolling, and on Esc, and a right-click on another channel closes it and opens the new row's menu. Hovering a live row shows a fixed-size card with its preview thumbnail, a title area of up to two lines, its game, and viewers. The card always opens in its own non-activating popup window beside the sidebar, expanded or collapsed, so it sits above the video instead of covering the followed list; the fixed 240x213 geometry keeps the window shadow on the card. It stays closed while the followed-channel context menu is open, so the preview cannot cover the menu, and it resumes once the menu closes. It closes when the pointer leaves the row, another row is hovered, playback starts, a VOD opens, the followed list scrolls, the sidebar or fullscreen state changes, or the pointer leaves the app client for another monitor. The background poll checks the native cursor against the client rectangle because GPUI does not send hover-off when the pointer crosses straight to another monitor. The keyboard gets the same card: the followed list's cursor row wears it while the list holds the keyboard, and Tab, Esc, or a click into the channel field takes it down. Shift+F10 or the menu key opens the row's menu on its first entry, Up and Down walk its entries, Enter chooses one, and Esc closes the menu back to the list. The channel search dropdown takes the keyboard the same way: Down steps from the field into the results, Up and Down walk them, Enter watches the highlighted channel, and Esc clears the highlight before a second press closes the dropdown. The sidebar expands and collapses with a 180ms width animation, and the video pane follows the animated width; the followed list is a virtualized `uniform_list`, so only visible rows are built, and the native video fit is cached until the clip actually moves. The sidebar, right column, quality drawer, fill chrome, bottom controls, and settings sheet all advance on GPUI's painted frame clock with one cubic ease-out, and their wrapper sizes stay fractional during the slide; only the native video fit rounds to physical pixels. The settings sheet animates its card's opacity, size, and vertical offset from one eased amount over 180ms on the way in and 140ms on the way out, and its backdrop dims from the same value. The click-outside test measures that animated rectangle rather than the settled one, so a press on the card always keeps the sheet open and a press on the backdrop always closes it. The video window hides while the sheet is up and returns when the close animation settles, which covers a close during the opening animation. The sheet's Chat section persists the chat text size, the chat column width that the shell layout reads, and send-time labels for live messages, using Twitch's `tmi-sent-ts` and a local UTC offset refreshed on the 250ms poll, so a daylight saving change is picked up without a restart. Every row with a value ends its control column with the same Reset, on a slot that is always laid out, so the control edge and the reset position never move; at the store's documented default the reset is dimmed and inert rather than gone, which also says whether pressing it would change anything. Sliders only move from a press that started on their own track, and a drag ends when the button comes up anywhere, including outside the window. The same sliders answer the keyboard: Tab puts the ring on one, Left and Right step it by one text pixel or five pixels of column width, Shift takes two or twenty, and Home and End land on the ends of the range. Every key press becomes the same edit a drag does, so it can only move the slider the ring is on. The keyboard reaches the rest of the shell too: Tab moves from the channel field through the player bar, the quality button, the open drawer's renditions, the followed list, the titlebar actions, the sidebar's account, log in, Settings, and sidebar controls, the chat composer and Send, and the volume track, and wraps at both ends; the sheet adds its Playback quality chips to the same route; every control on that route paints the same focus ring while it holds the keyboard, and a press that ends off a control gives the focus back; the login card is a keyboard route of its own: its tab group takes focus when it opens, Left and Right change the method, Tab walks only the controls of the branch on screen, and Enter runs that branch's main action; Enter and Space run the focused control elsewhere, and Escape returns from a bar control to the field or closes the drawer and puts the keyboard back on its button. F1 opens a keyboard shortcuts panel over the shell: one table of the keys the app actually reads, grouped by where they work, from playback and seek to chat, the channel field, and the window, and Esc closes it. The panel draws that table, and a test checks the README's Keys section against it, so the list cannot drift from the handlers. Every dialog takes focus when it opens, keeps Tab inside its own stops, and gives the keyboard back when it closes. One focus mark is used everywhere, an accent border with a 2px bar under the control, so the mark shows as a shape and not only as a colour. A reset is one fixed-size box whose held press only changes its colour and ends with the mouse button wherever it is released, so the value changes on a completed click and nowhere else; its ring belongs to the sheet's keyboard cursor, so a mouse press cannot leave a control looking pressed. The stream title stays on one nowrap line and is clipped by the identity column, so a narrow channel bar shows the start of the title instead of only an ellipsis. Its collapsed state is saved in settings, and each channel's quality and volume are remembered with the global values as the fallback. The top bar has the mark and wordmark, channel search, a History button for the watch list, a Watch button, the signed-out Log in action, and window controls. The channel search dropdown opens in its own non-activating window under the field and hugs its rows: one row while the search runs, up to six with the results, so the window shadow sits on the panel instead of around an empty box. The account row sits at the bottom of the sidebar: avatar, display name, and Log out, with Log in again when the token lacks the follows scope; the collapsed rail expands the sidebar from its avatar. The channel field is a custom controller with a caret, pointer drag selection, Ctrl+A/C/X/V, Home/End, and shift navigation; a pasted URL or a leading `#` normalizes to a login, and validation is shown inline in red. Settings writes are debounced 500ms after the last change, a channel change included, and shutdown flushes a pending write. The video sits above the player bar, then the channel bar and the tag row; the right column shows live IRC with native and 7TV emotes, or the current channel's VOD list when toggled. Hiding or showing chat slides the column, with the video and player bar following its width on the same frame. The watch history panel slides the same way when it opens out of an empty right column. The channel bar is the only place the stream's identity lives: avatar, display name, partner and live state, title, game and join date, and a status line reserved for resolving, errors, and notices, with the quality menu, channel VOD list, and chat toggles on the right. When the controls are visible and the video pane is at least 640px wide, the player bar shows the decoded resolution next to the playback state, so a successful load does not add a fourth line to the identity block; the stats panel repeats it with the codec and bitrate. The quality menu slides open inside the bar, with the player following the same animated height, and is available in VOD sessions too, where chat shows only when replay is on. It lists every rendition the session offers, best first, and a VOD switch seeks back to the saved playhead and keeps a paused VOD paused. If the saved login cannot unlock 2K, the drawer says so. Twitch withholds its 2K/1440p renditions from anonymous sessions, so playback token requests carry the saved web session token when there is one and fall back to the anonymous listing if Twitch rejects it; a pairing-only login still plays, without 2K. The separate video info strip is gone. The chrome theme is warm graphite with a bone text ramp, bone primary actions with dark ink, and one Twitch purple accent for selection, focus, the favourite star, the boot splash bar, and muted VOD ranges, with its hover, pressed, muted, selection, and readable-on-chrome variants mixed from that one value rather than picked by hand; red keeps two separate jobs, a live red for live state and a deeper danger red for destructive chrome, so neither reads as the accent; the mark is a solid bone lens with a signal play glyph and a notch at the upper right, and the wordmark is title-case bold. Chat send is present with a local echo and a 20-per-30-second budget, but it has not been checked live. Because the video window is separate, no GPUI element can overlay it; the player bar owns a reserved row at the bottom of the video area and the mpv window is fitted above it. Seek previews use the same popup-window workaround as the follow card.

The alternative, `libmpv` render API into a GPUI texture, needs a GPU interop path GPUI does not expose on the DirectX 11 backend. Per-frame BGRA upload at 1080p60 is about 500 MB/s of copying, which is the cost alhazen pays and why it is the v5 experiment rather than the foundation.

### 2. The core owns playback, the renderer is a backend

Token resolution, playlist parsing, variant choice, ad detection, and session state live in `spectate-twitch`. The renderer receives a resolved playlist URL and commands. Nothing in the core imports mpv types, and nothing in the mpv backend parses HLS.

This is what makes the alhazen experiment cheap: a second backend, not a second player.

### 3. Ad handling: switch lists, do not watch or fake

Twitch marks ad segments in the media playlist. The extension never enqueues them, and during a break it opens a second session with `playerType: "picture-by-picture"`, which returns a 360p playlist. Spectate keeps full quality by opening fresh `popout`, `mobile_web`, and `embed` sessions and validating their live tails before switching.

Two rules:

- Never enqueue a segment whose `#EXTINF` title says it is an ad.
- Never send ad impression or quartile events for an ad that was not shown.

The implementation polls the selected media playlist every second. When the tail is an ad it opens fresh full-quality sessions as `popout`, `mobile_web`, and `embed`, fetches each candidate's selected media playlist, and switches only when the live edge is content. A live probe during a pge4 break found four Amazon ad segments on the `site` list while `popout`, `mobile_web`, and `embed` all returned 1080p with clean `live` tails at the same moment. The `picture-by-picture` list was also clean, but only at 360p. The app promotes the first clean full-quality session to current playback and retries every five seconds if none is available. The original media playlist stays the poll target and the clean session is kept only as a backup URL, so a break causes one switch instead of a new clean session on every poll; when the original tail is clean again the app returns to it. On the direct path the clean session keeps playing if it catches a later ad, because another session cannot avoid a channel-wide break. If every full-quality session carries the break, it falls back to a clean `picture-by-picture` preview, labels the lower-quality preview in the status line, and keeps retrying the full-quality lists so it can upgrade during the break. No ad events are sent. A channel-wide break can still include the preview list; in that case the current stream keeps playing the break until a clean session exists. The network path for the preview is covered by an ignored live test.

The second rule is a deliberate departure from the extension. It fires impression, four quartiles, and pod-complete events three seconds after a break begins, for ads it skipped. That misreports delivery. If the streamer should be paid, the honest paths are watching the ad or subscribing.

### 4. Credentials: anonymous playback, Twitch pairing login for identity

Public streams resolve a playback token without any login, and playback stays anonymous. Login powers followed channels, the account row, and chat sending with both chat scopes.

Login uses Twitch's device code grant, the flow a public desktop client can run without a secret. The viewer creates one app in the Twitch developer console, sets the client type to Public, and pastes the app's Client ID into the login panel. That id is public, so it lives in `settings.json`; no secret is shipped, embedded, or written to disk. Spectate calls `POST https://id.twitch.tv/oauth2/device` with `scopes=user:read:follows chat:edit chat:read user:read:emotes`, shows the returned code, and polls `POST https://id.twitch.tv/oauth2/token` with the device grant until the viewer approves it at `twitch.tv/activate`. Twitch's 400 `authorization_pending` response means keep polling; `slow_down` adds five seconds to the interval. The access token and the rotating refresh token are sealed with Windows DPAPI in `%APPDATA%\Spectate\auth.bin`. They never go into `settings.json`, a log line, or an error string. The access token lasts four hours, so a 401 from validate is retried once through the refresh grant and the new refresh token is saved. A failed refresh sends the viewer back to the pairing panel. Refreshes also run when the 60 second follows poll hits a 401. The poll pauses while the window is not focused or the sidebar is hidden. Logging out deletes the file.

Pasting the website `auth-token` stays as a fallback, but Twitch does not guarantee that token's scopes. The login panel and the account settings state what each path gives: pairing brings followed channels and chat but playback stops at 1080p, while the website token unlocks 2K but is the whole account session and often lacks `user:read:follows`. The token field says that plainly: it is the whole session, not a Spectate login; anyone holding it can act as the account; it can be ended from any device; and the followed list usually stops working. The account row repeats the cost when a token login is active. The app confirms a pasted token once before it is saved, offers the pairing code as the safe answer, and rejects a prefixed or overlong token pasted into the Client ID field. The scope decides the followed list: a login without it shows an empty state with a pairing-code action instead of an error, and the account row names the active mode. Pairing is primary because it requests `user:read:follows`, `chat:edit`, `chat:read`, and `user:read:emotes` up front, and a pairing login always arrives with them. The fetch stops after five pages of 100, and the sidebar renders every fetched channel in a scrolling column. A pasted token without both chat scopes can still read chat anonymously, but the composer stays disabled until the viewer logs in again.

### 5. Chat over IRC, send with a scoped login

`wss://irc-ws.chat.twitch.tv:443` with IRCv3 tags gives display names, colors, badges, and native emotes in one socket. Anonymous read uses a `justinfan` nick. A login with `chat:edit` and `chat:read` sends `PASS` and `NICK` before joining; the ordered command queue turns `send` into a `PRIVMSG` only after the join succeeds. A token without both scopes keeps the anonymous reader and disables the composer.

EventSub is the fallback if Twitch retires IRC. It needs an app token and subscriptions, so it is more setup for the same messages.

`spectate-chat` owns the socket thread, IRC parsing, the emote resolver, and the send queue. The thread sends `CAP REQ :twitch.tv/tags twitch.tv/commands`; anonymous read uses a `justinfan` nick, while a login with both chat scopes sends `PASS` and `NICK` before joining. It answers `PING` and reconnects after a close or a transport error. A bounded 512-event sync channel carries messages; a full queue drops chat under overload instead of growing without limit or blocking the socket reader, while connected, room id, disconnected, and chat-rejection notice events still block. A separate 64-command queue sends `PRIVMSG` only after the join succeeds and is discarded when a connection ends. Twitch does not echo a sent message back, so the UI adds a local echo from the signed-in identity. A `:` typed in the composer, or the Emotes button beside the field, opens the emote picker: a wrapping grid over the field that filters as the name is typed. Its sections are recent picks, the channel's 7TV set (which merges FFZ and BTTV), the channel's own Twitch emotes, then the viewer's own emotes including sub emotes. A repeated name shows once, in its first section, and the grid stops at 512 cells. A cell shows only the image, and the hovered or selected name shows on one line under the grid. Arrow keys move, Enter and a click pick, and Escape closes the grid and leaves the draft alone. A pick replaces the `:fragment` with the emote name and a space, so the text before and after the fragment stays. A channel rejection notice removes that echo and puts Twitch's reason in the chat status. Connected, Connecting, and Chat offline keep the header's 70px label; a refusal, a failed send, a failed connect, or a dropped connection takes a two-line row above the composer for 12 seconds, so the reason reads in full without pushing the composer down. Chat search reads the rows the panel still holds, including the 2000-row scrollback (0.1.19). A reply carries one dim line above it with the parent's name and the parent's text cut to 80 characters (0.1.19). Clicking a name opens a person card with Open channel, Copy name, Reply and Hide @login (0.1.18). Chat filters hide commands, bots and logins. The UI keeps a bounded deque of chat rows and one `gpui::list` with `ListAlignment::Bottom`; only visible rows plus 320px of overdraw are laid out, painted, and animated. The deque holds 200 rows while the viewer is at the bottom of a playing stream, and 2000 while they read scrollback or a live stream is paused, so a busy channel keeps a readable history; the rows go back to 200 when the viewer returns to the bottom. Native ranges and 7TV words resolve once into text and emote fragments cached by message id with their image keys already built, not on every paint, and each decoded GIF stores its cumulative frame starts so a paint binary searches for the frame. Image downloads cap at 3 in flight, the cache's 96 MiB budget divided by the 32 MiB decode cap, and 128 waiting. The picker's sets queue their emote images as they arrive, before a message or a cell uses one, and each 7TV or Twitch emote keeps its download on disk under its emote id, so a channel opened before decodes its emotes without the network. Image completions set a dirty flag that the 250ms poll coalesces into one repaint, and a trimmed message releases its emote image reference. The channel's numeric id comes from the playback token, with `room-id` from chat as the fallback.

### 6. No Helix dependency for playback

Helix has no playback URL. Playback comes from GQL plus usher. Use GQL anonymously for channel and stream metadata, including the public profile fields (avatar, join date, partner role, tags). Helix is used only for the viewer row and followed channels, which need the user token. Anonymous Helix calls with the site client id return 401, so the profile query must not use them.

### 7. 7TV is the first third-party emote source

Twitch native emotes alone look broken on channels that use 7TV, so 7TV is part of the chat feature, not a decoration. FFZ and BTTV ship behind the same resolver.

Resolution is client-side and pure: message text plus two emote sets in, fragments out. The channel set comes from `GET /v3/users/twitch/{channel_id}`, with the split fetch fallback to `/v3/emote-sets/{set_id}` when the inline set is null. The global set comes from `GET /v3/emote-sets/global`. Cache both per channel, refresh on join, and resolve channel names before global ones.

Badges, paints, and personal emotes need per-user lookups, so they are v3. A mid-stream emote-set change does appear live: one EventAPI socket per viewed channel subscribes to `emote_set.update` for the set id fetched on join, and a dispatch triggers one refetch that replaces the resolved set. A channel switch closes the socket with the old set.

The implementation uses `ureq` on GPUI's background executor, with an 8 second deadline and one retry for timeouts, I/O failures, rate limits, and 5xx responses. Image downloads share one pooled client, so a burst of visible emotes reuses its CDN connections instead of opening one per image. It prefers 2x WebP for still emotes and the 1x GIF for animated chat rows when the set has one, downloads images per emote id, decodes GIF frames with the `image` crate, and hands a multi-frame `gpui::RenderImage` to the chat renderer. The hover card takes the 2x GIF so it animates, falls back to the 1x GIF, and uses the static 4x WebP only when the set has no animated file; it keeps the normal GIF file name rather than the static-name alias. If the chosen GIF exceeds the download or decoded-byte cap, the card retries down the chain from 2x GIF to 1x GIF to the static 4x WebP instead of becoming a five-minute gray placeholder. A download is capped at 8 MiB, an emote or avatar still at 1024px, and a GIF at 1024 frames or 32 MiB of decoded pixels; storyboard sheets use a 4096px edge and the same decoded-byte cap. The frame cap covers 7TV uploads up to 1000 frames, while the byte cap still rejects an oversized payload. The cache holds at most 400 decoded images and 96 MiB, with at most three decode tasks in flight, so the decodes cannot outgrow the byte budget, and LRU eviction; a completion whose key was removed while it loaded is dropped. The picker prefetches the images of every section when the sets arrive, and images are kept on disk in `%APPDATA%\Spectate\emote-cache` under a 256 MiB cap, keyed by 7TV id for 7TV images and by numeric id for Twitch CDN images. A decoder-rejected disk copy is retried at once, and a failed download retries once immediately and then waits five minutes. A chat row renders the emote name as text until an image arrives; a picker cell leaves the box empty until its image arrives and shows the name only when the load has failed.

Chat animated emotes do not use GPUI's `img`, because its frame index and clock are private per element: duplicate emotes would start at different offsets, and a paint slower than the GIF frame delay would advance one frame per paint and permanently slow playback. Chat paints a loaded image through `Window::paint_image` from a shared epoch computed once per app render, so every copy selects the same frame and a slow frame skips ahead instead of accumulating delay. An animated image in a rendered row asks for its next paint at that frame's deadline instead of the display's next frame, so one emote does not hold the shell at the monitor's rate, and a still image asks for no repaint at all. The hover card uses the same deadline in its own window. The image cache exposes a non-mutating peek for reads, and its removal drops a pending load without charging bytes.

The protocol section has the endpoints and the field shapes.

### 8. Fullscreen is a borderless window

F11 calls `Window::toggle_fullscreen()` on the GPUI window; Esc leaves. On Windows this covers the monitor without decorations rather than switching display modes, so alt-tab, the taskbar, and multi-monitor behavior stay normal. There is no exclusive display-mode switch.
While it is fullscreen the window carries `WS_MAXIMIZE | WS_BORDER`, the style flags OBS's Game Capture fullscreen detector skips, so that source does not capture Spectate automatically. GPUI's fullscreen style drops `WS_CAPTION`, which contains `WS_BORDER`, so the window procedure keeps both bits in the pending style before it applies, and it drops them when GPUI restores the style on exit. The explicit capture modes still work. GPUI recalculates the frame, so the border style would draw a 1 px frame and take 2 px off the client area; the window procedure keeps the whole window as the client while the mark is active, so no frame is drawn.

F12 is the windowed fill mode: the video takes the whole client area of the current window without resizing, maximizing, or moving it, so a snapped or dev-sized window becomes a big video with the chrome hidden. The player bar's Fill button toggles the same state, and Esc or the button leaves it. Both modes hide the top bar, sidebar, channel bar, and tag row, and the video rect takes the window. Fullscreen adds an optional chat column, started from the normal chat state and toggled from the player bar, which shrinks the video while it is on; on a VOD it follows the chat replay setting, and windowed fill always hides chat. The controls strip still shrinks the video while it is visible. The two states are exclusive, so entering either leaves the other.

The native Windows frame is removed with `TitlebarOptions.appears_transparent`. The app draws its own 56px top bar. The logo and the empty bar are `WindowControlArea::Drag` regions, so the shell sees the bar as a caption and shows the Windows 11 snap layouts while the pointer rests on maximize. On the first move of a caption press the app posts `SC_MOVE` to the shell, which is the only way to enter its modal move loop and get the native edge snap previews. While that loop runs the app pauses GPUI's repaint work for caption drags: the 10ms move-loop timer is swallowed and the `WM_PAINT` draws are validated without drawing, because a move does not change the layout and a full redraw of the chat and follow columns on every paint turned the drag into 12 FPS. A border resize keeps the timer. A caption drag that starts on a maximized window restores it, and crossing monitors resizes it, so those drags let exactly one paint lay out the new bounds and then validate the rest: the drag keeps the display rate instead of returning to the timer. The video window still follows each `WM_MOVE`, and a final invalidate paints the state after release. This removes the redraw cost. On a real drag with video playing the guard swallowed about 240 paints per second and the chained `WM_MOVE` stayed near 1.2-1.3ms, so the video reposition is not the bottleneck. GPUI 0.2.2 does not reliably enter that loop for this frame, so the same press also arms a fallback: if the window origin has not changed within 120ms, the app moves the window by the pointer delta. The fallback has no preview and no snap; the layouts grid on maximize and Win+Arrow remain the snap paths. The app never snaps on its own, and no anchor runs on bounds changes to pull a drag back. The minimize, maximize, and close glyphs are `WindowControlArea::Min`, `Max`, and `Close` regions, so the shell sees them as caption buttons and shows the layouts grid. The app's own click handlers perform the three actions and stop propagation so the shell does not repeat them, and a caption double click toggles maximize through the app. The shell's Win+Left and Win+Right work because the window keeps `WS_THICKFRAME` and `WS_MAXIMIZEBOX`. Minimize, maximize or restore, and close are app-drawn buttons that call the native window actions, and their glyphs are embedded SVGs tinted by GPUI rather than font characters: Iconoir's for the player bar, and dedicated 14px caption files for the window buttons, where the shared 24px view box had shrunk the maximize square and the close X below the Windows 10px figures. GPUI still handles the resize border and the maximized work-area insets.

The mpv video window resizes with the parent. Because GPUI cannot paint over it, the controls do not overlay the video: while the controls are visible the video rect shrinks by the 76px player bar, and after 2.5 seconds without a mouse move the strip disappears and the video grows back. The top bar hides in fullscreen and in windowed fill, and chat hides in fullscreen unless its player-bar toggle is on and, on a VOD, chat replay is enabled. A transparent topmost overlay window is the later alternative if the resize feels wrong.

A live run on the secondary display confirmed the behavior: F11 produced an owner rectangle of the full display and a video rectangle of the same bounds; a mouse move shrank the video to display height minus 64; Esc restored the normal window and the 620x840 video rect. The keyboard path uses a second focus handle on the shell root because the channel input is unmounted in fullscreen.

Keyboard focus is the trap. The video window is created with `WS_EX_NOACTIVATE` and `WS_EX_TRANSPARENT`, so clicks and keys stay with GPUI, and `--no-input-default-bindings` keeps mpv from handling input. Drive everything over IPC. This is the one place a small `unsafe` Win32 call is justified.

### 9. Adaptive quality steps on measured drops

mpv already reports `frame-drop-count` and `decoder-frame-drop-count`, and Stats already prints their sum. The app now samples that sum on its 250 ms poll and judges the difference over a 10 second window: 2 drops per second across a full window is a struggling decoder, so live playback drops one rendition. A load starts a fresh window and six seconds of warmup, because a load drops frames on its own, and the cooldown from an earlier step keeps running. Each step starts a 30 second cooldown before the next decision, which is what stops a step from oscillating, and the app climbs back only after 60 seconds of clean playback and only as far as the rendition that playback started on. A rendition the viewer picks by hand is a pin: no automatic step in either direction, and an automatic step never writes the saved quality or the per-channel preference. The pin outlives the player it was picked on: a recovery, a replaced mpv, or a fallback to the direct stream on the same channel keeps it, with the ceiling and the last automatic note. Only a new stream clears all three: a different channel, a VOD, or the first resolve of a channel. The drawer's first row, Best available, is the automatic pick itself: choosing it clears that channel's saved rendition, so the next watch starts on auto again and the adaptive steps are free to move. The last step is named in Stats, for example `stepped down to 720p: dropped frames`. A break, a clean backup session, and a preview are left alone, because switching a rendition there would restart the proxy mid-splice; a VOD keeps its own picker. Audio only is the Audio rendition in the quality menu, and it is the only audio-only control: picking it also hides the video window, and picking a video rendition brings the window back. The rules are a pure state machine in `crates/app/src/adaptive.rs` with recorded sample series as tests.

## Architecture

```
+--------------------------------------------------+
| GPUI window                                      |
|  +----------+  +---------------------+  +------+ |
|  | channels |  | video surface       |  | chat | |
|  | sidebar  |  | v1: mpv video win  |  |      | |
|  +----------+  +---------------------+  +------+ |
|                | controls / stats    |           |
+--------------------------------------------------+

spectate-twitch
  auth      GQL playback token, optional viewer token
  usher     URL construction, master playlist
  playlist  parse, variant selection, ad predicate
  session   state machine, retry, ad break switch
        |
        v
spectate-proxy (M4, debug flag)
  splice    synthetic media playlist, ad removal, discontinuity splice
  master    master rewrite, audio groups and renditions preserved
  server    loopback HTTP, per-run path token, segment proxy
        |
        v
spectate-player
  VideoBackend trait
    MpvBackend   spawn mpv, JSON IPC over named pipe
    AlhazenBackend (later)
```

### Crates

```
spectate/
  Cargo.toml          workspace
  crates/
    app/              GPUI shell, windows, input, settings UI
    twitch/           auth, GQL, usher, playlist, ad logic
    player/           VideoBackend, mpv IPC backend
    chat/             IRC client, message model, emote resolver, 7TV cache
    store/            settings, channel history, token storage
    proxy/            local HLS proxy: splicer, master rewrite, loopback server
    fixture/          local HLS and chat fixture for tests
  docs/
```

Package names: `spectate-app`, `spectate-twitch`, `spectate-player`, `spectate-chat`, `spectate-store`, `spectate-proxy`, `spectate-fixture`. The shipping binary is `spectate`; `spectate-fixture` builds the local test stream.

### Key types

The original sketch named `StreamSession` and `SessionState`. Neither exists in the tree. The app holds playback in `PlaybackSession` in `crates/app/src/ui.rs`, and `spectate-twitch` parses the variants from the master playlist.

`VideoBackend` carries playback commands:

```rust
trait VideoBackend {
    fn load(&mut self, url: &Url, start_paused: bool) -> Result<()>;
    fn set_paused(&mut self, paused: bool) -> Result<()>;
    fn set_volume(&mut self, volume: f32) -> Result<()>;
    fn set_speed(&mut self, speed: f64) -> Result<()>;
    fn set_hardware_decode(&mut self, enabled: bool) -> Result<()>;
    fn set_audio_only(&mut self, audio_only: bool) -> Result<()>;
    fn seek(&mut self, seconds: f64) -> Result<()>;
    fn seek_relative(&mut self, seconds: f64) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn stats(&self) -> BackendStats;
}
```

Do not put playlist logic behind this trait. It is a transport for a URL.

Chat resolution is separate and equally pure:

```rust
struct ChatMessage {
    author: Author,        // display name, color, badges
    fragments: Vec<Fragment>,
}

enum Fragment {
    Text(String),
    Emote(Emote),
}

struct Emote {
    id: String,
    name: String,
    source: EmoteSource,   // Twitch, SevenTv
    zero_width: bool,
}
```

The resolver takes the message plus the cached sets and returns fragments. No network, no rendering.

### mpv control

Spawn a bundled `mpv.exe`:

```
mpv.exe --wid=<hwnd> --no-config --title=Spectate --no-border --no-osc
       --keepaspect-window=no --auto-window-resize=no --no-input-default-bindings
       --focus-on=never --idle=yes --input-ipc-server=\\.\pipe\spectate-mpv-<id>
       --cache=yes --demuxer-max-bytes=64MiB --network-timeout=10
       --stream-lavf-o=reconnect=1,reconnect_streamed=1
       --demuxer-lavf-o=live_start_index=<n> --msg-level=all=warn,ffmpeg=info
       --hwdec=auto-safe --keep-open=yes --keep-open-pause=yes
```

mpv starts idle, then the app sends `loadfile <playlist-url> replace` over the pipe. The URL is not in the process command line. mpv 0.42 removed `--focus-on-open`; `--focus-on=never` replaces it.

Talk JSON IPC over the named pipe: `loadfile`, `set_property pause`, `set_property volume`, `get_property`, and observe `file-loaded`, `end-file`, `property-change`. Parse one JSON object per line. No libmpv linking, no C build step, and the player can be replaced without recompiling the core.

### Session state machine

```
Idle -> Resolving -> Tuning -> Playing
                        |          |
                        |          +--> AdBreak -> Playing
                        +--> Recovering -> Playing
                                        |
                                        +--> Ended
```

`Resolving`: GQL token. `Tuning`: usher, master, variant. `Playing`: media playlist polling at half the target duration. `AdBreak`: normal list ends with an ad, clean list is running. `Recovering`: token expired, playlist 404, or mpv `end-file`.

## Milestones

### M0: shell

GPUI window opens, settings load and save, a channel name can be typed, tracing goes to a file. No video.

Exit: window opens at the saved size, settings round-trip, `cargo clippy` clean.

### M1: play a stream

Resolve a public channel anonymously, fetch the master playlist, pick the best variant at or below the saved quality, hand the URL to mpv in the video window. Quality switch reloads mpv at the new variant.

Exit: three channels play for 10 minutes each; quality switch works; borderless fullscreen tracks a monitor change; token expiry is handled by re-resolving.

Embedding, one quality switch, and one fullscreen pass are verified. A live app run resolved a channel, created the video window over the GPUI window, kept focus off it, switched from source to 720p60 without restarting, filled the secondary display on F11, and restored on Esc. A later unfocused launch proved the video stays above the owner from the first frame; the earlier run had it below the owner and black until a click. The three-channel run, monitor movement, and token-expiry recovery are still open.

This is the go/no-go milestone. If embedding mpv in GPUI is miserable, stop and rethink before building chrome around it.

### M2: chrome and chat

Top bar with the channel field. Channel bar with title, game, viewers. Bottom controls outside the video rect, hidden in fullscreen until the pointer moves. Chat panel with IRC read, badges, colors, native emotes, and 7TV emotes from cached sets. Settings window.

Exit: a full session is usable without touching a terminal, and 7TV emotes render correctly in a channel that leans on them.

Chat is live: anonymous IRC delivered messages, the channel and global 7TV sets loaded for a busy channel, and native and 7TV fragments share one resolver. The last 200 rows of each of the 10 most recently watched channels stay in memory and come back when that channel opens again, rebuilt through the live append path so mentions, link runs, and raid rows look the same as new ones, and nothing about them is written to disk. The channel bar shows the stream state, title, game, join date, partner state, viewers, and tags. Settings are an in-app sheet opened from the sidebar's account button, with Account, Playback, Chat, Keys, and Diagnostics sections, rather than a separate window. Every row in it changes something except the read-only build, log, and settings file details in Diagnostics and its Copy diagnostics button, which puts the build, machine, playback facts, and the last 20 redacted log lines on the clipboard for a bug report. F1 opens a shortcuts panel grouped by where each key works, and the video steps aside while it is open (0.1.18).

The identity slice pulled forward from v2 is in: pairing-code login, DPAPI-sealed session with refresh, account row, and a followed-channel sidebar fed by Helix. Invalid-token handling and the public profile query have live tests. The pairing login has not completed against a real Twitch account yet.

### M3: clean playback

Ad predicate, ad-free second session, list switching at segment boundaries. Stats panel with resolution, codec, bitrate, buffer, dropped frames and delay, drawn in the chat column, the archive column when that replaces chat, or a card over the video. Reconnect handling.

Exit: a two hour stream with at least three ad breaks plays through without a visible ad and without a permanent stall.

Full-quality ad-session switching, the stats panel, and reconnect are implemented. A live break was detected, and the app moved to a clean `popout` session at the same 720p60 rendition. A clean 360p `picture-by-picture` preview path is implemented for breaks that cover every full-quality session; the network path is tested, but the automatic switch has not been observed because the sampled breaks also covered the preview. The two-hour, three-break run has not been done.

### M4: local HLS proxy

A localhost HTTP server that presents one synthetic media playlist to mpv. It fetches the normal and clean lists, drops ad segments, splices clean segments with `#EXT-X-DISCONTINUITY`, inserts a discontinuity around an ad dropped from the middle of a normal window, and keeps a sliding window. This removes the reload on every break and gives a small DVR buffer. The player bar shows whether the proxy is off, waiting, starting, ready or failed, and adds a Live control with back and forward 10 second steps and a seek rail once the window is seekable. Those steps use the selected DVR window (60, 180, or 300 seconds, default 180), so a rewind stops at the oldest segment of the chosen window. Settings, Playback also has a Live delay choice (0.1.19): Small starts on the newest segment with a 2 second margin, Normal starts two segments in with 4 seconds and is the default, and Large starts four segments in with 8 seconds. The segment cache budget follows the window: 64 MiB and 36 segments for 60 seconds, 192 MiB and 108 for 180, and 320 MiB and 180 for 300, so the longest window holds its whole window without evicting bodies it still needs.

Implemented in `spectate-proxy`: a release build turns it on by default, a debug build keeps it off unless `SPECTATE_HLS_PROXY=1` or the setting turns it on. The proxy binds `127.0.0.1:0`, builds a 32-character per-run path token, and serves a rewritten master, one spliced media playlist, and every segment and init section itself. mpv loads a master with the selected rendition and every loopback URI; no usher or CDN address reaches it. The app still resolves the token, the master, and the variant, and the proxy reuses `spectate-twitch` for the ad predicate, variant matching, and clean-session resolution. On a quality change the app starts a new proxy for the new rendition, because one proxy serves one rendition. The init route honors an `#EXT-X-MAP` `BYTERANGE`: the proxy fetches the upstream body and serves exactly the named slice, and refuses a body shorter than the range. A bounded LRU keyed by upstream URL and range keeps repeated init requests from refetching; segment bodies are cached in a bounded LRU whose entry and byte caps follow the DVR window. The rendered `#EXT-X-MAP` URI already addresses that slice, so the tag drops the `BYTERANGE` attribute; keeping it made mpv range-request the sliced body and cut it a second time. A master with separate rendition URIs, or any other tag that names an upstream URI, is declined and the app streams directly, so that case bypasses the loopback boundary; there is no second proxy path for it. Session metadata tags are dropped instead, since they carry no media.

The splicer is pure and sits behind the `Upstream` trait. `spectate-proxy` tests it with recorded playlists for ad removal, program-date-time and live-edge joins, discontinuity splicing, media and discontinuity sequences, target duration, the sliding window, missing segments, init maps with `BYTERANGE`, and the master rewrite. The HTTP tests drive the real server against a recorded fake upstream: an init body larger than the requested range (the response is exactly 720 bytes at the tagged offset), a body shorter than the range (the response is 502), an init tag without a range (the whole body is served), and a healthy clean session while the normal list fails. The ignored `local_playback` tests generate HLS with ffmpeg and play it through the proxy with the pinned mpv: one TS stream with a scripted break and seek, and one fMP4 stream whose 1334-byte init sits behind 512 bytes of prefix, so mpv decodes a frame only when the init route serves exactly the tagged slice.

Exit: switching into and out of a break costs less than 500 ms of playback, measured; seeking back 60 seconds works.

Local pass (generated HLS, 120 s proxy window, 6 MiB demuxer cache, `--vo=null --ao=null`): mpv reported its first decoded frame 301 ms after the load command; the scripted break was detected and spliced with no sampled stall (the longest gap between position updates was 0 ms over the run, sampled every 100 ms); a 60 second seek back resumed in 201 ms. This proves decoding and the proxy window; it does not render a frame, so visible rendering and A/V sync are unverified. A separate fMP4 pass put a 1334-byte init behind 512 bytes of prefix and tagged only the slice; mpv decoded a frame and advanced through the 10 generated segments, which exercises the init range from the upstream body to the player. It also exposed that the synthetic tag must omit `BYTERANGE`; with it, mpv requested the range again on the already sliced body and failed before any segment.

Live passes (`SPECTATE_PROBE_SECS` up to 2700, a 6 MiB demuxer cache, `--vo=null --ao=null`):

- `pgl` (8.0 Mbps): resolved in 270 ms; mpv reported its first decoded frame 1328 ms after spawn, cold, so rendering and A/V sync are unverified. A 60 second seek back resumed in 702 ms; at 8 Mbps the 6 MiB cache covers only a few seconds, so the proxy window served that seek. A real ad break was detected 429 s into playback and lasted 62091 ms, and the proxy went from detection to clean playback in 514 ms. That pass's stall sampler was off: the probe kept its seek record after the 60 second seek resumed and the old gate tested the record's presence, so the printed zero was absence of samples. A seek now always clears the stall tracker, including a seek inside a break.
- `pgl` (second pass): 2700 s without a break.
- `pge4` (8.5 Mbps): resolved in 268 ms, and the first decoded frame arrived 1495 ms after spawn. A 60 second seek back, from 124.0 s to 64.0 s, resumed in 602 ms. A break was detected 591 s into playback and lasted 182061 ms: the proxy went from detection to clean playback in 504 ms, and the longest playback stall inside it was one 100 ms sample, 0 ms of it near the splice.

The sampler wakes every 100 ms, so one 100 ms sample is its floor: the supported reading is no gap above one sample interval, and none at the splice. Both exit numbers are measured once, headless, on one channel: the sampled break gap was one interval, well under the 500 ms criterion, and the 60 second seek back works. It is not a general proof, and the visible path still has no break pass in the app. M4 is met on that measurement.

Normal-list failures are tracked separately from the clean session. While a clean session is serving content, a normal-list 401, 403, 404, token error, or three failures in a row is logged and the clean playlist keeps playing; the clean session is what must stay alive. A fatal normal-list failure with no clean session gets three fresh resolves with 5 and 10 second waits. Each attempt resolves the channel again and fetches the media playlist, so a stale URL or a channel that restarts in that window can come back without the app. If all three fail, or no clean content has arrived for ten seconds, the proxy records a fatal and the app restarts the direct stream, which plays the ad, instead of leaving mpv on an empty playlist. A normal list that answers 429 eight times in a row is not waited out forever: the proxy records a fatal and stops, so the same fallback runs. An upstream body of zero bytes is a 502 on that segment or init request rather than an empty 200 the player has to fail on, and a request head that is malformed or past 8 KiB gets a 400 before the connection closes.

A live file that ends on its own is treated as a dropped stream, not the end of the broadcast. mpv's `end-file` with reason `eof` used to hide the video window, so the one to two seconds before the reconnect resolved played as a black gap; the window now stays up on its last frame with `Reconnecting...` in the status bar. The resolve that follows is what discovers an offline channel, because no offline signal reaches the app before mpv's event, so every live `eof` takes this path. mpv's own messages are kept in a fifty-line ring buffer from `log-message` events and written to the log at warn when a live file ends with `eof`, which is what names the ffmpeg or HLS reason on the next occurrence.

Recovery also covers the two causes the app can see before mpv fails. The main window takes `WM_POWERBROADCAST`, so a wake from sleep retries a live stream that was playing. While a live session is stopped, the 250 ms poll probes the host the stream played from, one probe at a time every three seconds, and a connection that answers after a failed probe counts as the network returning. Either signal resolves the channel once, which asks Twitch for a fresh playback token, so a URL that expired during the drop is not reused. A retry never stacks on a resolve, a player start, or a load, and it replaces a pending ladder attempt instead of joining it. A failed wake retry does not go back on the ladder: it names the failure, or the expired login, and leaves Watch as the way back. A paused stream and a stream the viewer stopped are left alone. The default `--msg-level=all=warn,ffmpeg=info` holds that buffer to warnings plus ffmpeg's own lines; `SPECTATE_MPV_LOG=info` or `v` widens it for a diagnostic run.

mpv holds a kept-open file instead of unloading it, so it sends no `end-file` at the end of a live file. The app also observes mpv's `eof-reached` property. A true value during live playback takes the kept-frame path: one warn line names the attempt, the healthy local proxy playlist is reloaded in place, and otherwise the recovery ladder resolves the channel again. Five live ends without five seconds of healthy playback stop the retry, show "The stream did not start." and hide the video host, so a stream that never comes back cannot leave a frozen frame. A VOD ignores the property and keeps its own end path.

A live pause holds the proxy window. The poll keeps appending segments, so the playlist still grows at the live end, but the prune stops, so the segment under the playhead stays in it while the window would otherwise have slid past and reconnected the stream. The hold lasts one window, and the 250 ms poll releases it once the pause reaches it, even if the viewer is still paused, so the proxy prunes again. A pause that reaches the window resumes in one resolve at the live edge and says "Paused past the DVR window. Back at the live edge." in the status bar. A new stream, a dropped proxy, and a stop clear the pause bookkeeping, and a pause in the second pane leaves the primary's hold alone. A proxy retry during a break reloads the paused state, so a viewer who paused a direct stream stays paused. A live-end reload keeps the pause too, and a reload that finds the player playing releases the hold. The hold takes its length from the configured DVR window, not the mirrored proxy length. The sleep timer pauses without the hold, and its status line says the paused window can pass. A VOD pause is unchanged.

The proxy logs every non-200 response it sends, the playlist request count and response time once per second, the media sequence range it renders, an inner-lock wait over 50 ms with the path that waited, and a media request that waited for its first segments. None of those lines carry a URL or the path token: the response line names only the request class and the local segment or init id. The ad poller logs a deliberately cancelled request at debug, and only a real poll failure is a warning that counts toward the error budget. A splicer test drives a break rejoin, a clean continuation, and a clean upgrade, and asserts that the rendered media sequence never rewinds and that a sequence never names a different segment than the render before it.

An app run with `SPECTATE_HLS_PROXY=1` and the debug-only `SPECTATE_HLS_PROXY_CHECK=1` self check exercised the real path: playback started on a loopback proxy port, a quality switch closed that proxy and opened a new one on a different port, stopping playback closed it, and an injected proxy fault made the app restart the direct stream. The self check and the fault injection are compiled only in debug builds and are never set by an ordinary launch.

The 0.1.11 log ended a live session with mpv's `eof` while the proxy had been rendering a healthy playlist two seconds earlier, then said nothing for four seconds. Two gaps came out of it. mpv had no log lines to show because mpv sends `log-message` events only to a client that asks with `request_log_messages`, and Spectate never asked; the player now requests them at startup, the default `--msg-level` is `all=warn,ffmpeg=info`, and every message is folded onto one log line. The ring is filled through the same function the observer thread uses, and a test feeds it two synthetic messages and an `end-file` to prove they survive to the dump. The proxy poll loop keeps every network call on the fetch pool or the resolve thread, so a blocking call cannot freeze it, but it had no way to say it had stopped: it now logs an iteration over 100 ms, names the stage that overran 100 ms, logs a media playlist request as it arrives and its served time in the render line, closes each request second even when no later request arrives, and warns once when a second passes with no request. A watchdog thread warns when no poll iteration has completed in two seconds, records a fatal and stops the proxy at six, and logs when the loop returns. A poll that panics is caught, logged with its payload, recorded as a fatal and stopped; a playlist fetch still pending at eight seconds is a stall on the same path; and a poisoned playlist lock is recovered on read, with the fatal reason kept outside it so `status()` always reports it. The rendered playlist is always live, since nothing in the splicer writes `#EXT-X-ENDLIST`, so the end of file was mpv's own decision and its reason is still unproven. The video window visibility line now names whether the owner was minimized, the one path that hides the window with no end of file.

The gray video area after a live end of file was the host control, not mpv. The video window is a `STATIC` control created with `SS_BLACKRECT`, and mpv's output is a child window inside it; `end-file` unloads the file because keep-open defaults to no, mpv destroys its child, and the static control erases to the system button-face gray, which then sat on screen until the replacement session's first frame nearly three seconds later. The host is now subclassed and paints its own client area: a held frame when one exists, the app's near-black panel otherwise, so the static brush never runs. mpv starts with `--keep-open=yes --keep-open-pause=yes`, so it holds its last frame at `end-file` instead of unloading, and at that moment the app asks for a `screenshot-to-file` PNG, decodes it, and hands the pixels to the host, which stretches them across the wait before the next load. A load hides the host again until its first frame, because the new output window starts empty. A capture that fails or arrives late leaves the panel colour, which reads as intentional rather than as a default gray flash. Manual step for the next live run: at a live end of file the video area must never show the system gray. A reload of the same proxy playlist hides the host, so the app's background shows from the `mpv ended the file` line to the new file's first frame. A retry that waits for a resolve keeps the held picture up instead, and in that case `spectate.log` shows `holding the last frame through the reconnect` before `channel resolved`.

The live drops at 19:23 were local, not Twitch, and the stall was not the poll loop. The loop was alive when the media requests stopped: its own sweep logged `no media playlist request arrived since_ms=4000` at 19:23:09.408, and the two second watchdog never fired. What no longer worked was accepting connections. The accept loop ended on any accept error whose kind was not the idle or client-vanished kinds, so one unexpected error left the listener dead while the poll loop and the watchdog kept reporting normally, mpv's connections went unanswered, and libavformat failed about four and a half seconds later with a peer data error and treated the reload as fatal. No accept error ends the loop now. It logs `proxy accept failed` with the error and kind, pauses 20 ms and keeps serving; only the stop flag ends it. A connection whose request cannot be read logs `proxy request could not be read` instead of vanishing, and the watchdog names the last completed poll stage with `stage` and `stage_ms`, so a loop stuck inside a stage says which one. The poll loop itself never blocks: every fetch is a `try_recv` on the fetch pool, the first-segments wait is a timed condvar, and its sleep is bounded by the poll interval, so there was no await to bound. mpv now asks libavformat to retry a dropped connection with `--stream-lavf-o=reconnect=1,reconnect_streamed=1`. A live end of file reloads the same proxy playlist, keeping the 180 second window and the chat, up to twice in thirty seconds before the full resolve starts a new proxy; `reloading the same proxy playlist` names each attempt. Still unproven: which accept error fired at 19:23, because nothing logged it before this change.

### M5: experiments

Two spikes, no commitment:

- alhazen-gpui backend playing the same resolved URL, measured for CPU, A/V sync, and latency.
- Multi-stream grid with two mpv video windows and per-window volume. The two-pane split shipped in 0.1.19; a wider grid is still an experiment.

Exit: a written comparison. Adopt alhazen only if it is within 10% CPU of mpv at 1080p60 and holds sync for an hour.

## Distribution

Windows builds ship as a per-user Inno Setup installer, `Spectate-Setup-<version>.exe`, alongside the portable zip. The installer needs no administrator rights, installs under `%LOCALAPPDATA%\Programs\Spectate`, creates a Start menu shortcut with the install root as its working directory, and leaves settings in `%APPDATA%\Spectate` across upgrades and uninstalls. The portable zip carries an empty `portable.txt` beside the exe, and that marker keeps settings, the log, and history in `config` next to the executable instead of in the profile. It includes the pinned mpv build. `mpv_path` checks for `tools/mpv/mpv.exe` beside the executable before the working directory, so a shortcut cannot break playback. Settings move between machines through Export settings and Import settings in the settings sheet's Account section: the Windows save and open dialogs pick the file, an import is read through the same validation as launch so a hand-edited or older file cannot reach the store, the confirm step lists every field the file replaces, and the previous `settings.json` is copied to `settings.json.bak` before the new one is written. The same Account section ends with a Reset settings row: it asks for confirmation with Keep and Reset, writes the built-in defaults through the same save path, and keeps the saved window, login, last channel, watch history, saved VOD positions, favourites, and per-channel choices. `spectate --channel <login>`, `--window-size <width>x<height>` and `--stats` change one run only and never write settings (0.1.18).

Release builds check the latest public GitHub release on launch and show an update button in the top bar when a newer installer exists. Debug builds skip that check unless `SPECTATE_UPDATE_FEED` points at a test feed; the feed is the only way to exercise the update flow from a debug build. The button opens a dialog that names the new version and lists the release's changes, read from the release body; when the body is missing, the dialog says the notes are unavailable and the update still goes ahead. Cancel holds the focus when the dialog opens, Tab stays inside it, and Escape cancels. A download starts only after Continue. The installer is fetched over HTTPS, checked against the release asset's SHA-256 digest, or the published `.sha256` file when the digest is absent, and only then run. Playback stops before the installer starts so it can replace mpv, and the installer relaunches the app afterwards. The build is unsigned, so SmartScreen can still prompt on the installer. A release tag and `crates/app/Cargo.toml` must carry the same version; the packaging script fails when they differ. The 0.1.1 release is the first with the installer and updater; the 0.1.0 zip predates it, so those users need one manual installer run. Later builds update in place.

## Risks

**The private path can close.** Playback tokens come from an internal GQL query, and usher is not in the public API. Twitch can require `Client-Integrity` on that query, change the ad-free player type, or retire the endpoint. The extension already had to add an integrity token for other GQL calls; the playback query currently does not send one.

**Ad-free may require a viewer session.** Full-quality backup sessions worked anonymously in one live break, but ads are decided per session and can be channel-wide. The 360p `picture-by-picture` preview is tried as a last resort, but a break can include that list too; when it does, the remaining options are waiting or credentials.

**Encryption and DRM.** Live HLS is currently clear. If Twitch moves to Widevine or AES-128 keys, mpv can handle AES-128 but not Widevine. Native playback would be over.

**Terms of service.** The developer agreement expects the embeddable player and does not authorize a third-party client. This is a personal-use project; do not distribute it with credentials, and do not market ad skipping. That is a legal risk, not a technical one to hide.

**Window compositing.** GPUI cannot paint over the video window. Controls live outside the video and shrink it while visible. The video window is placed above its owner explicitly, because `SetWindowPos` with the owner as `hWndInsertAfter` puts it below and the opaque shell makes it look black. Fullscreen and the keyboard focus path are verified; DPI movement between monitors is not. The chat list uses a zero minimum height so a busy channel cannot push the video-info bar below the window. The development window anchors its client bottom to the monitor work area once at startup, because the title bar otherwise puts the last rows under the taskbar.

**7TV is another dependency.** The v3 user endpoint can return a null inline emote set and force a second request, per-user badge and paint lookups multiply on a large channel, and the API sits outside Twitch's uptime. Treat emote resolution as best-effort: cache sets, bound the image cache, and render plain text when a lookup fails.

**Fullscreen focus.** A separate video window can take keyboard focus from GPUI, which silently breaks shortcuts after a click on the video. `WS_EX_NOACTIVATE` and `WS_EX_TRANSPARENT` keep focus and clicks with GPUI; test this before the control layout depends on it.

**GPUI is pre-1.0.** The 0.2.2 crate was last updated 2026-10-30. APIs move. Pin the version and keep GPUI types out of the core crates.

**Token leakage.** Logs, crash reports, and the mpv command line can all expose a stream token. The current build sends the URL over the named pipe instead of argv, so it is not in the process list. The pipe is local and per-user. The M4 proxy is the stronger boundary: mpv gets a loopback master, media playlist, segments, and init sections, and the app never logs the per-run path token or an upstream address. The proxy fetches segments itself, so mpv does not even see the CDN host. The pasted viewer token is a full account session, not a scoped chat token. It is encrypted at rest with DPAPI, which ties the file to the Windows user and machine, and it is never logged. A DPAPI failure falls back to asking for the token again rather than writing it in the clear.

## Fallbacks

- If the playback token starts requiring integrity: wrap Twitch's embed in WebView2 and keep the native chrome. Worse, but alive.
- If only authenticated playback works: make token paste part of setup and document it.
- If ad-free disappears: ship without ad handling. The player still has value.
- If mpv embedding fails: use a separate mpv window with `--ontop` and no embedding, or move the alhazen spike forward.

## Open questions

1. Does `streamPlaybackAccessToken` ever return `failed integrity check` for anonymous callers? Test with 50 calls across a week.
2. Does the `picture-by-picture` playlist return segments without a viewer token? One anonymous run resolved it clean at 360p while the normal list carried ads. A later break also covered the preview list, so the fallback needs another live pass when only the full-quality lists are in the break.
3. Is `justinfan` anonymous chat still accepted? Yes, one live run received a tagged message and loaded both 7TV sets.
4. Can the web `authToken` authenticate IRC send, or does it need a separate chat token?
5. Does mpv reload a local playlist cleanly across `#EXT-X-DISCONTINUITY` with a changing media sequence? Yes locally: the `local_playback` pass played through a scripted break with no sampled stall, and the media and discontinuity sequences advanced with the window.
6. What is the real startup time from process launch to first frame with mpv? An early live run resolved at 0.86 seconds after process start, reached `file-loaded` about 0.76 seconds later, and logged the first 1920x1080 frame at 1.62 seconds. The M4 proxy probe reported its first decoded frame 1328 ms after a cold spawn at 8.0 Mbps; the probe runs headless, so rendering and sync are not part of that number.
7. How often does 7TV return a null inline emote set and force the split fetch? The split fetch is implemented but was not exercised by the live channel.
8. What do animated 7TV emotes cost in GPUI on a channel with heavy chat? Not measured after the shared-clock change. Chat is virtualized, caches fragments, shares one animation clock, caps decode work at 3 in flight and 128 waiting, and the image cache is capped at 400 decoded images and 96 MiB; long-session CPU and frame pacing still need a busy-channel pass.
9. Do 7TV badges and paints stay affordable with a per-user cache on a channel with thousands of chatters?
10. Does `Window::toggle_fullscreen()` on Windows give a borderless window, and does the video window follow a monitor move? The borderless display fill and video follow are verified on one monitor; moving between monitors is not.
11. Does the website `auth-token` always carry `user:read:follows`? Pairing requests the scope explicitly, so only the fallback path depends on this. The code handles a token without it.

## Backlog

Near:

- Mini player: always-on-top, video only.
- Global mute hotkey.
- Stream title in the taskbar.
- Copy stream URL and open in browser.

Later:

- Raid following.
- Per-channel audio compressor and EQ (the traumvogel fork has a 5-band EQ worth copying).
- Multi-stream grid with independent audio.
- Clip creation through GQL.
- Chat-only mode for background listening.
- Latency slider backed by mpv cache settings.

Probably not:

- A plugin system.
- Themes beyond dark and system.
- A tray app, a notification centre, or notifications while Spectate is focused. A followed channel that goes live while the app is out of sight raises a Windows toast with its game and viewers; clicking it brings Spectate forward and plays the channel, and one setting turns it off. The same event flashes the taskbar button, and a LIVE card stacks in the corner, up to three at a time, each waiting 8 seconds (0.1.18).

## Conventions

- `rustfmt`, `clippy -D warnings` in CI from M0.
- `thiserror` in library crates, `anyhow` at the app edge.
- No `unsafe` unless a platform API forces it. Reading the HWND from GPUI's window handle does not.
- Bundled mpv is pinned to an exact build; version drift between dev machines is a class of bug worth avoiding.
- Tokens never enter `tracing` fields, error strings, or the config file.
- Every network call has a timeout and one retry with jitter. Metadata and profile reads use an 8 second timeout; resolve, VOD resolve, ad polling, lists, and 7TV set loads carry a cancellation flag that is checked around their retries.
- Keep the ad logic pure: playlist text in, decisions out. It is the part most worth testing.
- Keep the emote resolver pure too: message text and cached sets in, fragments out. It is the second thing worth testing.

## CI coverage

`check` builds, lints, and tests the workspace, but no test paints the app. A `debug_assert` on the paint path can abort every debug run while CI stays green; a hover style set twice on one element did exactly that. The fixture job below plays real media through the app to cover that.

`crates/fixture` serves a live playlist and twelve short MPEG-TS segments on a free loopback port; the segments are committed, so the job needs no ffmpeg. A debug-only `SPECTATE_FIXTURE_URL` skips GQL and usher, builds the session from that URL, and exists only in a debug build. In fixture mode the proxy's clean session is the fixture's own `/clean.m3u8`, so an ad break needs no Twitch resolve either. A second debug override, `SPECTATE_FIXTURE_CHAT_URL`, points chat at a loopback WebSocket that speaks the Twitch frames, so the chat job needs no login.

In the CI workflow every job starts at once and none waits on another. The proxy job runs beside the paint jobs and does not gate them. A warm run of the six jobs before the proxy job was added took about 3 minutes 15 seconds; the last five green runs, two of which ran five jobs, ranged from 3:03 to 3:38. The installer and release workflows are separate: they run on a dispatch or a tag, not on every push.

One known flake: `smoke-end` failed once when a recovery load landed 0.2 seconds before the job saw the resume line, and the next load came at +30 seconds (run 48533278789). Playback had not returned within 30 seconds, so the job was right to fail. It passed on a rerun. A repeat means the app's resume boundary needs a look, not the assertion.

| Job | What it proves |
| --- | --- |
| `check` | The workspace formats, passes clippy with `-D warnings`, and passes its tests. |
| `clippy-release` | The same lints pass with release cfgs, which compile code the debug build drops. |
| `smoke` | The app builds, opens, plays the fixture, stays up for 15 seconds, and captures the window, the player bar, and two video frames five seconds apart that are not identical. |
| `smoke-end` | The fixture ends a real stream; the app logs the end, stays open, and starts playback again within 30 seconds of the fixture's resume. |
| `smoke-chat` | The fixture's loopback chat WebSocket serves five scripted rows; the app logs all five with their emote, mention, moderator and link parts, the newest rows land in the bottom band of the captured panel, and a composer line reaches the fixture. |
| `smoke-stall` | The playlist freezes for ten seconds with no ENDLIST; the app recovers or reports it, and the frame after the resume differs from the frozen frame. |
| `smoke-stall-long` | The freeze lasts 25 seconds; the stall watchdog logs `the player stopped reporting; recovering`, a reload follows the resume, and the picture differs. |
| `Proxy smoke / proxy` | The debug app plays a looping fixture through the loopback HLS proxy, then a normal fixture with an ad break and a clean session. The job checks the proxy counters, the break lines, one playback start, no ad segment fetch, and a pre-ad and post-ad segment. |
| `Proxy smoke / preview` | Every full-quality clean session is in a break, so the proxy plays the 360p preview and retries the upgrade. The job checks the preview label, the retry, the upgrade, one playback start, and no ad segment fetch. |
| `Proxy smoke / timeout` | The break never ends and no clean or preview session appears. The proxy gives up at its break deadline, the app logs the fallback and streams the direct ads, and it falls back once. |
| `Proxy smoke / seek` | The proxy holds a DVR window through the ad break and the job seeks back 10 seconds with mpv's IPC. The picture keeps fetching the playlist and the break still completes, with no restart. |
| `Installer / windows-x86_64` | The Windows installer packages from a stamped version and uploads the `.exe` and its SHA-256. |
| `Installer / smoke` | The previous release installs, the new build installs over it, and the exe, the bundled mpv, and the uninstall registry entry are read back. |
| `Release / windows-x86_64` | A tag builds, packages the installer and the portable zip, and publishes them. |

The fixture has nine modes, picked by `SPECTATE_FIXTURE_MODE`:

- `live` (default): a one-segment live window that advances every two seconds. `smoke` uses it.
- `end`: fifteen seconds of live, then the last segment with `#EXT-X-ENDLIST` for ten seconds, then a growing window with a discontinuity. ENDLIST makes mpv report a real end of stream; a playlist that only stops growing looks like a stall.
- `stall`: fifteen seconds of live, then the same window for ten seconds with no ENDLIST, then a growing window with a discontinuity.
- `stall-long`: the same as `stall`, but the freeze lasts 25 seconds, past the player's 10 second stall limit.
- `loop`: a window that never stops and lists each segment twice, so the proxy's segment cache serves the repeat.
- `adbreak`: a two-entry live window. Ten seconds of content, ten seconds of ad segments marked with `#EXT-X-CUE-OUT`, a hex title, and a discontinuity, then content from a media sequence further ahead. The last content segment and the first ad share the first ad playlist. A separate `/clean.m3u8` window carries the content the break replaced. The proxy smoke job uses it to check the splice.
- `preview`: a longer break. Content, twenty seconds of ads, then content. The full-quality clean session stays in a break for the first 18 seconds while `/preview.m3u8` is clean, so the proxy plays the 360p preview and upgrades when the full-quality session opens.
- `timeout`: content, then ads that never end. No clean or preview session exists, so the proxy's break deadline is the only exit.
- `offline`: fifteen seconds of live, then every playlist request answers 404 with the live usher's `[{"error":"Can not find channel"}]`. A channel that goes offline leaves the CDN answering 404 rather than ending the file, so this is the shape the app meets when a stream dies mid-watch. The app asks the fixture playlist what a real resolve would ask Twitch, and a 404 with that body ends the recovery ladder instead of retrying.

The fixture also serves a second, never ending stream at `/next/live.m3u8`, printed as `fixture next`, and `SPECTATE_FIXTURE_NEXT_LOGIN` names the login that plays it. With `SPECTATE_FAKE_FOLLOWED` a debug build stands a followed list in for the real one, so an auto-next run can move from the offline fixture stream onto that live one without an account. A real followed list cannot be made to end a stream on demand, which is why the fixture carries the move check.

The clock for `end`, `stall`, `stall-long`, `offline`, `adbreak`, `preview`, and `timeout` starts at the fixture's first playlist request, so the app's own start times the run.

The frame comparison takes two captures of the mpv surface, counts pixels in the middle half whose summed colour difference is over 30, and reports the count. A count of zero means a frozen picture: `smoke` fails on it, and the stall jobs use it as proof that the picture moved.

What CI still cannot catch:

- The real Twitch resolve: GQL, usher, tokens, and the rendition list. The fixture URL skips all of it.
- Chat, emotes, badges, and 7TV, which need a live socket and a real channel.
- The real Twitch clean-session resolve: GQL, usher, player types, and the rendition check. The fixture returns its own clean and preview URLs, so that network path does not run. A timestamp seek through a Twitch DVR window is also untested; the job uses a relative mpv seek. The debug self check (`SPECTATE_HLS_PROXY_CHECK=1`) exists but no job runs it.
- Release-only behaviour: the proxy default, release logging, and code behind `cfg(not(debug_assertions))`.
- A real GPU and a human eye: hardware decode, painting on a real adapter, high DPI across monitors, and how a frame looks. The runner uses a software adapter and can miss hardware layers.
- A long session. Every job runs under a minute of playback, so drift, memory growth, and reconnect over hours are uncovered.

A job against a real channel is possible, but it depends on Twitch and a live channel, so it does not replace the fixture.
