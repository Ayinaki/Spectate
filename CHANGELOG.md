# Changelog

What changed in each Spectate build, newest first.

## 0.1.52 - 2027-01-01

### Playback

- Returning from an ad break skips segments you already watched. When the buffer runs low, Spectate can adjust playback speed without seeking backwards.
- The DVR timeline follows the available seek range. Seeking a VOD in split view affects only the pane playing it.
- Turn on closed captions in Playback settings and adjust their size and position for both panes.

### Sidebar

- History groups repeated visits by channel and shows when you last watched and how long you watched in total. Removing a channel asks for confirmation and keeps your saved VOD positions.
- Followed channels refresh as streams start and end. Hovering a collapsed channel shows one preview.

### Window and controls

- The picture stays centred as panels slide. Channel buttons keep a single layout while chat opens or closes.
- In Fill mode, a stationary pointer no longer keeps waking the player controls.
- Settings scrolls smoothly and the player shows fewer duplicate quality and live indicators.

## 0.1.51 - 2026-12-20

### Window and controls

- Fill mode: moving the mouse brings the hidden player bar back, and the resize pointer shows only on the thin outer border, not over the video.
- Mini player: the Exit mini bar, V, and Esc leave mini mode, including when mini starts from fullscreen.

## 0.1.50 - 2026-12-19

### Playback

- The readout at the right of the player bar shows the real playback state with a coloured dot: Live, Connecting, Paused, Reconnecting, Offline or Stopped. While playing behind the edge, the gap sits beside it. It replaces the fixed LIVE word, and the matching chip in the top bar is gone.
- Live returns to the live edge in one press, however long playback was paused or rewound. The player only knows the stream up to the end of its buffer, so after a pause a jump used to land that far short and needed more presses. The jump now reloads the stream at the selected Live delay.
- Mini player: V or the player bar's Mini button shows only the video in an always-on-top window. V or Esc returns.
- An optional global mute hotkey, Ctrl+Alt+M, mutes or unmutes playback while Spectate is in the background. It is off by default and lives in the Playback settings.
- A reconnect notice shows over the live video while the stream reconnects, and the last frame stays on screen while the video reloads.

### Chat

- Clicks inside the emote picker reach the emote, the source rail or the search field instead of closing the picker.
- Emotes in the picker animate.
- The picker grows from six to ten rows of emotes when the chat column has room.
- The picker's source rail has new icons: a clock for Recent, a star for Favourites, the Twitch logo, a crown for sub emotes, and the short names 7TV, FFZ and BTTV, with a small globe under the global sets.

### Window and controls

- Each live notification card has its own border and shadow. Cards that arrived close together used to share one frame.
- The channel bar has Copy link and Open on Twitch buttons for the channel, or for the VOD while one plays.
- The window and taskbar title show the stream title.
- The channel search popup remembers recent searches and stays open when its field is clicked.

## 0.1.49 - 2026-12-15

### Sidebar

- Followed-channel rows show the channel name and game line again instead of a lone ellipsis. The expanded sidebar measured both labels at zero width; they now take the width left beside the avatar and viewer count. When a display name is missing, the row still uses the channel login.

## 0.1.48 - 2026-12-15

### Sidebar

- Followed-channel rows draw the channel name at full width from the followed list data, so the name appears straight away instead of an ellipsis. When a display name is missing, the row uses the channel login.

## 0.1.47 - 2026-12-15

### Playback

