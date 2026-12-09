# Manual check, 2026-12-09

Build: `D:\Devs\Spectate-build\spectate-2026-12-09.exe`, from main at PR #48 (commit 1aebda2, 08:53 UTC). This exe has no Reset settings row, so steps 3 to 5 need a build from main after today's merges. No such exe is named here. Find each control by its row name, because a Tab count can differ between builds. No step covers PR #51, or the chat mention, window place, space hint, and reset copy changes from #53 to #58. The Reset settings row from #57 appears only as a Tab stop in steps 3 to 5.

## Login and saved state

A failure here loses the login or a saved value.

1. In Twitch, open Settings, Connections, and disconnect Spectate. Close and start the exe.
   See: the remembered channel still plays, because playback is anonymous. The followed sidebar says "Twitch session expired. Log in again." The chat composer is disabled. Account settings offer the remembered name and Switch account.
   A pasted session token has no refresh, so the line asks for a new token instead.
   Look closely: playback and anonymous chat keep working. The sidebar line and the disabled composer are the only signs.

2. Sign out. Open the login panel, choose the session token tab, and paste a copied Twitch `auth-token`.
   See: the warning box sits above the field, and a confirm titled "Use this session token?" comes before the save. Cancel it: nothing is saved. Accept it: you are signed in. Paste the same token later: no second confirm.

3. Signed in, click the avatar, keep Account selected, and press Tab until Switch account is focused.
   See: five Tabs from the Account entry reach it, because the four section entries and the close button come first. Keep pressing Tab: Log out, Export settings, Import settings, and Reset settings follow in that order, and one more Tab reaches the Account entry.
   Look closely: Switch account comes before Log out. The reverse order means the section paints out of step.

4. Click Log out. Open Settings from the avatar, keep Account, and press Tab until "Log in as <name>" is focused.
   See: "Log in as <name>" takes focus, then "Use another account", Export settings, Import settings, and Reset settings, in that order. One more Tab reaches the Account entry.

5. Click "Use another account". Open Settings again, keep Account, and press Tab until "Log in with Twitch" is focused.
   See: "Log in with Twitch" takes focus, then Export settings, Import settings, and Reset settings, in that order. One more Tab reaches the Account entry. There is no third identity stop.

6. Put a name Twitch does not have into `channel` in `%APPDATA%\Spectate\settings.json`. Start the exe.
   See: one line, "<name> no longer exists on Twitch.", and an empty channel field. Start it again: no line, because the name was cleared and saved.

## Playback keys and focus

7. Close the app. Set `"space_pause_hint_seen"` to false in `%APPDATA%\Spectate\settings.json`; a missing key loads as false. Start the exe, play a channel, and press Space twice.
   See: the first Space pauses and the status says "Space pauses and resumes playback." The second Space resumes and no hint returns. The settings file now holds true.
   Look closely: the hint is one status line, and the next status replaces it. Read it at once.

8. Click the channel field, type a live channel name, press Enter, then press Space without clicking the video.
   See: the video pauses. Starting a channel moves focus to the player, so no click is needed.

9. Click the channel field and type `abc d`, press Left, then type `m`.
   See: the field keeps the space, the d and the m, and the caret moves left. Playback does not pause, seek or mute.

10. Click the chat composer, type `hello there m`, press Left twice, then press Space.
    See: the composer keeps every character and the caret moves. Playback does not change, and Space types a space.

11. With a stream playing, click the player volume slider, press End, then Home.
    See: End shows 100 and clears mute. Home shows 0 and turns mute on. Then click the video and press End: the volume stays at 0.

## Sleep and network

12. Play a live channel. Sleep the machine for two minutes, then wake it.
    See: "Back from sleep. Reconnecting <channel>..." and playback returns within a few seconds. The clock moves past the point where the picture froze, and chat scrolls again.

13. Play a live channel, pause it, sleep for two minutes, then wake it.
    See: the same paused frame, no "Back from sleep" line, no sound, and the play button still shows paused. Press play: it goes live.
    Look closely: a retry that starts playing looks like a good resume, but it breaks the pause. Sound or a moving clock is the failure.

14. Play a live channel. Disable the network adapter for 30 seconds, then enable it.
    See: while it is off, the picture freezes and the status shows "Reconnecting..." then "Retrying in Ns." Chat says "Chat disconnected. Reconnecting now." When the adapter is back: "The network is back. Reconnecting..." and playback resumes within a few seconds.

## Launch, quality and chat

15. Set the remembered channel to one that is live now, close the app, wait until that channel goes offline, then start the exe.
    See: the field holds the name, the status says "<channel> is offline.", nothing plays, and nothing retries.

16. Disable the network, type a channel, and press Watch. Enable the network and press Watch again.
    See: "Could not start the stream. Press Watch to try again.", with no raw error text. The second press plays.

17. On channel A, pick 720p from the quality control. Switch to B, then back to A. Restart the app.
    See: B starts on Auto. A returns on 720p without touching the picker, and after the restart A opens on 720p.
    Check the quality label, not the picture. Auto often picks the same rendition.

18. Right-click a chat message, click Copy message, and paste. Open the menu again for Copy username. Then click a message, press Ctrl+C, and paste.
    See: "Name: text" first (a time prefix only with Timestamps on), then the login alone, then the message you clicked. The chat status says "Message copied" for about two seconds.

19. Type a query in the channel field, press Down twice, and press Enter. Type a new query, press Down to the last row, press Down once more, and press Escape.
    See: no row is marked while typing. Down marks the first row, then the second, and Enter opens it. The mark stops at the last row. Escape clears the mark and keeps the rows.

20. On a VOD, turn Chat replay on, then seek back 15 seconds.
    See: the replay refills from the new time within a second or two, and no later message stays in the list. The top message matches the new time.
