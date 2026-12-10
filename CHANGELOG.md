# Changelog

What changed in each Spectate build, newest first.

## 0.1.17 - 2026-12-10

### Window

- Spectate opens where you left it. The size, the position, and the maximized state come back on the next launch, on the monitor the window was mostly on.
- A maximized window returns to the size and place it had before it was maximized, because that rectangle is saved with the state.
- When the saved place no longer matches a monitor, for example after a monitor is unplugged or the layout changes, the window opens centred on the primary monitor at the default size.
- The window stays hidden until the app has painted its first frame, so a launch shows the splash at once instead of an empty window while the window is created and a maximized restore runs.
- A settings file written by an older build keeps its size and opens centred. The place is recorded only when the window moves or resizes, so a window that is never touched opens centred again.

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

- The Session token tab now says that a pasted token is the whole account session, names how to revoke it, and points to the pairing login as the safer choice. The app also asks once per token before it saves it.

### Keyboard

- The first time you pause with Space, the status line says what the key does: Space pauses and resumes playback. It says it once, with the sidebar open or closed.
- A channel start hands the keyboard to the player, so Space pauses instead of typing into the channel field. The transport keys stay out of the channel field and the chat composer.
- Tab now walks the channel field, the player bar controls, the quality list, the followed list, the channel search results, the follow menu, the 7TV hover card, and the settings dialogs. Enter and Space run the focused control, and the channel field no longer swallows Tab.
- One focus mark is used everywhere: an accent border with a 2px bar under the control, so the mark is a shape and not only a colour. The login sheet and a confirm dialog keep Tab inside their own stops while they are open.

### Text and messages

- Every painted text and mark pair meets its WCAG 2.2 contrast floor, in the shell, the chat, the settings sheet, and the panels.
- Status lines now say what happened and what to do next, in place of a bare error.

### Fixes

- A pasted Twitch link is reduced to the channel segment, so a share link with a path or a query no longer fails to resolve.
- Unexpected input from the proxy, the parsers, and the player now fails cleanly instead of panicking or stalling the app.

The window restore and the settings reset are covered by unit tests for the saved rectangles, the fallback, and the kept fields. Neither has been tried on a second monitor or on a real install.