- Live delay now controls the same gap behind the live edge on a load and on a jump to live. Before, a click on Live landed one segment deeper than a load, so the readout still showed a delay after jumping. Small, Normal and Large now land about 2, 4 and 8 seconds behind the edge for both.
- The LIVE readout in the player bar keeps its word and its delay number on one line in a fixed-width slot, so the word sits next to the number and the buttons beside it stay in place while the number appears and clears.
- Live playback now holds one second off the buffered end. When the gap to the buffered end falls under half the live delay margin, with a one second minimum, playback seeks back to the margin so the next segment has room. VODs and ad breaks are left alone.
- A forward catch-up seek that reaches the buffered end now keeps playing after the live-end reload, unless you paused playback yourself.
- Adaptive quality steps one rendition down after six seconds without playhead progress on a frozen picture and records `stepped down to <label>: stalled picture` in Stats. The ten second recovery reconnect still runs if the step does not help.
- The live seek rail handle follows the pointer during a drag, while the press span stays fixed.
- Each stream failure now names its cause and offers the actions that fit it: transport, server status, rate limit, an empty playlist, a stream end during a break, a missing clean stream, a private or login-required channel, the age gate, a gone or stopped VOD, and a failed VOD start. Live reconnect that runs out shows a load failure line unless mpv reports an end of file, which keeps the stream ended line and Open VODs. Invalid videos and searches have their own messages.
- The local proxy retries a dropped, empty, or 5xx segment fetch once after 100 ms, and gives an init section the same one retry. An empty normal playlist counts as a failed poll instead of an ad break, and a part numbering reset or a path change at an overlapping sequence restarts the splice behind the discontinuity.

### Chat

- The emote picker is a popup over the chat column with a source rail for recent, channel 7TV, channel Twitch, sub emotes, and the global 7TV, FFZ, and BTTV sets. Typing searches all sources until a source is picked, then filters that source. A pick inserts at the caret and returns focus to the draft, and Escape or a click outside closes the popup.
- The picker has a search field at the top and a Favourites source. Alt+click toggles a favourite without inserting, plain click still inserts, favourites keep the order added and persist in settings, Escape clears the search before it closes, and a footer shows the favourite and close hints.
- Emote picker cells show a placeholder while an image loads and the name with a Retry action when it fails. The picker opens into its search field from the Emotes control, traps Tab between the search field and grid, keeps the selected cell and its name visible, inserts with Enter, and closes with Escape.
- Chat rows draw a quiet placeholder cell while an emote image loads, try once more before the name appears, and keep decoded emote images in the cache across channel clears, trims, and set refreshes.
- Failed chat emotes, picker cells, and avatars in the followed list, account footer, settings, channel bar, and person card show the shared Retry action with the image-failed line in its tooltip.
- Chat search forces the chat column on screen when it is hidden, walks a six-row result window with the arrows, jumps on Enter and closes, and lets go of the keyboard when another overlay opens.
- The empty chat composer names a subs-only or followers-only room before you type. Subs-only wins when both apply, then emote-only, then the plain prompt.

### Sidebar

- The sidebar has a search field above the followed list. It filters as you type, Enter opens the first match, Esc clears, and a rail Find button expands the sidebar and starts the search. Rail avatars show a tooltip with the channel name and viewer count.
- Offline channels sit under a collapsible Offline header with a count. Selected, hover, and focus states draw at both sidebar widths, and each row has a star pin button that reuses the saved favourites so the pinned order persists. The context menu and rail badge stay.

### Settings

- The settings sheet's scroll body is one flex child of the sheet again, and the scrollbar thumb reads the real scroll position. Each page scrolls only to the end of its content, and switching sections starts the new page at the top with a thumb sized to that page.
- The login card opens on the Pairing code tab every time, with Session Token as the second tab. A refused, expired or missing session no longer sends the card straight to the token field.
- Spectate ships with the public client id of its own Twitch app, so a new user gets a pairing code without registering an app. A saved id in settings still wins, and Change on the pairing card sets a different app id.
- Settings has a Profiles page. Watch time is recorded per local day and per streamer in `settings.json`, counted only when mpv's playhead advanced while not paused, capped at 366 days and 200 channels. Watch tracking is on by default; off records nothing new, including sidebar history. Clear watch stats asks first and keeps watch history and saved VOD positions. The page shows a 16-week activity grid with a day tooltip, sorted streamer totals with Show all, the tracking switch, Clear watch stats, and Show the tour again.
- The first start on a fresh profile shows a four-step tour: channel, playback, chat and emotes, and settings. Every step has Skip, with Back, Next or Finish, and Enter, Right, Space, Left, and Escape work the keys. Skip and Finish remember the tour is done, and an existing profile never sees it.
- Import keeps the local watch history, watch stats, and tour state.

### Window and controls

