# Changelog

What changed in each Spectate build, newest first. The Unreleased section holds work on main that no build has yet.

## Unreleased

### Window

- Spectate opens where you left it. The size, the position, and the maximized state come back on the next launch, on the monitor the window was mostly on.
- A maximized window returns to the size and place it had before it was maximized, because that rectangle is saved with the state.
- When the saved place no longer matches a monitor, for example after a monitor is unplugged or the layout changes, the window opens centred on the primary monitor at the default size.
- The window stays hidden until the app has painted its first frame, so a launch shows the splash at once instead of an empty window while the window is created and a maximized restore runs.
- A settings file written by an older build keeps its size and opens centred. The place is recorded only when the window moves or resizes, so a window that is never touched opens centred again.

### Player

- The player area stays on the app's background while a stream loads, seeks, or reconnects, instead of showing an empty gray surface. The video window appears once mpv has a frame for it.

### Settings

- The Account section of the settings sheet ends with a Reset settings row. Its Reset button asks first, with Keep and Reset, then puts every setting back to the shipped default.
- A reset keeps what you built up: the login, the last channel, favourites, per-channel quality and volume, watch history, saved VOD positions, and the saved window. The row's line names the login, channels, history, and saved VOD positions.
- The new defaults use the same delayed save as every other setting: the file is written 500 ms after the last change. Audio only turns off, and the HLS proxy restarts live playback when its default differs from yours.

### Chat

- Your own messages carry the same stripe the chat uses for a highlighted row, so your lines stand out while you scroll.
- When another user names you with a whole word, your login is drawn in the accent colour. A longer word that starts with your name is left alone. Signed out, chat looks the same as before.

### Keyboard

- The first time you pause with Space, the status line says what the key does: Space pauses and resumes playback. It says it once, with the sidebar open or closed.
- Tab and Shift+Tab in the settings sheet visit the rows in the order they are painted. The Resume VODs switch and the Reset settings row are both in that order.

The window restore and the settings reset are covered by unit tests for the saved rectangles, the fallback, and the kept fields. Neither has been tried on a second monitor or on a real install.