- The top bar shows the current location (Home, Live, VOD, VODs, History, Settings and section) and a connection chip from real state: Live, Connecting, Paused, Reconnecting, VOD, Offline, Stopped. The update pill and account slot keep fixed widths and one control order, and padding tightens below 1000 px so the context strip stays visible.
- Empty states use one plain line and one action for nothing followed, no saved channel, offline channel, stream ended, chat not connected, no VODs, and a failed image. VOD thumbnails and hover previews offer Retry, and a live end retry reports stream ended with Open VODs.
- Ctrl+L focuses the channel search and selects its text. Up and Down move through the followed list, Enter opens the highlighted row or folds the Offline section, Space folds the header too, and Esc returns focus to the player. Tab reaches shell controls with a focus ring, and Enter or Space acts on them.
- Player and chat faults share one notice panel at the top of the video area with a short cause line and up to two actions, Retry plus Open on Twitch or Open VODs where they fit. Its actions are Tab stops, the panel clears the player controls at 640x480, and the old channel-bar failure row, player failure row, and composer chat line are gone.
- The second pane hides its video host until its first frame arrives and hides it again on a new load.

### Under the hood

- The chat list moves once per live poll drain and once per VOD replay drain instead of once per row. On 10,000 lines the live stream went from 88.6 to 50.4 ms pinned and from 98.7 to 49.4 ms reading, and the replay stream went from 59.3 to 33.2 ms pinned and from 66.2 to 30.9 ms reading. List trim and append work dropped from 3.0 and 4.0 microseconds per line to 0.02 and 0.05 at the 200 and 2,000 row caps.
- A proxy fault-injection test suite drives a fake upstream and the real proxy over HTTP for a dropped, empty, or truncated segment, a 502 once, a hang, a missing next part, and a part numbering change.
- The installer smoke runs the installed `spectate.exe --version` and compares its first word with the workflow input instead of trusting the uninstall key's DisplayVersion.
- `docs/PERFORMANCE.md` holds the measured numbers with their commands and dates, and `tools/perf/chat-browser.mjs` measures 10,000 IRC lines as a plain list in headless Chromium.

## 0.1.46 - 2026-12-15

### Sidebar

- A sidebar avatar stays loaded once its image arrives. Loaded avatars are held in the image cache, a failed avatar retries on a growing wait and then every 30 seconds, and a row whose avatar is missing asks for it again when it paints, so the row no longer falls back to a letter for the rest of the session.

### Chat

- Emote picker cells keep their images. The picker asks for and holds only the cells on screen plus one row beyond, and a visible cell moves ahead of the images waiting to load, so cells scrolled out of view no longer push a shown image out of the cache. The 512 cell grid budget is shared across the sections, so a large channel's 7TV set still leaves room for Twitch channel and sub emotes, and a cell whose image fails shows its name instead of a placeholder.
- The composer has a smiley icon inside the left edge of the field, and Send sits beside the field with no overlap. The draft wraps and grows to four lines, then scrolls inside the field. Enter, Escape, the 500 character cap, the colon-based picker, and the emote row are unchanged.

## 0.1.45 - 2026-12-14

This is the first build since 0.1.27. No build shipped under 0.1.28 to 0.1.44, so their changes are in this section.

### Updates

- The update dialog now fits a short window. The notes scroll inside the card, so the title and the answer row stay on screen and Continue can be pressed with the window only 480 pixels tall. Before, a long set of notes pushed the answer row past the window's bottom edge, where it could not be seen or clicked.
- The first start on a new build shows a What's new panel with the newest changelog section and the older ones under it, scrolled in one card. It reads the changelog compiled into the exe, so it needs no network and no extra file. Escape, Enter, or Close puts it away, the version is then remembered, and it does not return until the next build. The card sits in the chat column and opens that column when it is closed, so the picture and playback are never covered.
- The update dialog now shows the sections of the shipped changelog between the running build and the one on offer, not the release body fetched over the network, so it says what the download will bring and needs no network read for the notes. Continue to update starts the download as before, Cancel and Escape close it and change nothing, and an offered build with no section of its own says so. The start-up card and this dialog share one renderer for the notes.

### Playback

- A click on Live, and a forward step that passes the edge, now settle one segment deeper than the Live delay, the same runway a stream load starts with, so a segment that arrives late has room instead of stopping the picture.
- The LIVE readout at the end of the player bar keeps its width as the delay number appears and clears, so the Sleep, fullscreen and fill buttons beside it stay where they are.
- A wait on the demuxer end now leaves one line in `spectate.log` with how long it lasted and how far behind live the playhead was, so a stall seen in a session is a record and needs no probe run.

### Chat

- Emote images warm when a channel opens, for the global 7TV, FFZ and BTTV sets as well as the channel's own, so an emote from a global set usually draws its image on the first sight instead of its name. They warm in the order the viewer uses them: the images already on disk first, then the channel's own set, then the global set. A busy channel's set holds about a thousand names, so a name-order budget spent itself on emotes nobody typed.
- A burst of chat that outruns the wall now drops the oldest queued rows instead of the newest, so a slow frame does not cost the messages that just arrived. The queue stays at 512 events, a control event is never dropped, and the log gets one warn line for a drop episode instead of one per frame that still finds the queue full.
- Stats has a Chat row that counts the older rows a scrollback trim dropped, so a long read shows what the 2,000 row cap takes. Measured at 10,000 and 50,000 messages: 3.61 MB retained, about 1.9 KB per row.

### Under the hood

- CI has a smoke job that draws the update dialog at 1280x720 and at 640x480 and the What's new card at 640x480, then fails when the notes are missing, the answer row is missing, Escape no longer closes the dialog, the lower-right band is blank, or anything reaches the download path. It now presses Continue for real: it waits until the dialog is drawn over the start-up splash, presses the rect the dialog logged at the size the dialog drew it, and fails unless the dialog settles on Start and nothing downloads. The 640x480 picture of the card is taken after the card scrolls to its end, so the oldest section sits in the picture the job keeps.
- A debug run can open the update dialog at launch on a made-up offer one version up (`SPECTATE_UPDATE_PROMPT=1`), log where the What's new card opens and where it ends (`SPECTATE_NOTES_PROBE=1`), log the rect of the Continue button once per open, or retire the player as if it had failed to start (`SPECTATE_FORCE_PLAYER_STOP=1`). A release build ignores all of them, and the offer cannot download.
- `cargo run --release --bin stall-probe -- <channel>` measures the live edge through the real proxy: segment length, how often a segment is published, the gap to the playable end, the buffer it holds, every wait over 300 ms with its place in the run, and one verdict line. It runs with no picture and no sound, so it measures the demuxer and not the window.
- `crates/chat/tests/mailbox_burst.rs` drives the real connection, worker and parser over a local websocket, so a burst that overflows the queue is covered without a window or an account. It prints the audit line three ways: one write call, the formatter the log writer uses, and an 8 KiB buffer.
- The audit in [docs/AUDIT_CHAT_RATE_2026-12-14.md](docs/AUDIT_CHAT_RATE_2026-12-14.md) records the app run behind these numbers: 2200 rows in one frame, 1692 dropped, 508 kept in order.

## 0.1.27 - 2026-12-14

### Playback

- A live load now starts one segment deeper than the Live delay margin, so the picture no longer stops at the edge while the next part of the stream arrives. Small keeps about 2 seconds of runway, Normal about 4 and Large about 8, and the measured delay and the jump to live are unchanged. Measured on a live channel: a load on the margin alone held 0 seconds of buffer and stopped for about 2 seconds, and one segment deeper held 1.1 to 2.6 seconds and did not stop.
- The Live control keeps its width while its delay number changes. The seconds sit in a reserved slot, so the buttons and the volume slider beside it stay where they are.
- A press on Live stops the Live delay before the newest segment: 2 seconds on Small, 4 on Normal, and 8 on Large. A player that reports no seek range stepped the whole gap and landed on the newest segment.
- The live seek rail measures from the live edge over the DVR window, so a new segment no longer moves the handle. A press holds its place until the release, and no seek happens while the pointer is down.

### Chat

- The emote picker is a wrapping grid instead of one scrolling row. It lists the emotes picked most recently first, then the channel's 7TV, FFZ and BTTV emotes, then the channel's own Twitch emotes, then your own emotes and the ones from your subs. Arrow keys move, Enter picks, Escape closes, and the hovered or selected name shows under the grid.
- Picker images arrive sooner. The picker's first page starts loading when a channel opens, so a warm cache has the grid ready before the picker opens. Twitch emote images stay on disk between sessions, a failed image retries four times with growing waits, and a grid cell shows its name only after its image has failed.
- An empty sub emote section now explains itself instead of staying blank. A token saved before the emote scope gets one line and a Sign in again action, a failed read gets one line and Retry, and a channel with no sub emotes stays quiet.
- A failed chat connect and a dropped connection now read in full above the composer for 12 seconds, like a refused send. They used to stay in the header's short label, where they were cut to a fragment.
- Tab lands on the chat composer itself instead of an unpainted handle, and the Emotes control is a Tab stop that opens the picker with Enter or Space.
- With the emote picker open, Tab enters the grid on its first cell. The arrows walk the cells, Enter picks, Shift+Tab returns to the draft, and Escape closes the row and puts the keyboard back where it came from.
- Chat rows keep their identity from the message store, so a trim, an edit or a delete above cannot move focus or the selection to a different message.
- With the picker open on an empty grid, Enter runs the notice action, Sign in again or Retry, instead of sending the draft.
- The selected picker cell draws a 2px bottom bar as well as its accent border, so the selection does not rest on colour alone, and the chat search close control says Close instead of x.
- The outline on a secondary button now clears 3:1 against the selected fill it can sit on.

## 0.1.22 - 2026-12-13

### Playback and windows

- A restored stream now waits for the splash to clear before the first picture shows. It used to draw its first frames over the splash while the saved channel resolved.
- The Update control now opens a dialog with the new version's changes, Continue to update, and Cancel. Cancel holds the keyboard, Tab stays inside the dialog, Escape cancels, and nothing downloads until Continue.

## 0.1.20 - 2026-12-13

### Playback and windows

- A Live press while paused reloads the stream at the Live delay setting, instead of landing at the paused cache point.
- A click on the top bar brings the window in front of a window that covers it.
- The Resume VOD question takes the video away while it is up, so it can be seen and clicked.

## 0.1.19 - 2026-12-11

### Playback and ads

- Settings, Playback has a Live delay choice: Small starts on the newest segment with a 2 second jump margin, Normal starts two segments in with 4 seconds and is the default, and Large starts four segments in with 8 seconds. An old settings file loads as Normal.
- A live pause holds the proxy window, so the paused segment stays in the playlist and playback does not reconnect on its own. The hold lasts one DVR window, so a Short 60 second window holds for 60 seconds, and a resume past it goes back to the live edge and says so. The pause survives a live-end reload and an ad-break retry.
- A quality switch on live keeps the rewind offset. The new player seeks back to the same point behind the edge, or to its oldest point with a status line when the window is too short.
- The Live control and the rail follow the seek range mpv reports. The back and forward steps move 10 seconds inside that range, a rail click or drag seeks on live, and the control shows the measured gap to the edge, for example `Live 12s`.
- The Live control keeps one width as the delay number changes, so the controls beside it no longer shift under the pointer.
- A failed playback shows its cause and its action, Retry included, on the bottom edge of the video in fullscreen and windowed fill.
- A proxy that cannot start shows `DVR failed` instead of `DVR off`. Stats names the cause and the direct fallback, and the next ad break starts the proxy again, up to three failed starts in a session.
- A hand-picked quality stays through a player restart on the same stream, so a recovery, a proxy fallback, or a quality switch does not drop the pin.
- The channel bar's title, game, and viewer count refresh on the minute tick for the primary and the split pane. The refresh stops after five minutes out of focus and catches up on the next focused tick.
- The Stats panel draws in the chat column, in the archive column when that replaces chat, or as a card over the video when neither has room. The card has its own Stats toggle and closes with Escape.

### Sidebar

- A follow hover card stays open across the minute refresh while the channel is still followed with the same details. The poll stops while the window is in the background or the sidebar is hidden.

### Chat

- A chat error reads in full above the composer: a refused send, a Twitch refusal, or a dropped send shows its whole text on two lines for 12 seconds, then the chat rows get the space back. Connected, Connecting, and Chat offline stay in the header's short label. (A failed connect and a dropped connection stayed in that label until 0.1.27.)
- Subs, resubs, gifts, and announcements show as system rows, with the notice text and login.
- Typing a colon in the composer, or pressing Emotes, opens one scrolling row of matching channel and global emotes with image and name. Enter picks the first, a click picks any, Escape closes the row, and a pick replaces the typed fragment with the emote name.
- A reply carries one dim line above it with the parent's name and the parent's text cut to 80 characters.
- Chat keeps 2000 rows while it is scrolled up or a live stream is paused, then trims back to 200 at the bottom. Chat search reads the rows that are held.
- A VOD replay row shows its own clock, the replay ends with one `End of replay chat.` row, and a page that fails after its retries adds one row with the minutes it skipped.
- A VOD seek keeps the replay rows the playhead has already passed and the viewer's own message. It drops the rows past the new position and leaves the end and gap rows behind with the seek.
- The composer sends in an emote-only room and lets Twitch's notice answer.
- A refused message gives its send slot back and clears the slow-mode hold, so a Twitch refusal does not cost one of the 20 sends in 30 seconds.
- The channel emote set starts loading its first 64 images when it arrives and keeps them on disk in `%APPDATA%\Spectate\emote-cache` under a 256 MiB cap. A failed download retries once at once.

### Window and controls

- Open split says so in the status line when no other followed channel is live. A second-pane switch no longer replaces the saved primary channel, the toast stack hides while Settings or the switcher is open, pane 2 keeps its own rendition on a proxy fallback, and the transport keys and volume follow the focused pane.
- When the primary stops, the second pane pauses too, and it resumes when the primary shows its first picture after a channel switch. A pause the viewer set stays put.
- Auto-next fills only an idle primary pane and never replaces a channel the viewer picked, including a pick made just before the stream ended.
- A DVR window or local proxy change restarts the primary and reloads a playing second pane.
- A drag that starts on the seek track or another control no longer writes the player volume when it crosses the volume track.

### Settings

- The import confirm compares every stored setting, including ones added later, and splits the result into settings that apply now and ones that wait for the next stream.
- When the 200 saved VOD positions are full, the one watched longest ago goes and the playing video keeps its position.

### Under the hood

- The proxy playlist carries a program date time before the first segment of the window and after a splice, which gives mpv a live seek range.
- The adaptive quality window starts fresh on every rendition load.

## 0.1.18 - 2026-12-10

### Playback and ads

- Settings, Playback has a DVR window choice: Short 60 seconds, Normal 180 (the default), or Long 300. Changing it restarts live playback.
- The DVR segment cache now follows the window. Live 1080p60 serves two second segments of about 1.84 MiB, so the old shared 64 MiB cache and the first 24, 64, and 96 MiB plan could not hold their windows. Short now gets 64 MiB and 36 entries, Normal 192 MiB and 108, and Long 320 MiB and 180. In five minute runs Short peaked at 62.6 MiB of cache and 203 MiB of app working set, Normal at 191 MiB and 313 MiB, and Long at 270 MiB and 396 MiB; seeks reached 57.7, 179.6, and 299.6 seconds back, and Long had no evictions or fetch failures.
- The player bar's Live control shows how far playback sits behind the live edge, for example `Live 12s`. When it is behind, a click seeks to the edge in place; at the edge it is a muted label.
- A live stream that ends on its own reconnects without pressing Watch. It reloads the same proxy playlist first, then asks Twitch for a fresh playback token, and shows a failure line when its retry allowance runs out.
- Returning from an ad break through the ad-free proxy lands on the newest normal segment when the normal stream is more than two seconds ahead, so the break is not replayed.
- The Stats panel shows one proxy block per pane, headed by the pane and its port: Edge, Entries, Cache in MB, Fetches, Evictions, and Ads dropped. A split therefore says which numbers belong to which pane, and Ads dropped says how many ad segments that pane's proxy kept from the player.
- The proxy logs how many ad segments it dropped from the normal window and how large that window was when a break was detected, and the adbreak fixture logs every request it serves, so a run can show that a hidden break was counted and that no ad body was fetched.

### Sidebar

- A folded History list above the followed channels shows each channel watched for 30 seconds or more, with how long ago and how long it played. A row click watches it again, Clear asks first, Settings, Playback has a Record watch history switch, and the newest 200 entries are kept in `settings.json` across restarts.
- The History list scrolls through every kept entry, its filter box matches channel names ignoring case and keeps the scroll position when it clears, and the small x on a row removes that one entry and saves the rest.

### Chat

- A raid shows in chat as a highlighted row with the raider's name, the viewer count when Twitch sends one, and an `Open channel` control.
- `http` and `https` links in chat open in the browser.
- The last 200 messages of the 10 most recent channels come back when a channel is reopened. The history is in memory only and goes away at quit.
- Clicking a name in a chat row opens a person card with the avatar, display name, the row's badges, and whether the viewer is the broadcaster or a moderator. Open channel, Copy name, Reply, and Hide @login sit in the card; Hide uses the chat login filter, and Escape or a click outside closes the card.

### Window and controls

- The player bar has a Sleep control that cycles Off, 15, 30, 60, and 90 minutes. When it reaches zero, playback pauses and the stream stays connected. [The paused DVR window can pass.] A running timer also shows an Off button.
- Settings, Playback has a Notifications switch that flashes the taskbar when a followed channel goes live while the window is in the background. It is on by default and takes no focus or sound.
- A followed channel that goes live shows a LIVE card in the corner with its name and a close button. Up to three stack, each waits 8 seconds, the deadline pauses while the pointer rests on a card, and a click watches the channel.
- F1 opens a shortcuts panel grouped by where each key works. Esc or F1 closes it, and the video steps aside while it is open.
- Settings, Diagnostics has a Copy diagnostics button. It copies the build, Windows, CPU, GPU, memory, mpv, playback facts, and the last 20 log lines, with held tokens, the client id, and `oauth:` values replaced by `[redacted]`. The copy notice says the text is safe to paste.
- `spectate --channel <login>`, `--window-size <width>x<height>`, and `--stats` change one run only and never write settings.
- A stream that fails to open now shows one line that names the cause and, where it helps, one action: Retry, Open in browser, Use the direct path, or Sign in again.

### Keyboard

- Every control in the login card is a Tab stop with the shared focus ring: the method tab group, Log in, Open twitch.tv, Paste, Change client id, Cancel, and Close. Left and Right change the method, Tab moves to the next control, and Enter runs the tab's main action.
- `[` and `]` move to the previous and next followed channel that is live, in sidebar order, and wrap at the ends.
- Tab reaches the titlebar actions, the sidebar account, log in and Settings, the chat composer and Send, and the volume track. Escape returns from a player bar control to the channel field.
- A slider no longer keeps its focus ring when a drag ends off the track.

### Reliability

- A dead ad-free proxy switches to the direct stream once. A retry that was already queued is cleared, so a second attempt does not replace that playback.
- A segment URL that Twitch rejects with 401 or 403 makes the proxy re-read the media playlist once and retry the segment by path, at most once every 30 seconds.
- The window size saved at close comes from the outer frame, so the next launch matches the size the window had.
- The video window steps aside while the shortcuts panel is open, and a load that finishes behind it stays hidden.

### Under the hood

- The app now requires Rust 1.89.
- CI has a smoke job that plays a generated HLS stream in the app, then fails on a panic, an early exit, or a timeout.
- Segment bodies are cached behind the proxy, with a fixed entry and byte cap, so a short seek back is served locally.
- The proxy writes one info line a minute with fetch counts, cache hit rate, median and p95 fetch time, and the longest wait.
- A panic writes one `spectate.log` line with the message, file and line, thread and version, then a capped backtrace, before the default panic handler runs.

Still unverified in a running window: a pairing login, the login card keyboard, Copy diagnostics, F1 over a live stream, and a panic in a release build.

## 0.1.17 - 2026-12-10

### Window

- Spectate opens where you left it. The size, the position, and the maximized state come back on the next launch, on the monitor the window was mostly on.
- A maximized window returns to the size and place it had before it was maximized, because that rectangle is saved with the state.
- When the saved place no longer matches a monitor, for example after a monitor is unplugged or the layout changes, the window opens centred on the primary monitor at its saved size, or at the default size when that size does not fit.
- The window stays hidden until the app has painted its first frame, so a launch shows the splash at once instead of an empty window while the window is created and a maximized restore runs.
- A settings file written by an older build keeps its size and opens centred. The place is recorded when the window moves or resizes and once more at close, so a window that is never touched opens centred again.

### Player

- The player area stays on the app's background while a stream loads or reconnects, instead of showing an empty gray surface. The video window appears once mpv has a frame for it.
- A sleep or a dropped network connection now recovers on its own. The app notices the resume and probes the stream host every three seconds, then resolves the channel once with a fresh playback token, so a URL that expired during the drop is not reused. A stream you paused or stopped is left alone.
- A stalled player that is holding its last frame still retries the wake once, instead of reading its own pause as your choice.
- A playback restart no longer puts the video window over the open login panel.

### Playback

- Spectate remembers the quality you last picked on each channel and starts there next time. A switch to Auto, or the Remember channel quality setting turned off, keeps the channel on Auto.
- The local proxy keeps the media playlist served while segment fetches are slow. Eight slow fetches used to take every connection slot and leave mpv waiting for the list it reloads every couple of seconds.

### VODs

- Reopening a VOD with a saved position asks whether to continue or start over. The first ten seconds count as the start and the last thirty as finished. Resume VODs in the settings sheet can turn the question off and always start from the beginning.

### Chat

- Your own messages carry the same stripe the chat uses for a highlighted row, so your lines stand out while you scroll.
- When another user names you with a whole word, your login is drawn in the accent colour. A longer word that starts with your name is left alone. Signed out, chat looks the same as before.
- A right-click on a chat message copies the message or the username.

### Settings

- The Account section of the settings sheet ends with a Reset settings row. Its Reset button asks first, with Keep and Reset, then puts every setting back to the shipped default.
- A reset keeps what you built up: the login, the last channel, favourites, per-channel quality and volume, watch history, saved VOD positions, and the saved window. The row's line names the login, channels, history, and saved VOD positions.
- The new defaults use the same delayed save as every other setting: the file is written 500 ms after the last change. Audio only turns off, and the local proxy restarts live playback when its default differs from yours.
- Tabbing through the sheet visits the rows in the order they are painted, in every section. The Resume VODs switch and the Reset settings row are both in that order.
- Home and End jump the focused volume slider to silence and to full volume.
- Per-channel quality and volume are capped at 200 channels, and the settings file no longer grows for the life of the install. The channel you are watching is never the one dropped.

### Account

- The Session token tab says the token is the whole signed-in session, not a Spectate login: anyone who holds it can act as the account, it can be ended from any device, and the followed list usually stops working. The pairing code is named as the safer choice in the login panel, the confirmation, and Account settings, the confirmation's safe answer is the highlighted one, and the token field and the Client ID field name their paste target. A prefixed or overlong token pasted into the Client ID field is rejected instead of saved.

### Keyboard

- The first time you pause with Space, the status line says what the key does: Space pauses and resumes playback. It says it once, with the sidebar open or closed.
- A channel start hands the keyboard to the player, so Space pauses instead of typing into the channel field. The transport keys stay out of the channel field and the chat composer.
- Tab now walks the channel field, the player bar controls, the quality list, the followed list, and the settings dialogs. [The channel search and the follow menu step with the arrow keys, and the 7TV hover card is pointer only.] Enter and Space run the focused control, and the channel field no longer swallows Tab.
- One focus mark is used everywhere: an accent border with a 2px bar under the control, so the mark is a shape and not only a colour. The login sheet and a confirm dialog keep Tab inside their own stops while they are open.

### Text and messages

- Every painted text and mark pair meets its WCAG 2.2 contrast floor, in the shell, the chat, the settings sheet, and the panels.
- Status lines now say what happened and what to do next, in place of a bare error.

### Fixes

- A pasted Twitch link is reduced to the channel segment, so a share link with a path or a query no longer fails to resolve.
- Unexpected input from the proxy, the parsers, and the player now fails cleanly instead of panicking or stalling the app.

The window restore and the settings reset are covered by unit tests for the saved rectangles, the fallback, and the kept fields. Neither has been tried on a second monitor or on a real install.
