# A Windows provider: what to offer, the order to build, and the proof

Read from `origin/main` at `ed94617`, 14 December 2026. Line numbers refer to that commit. Step 0
is built; steps 1 to 7 are not built or run. The finding and the cost comparison are in
[fixes-2026-12-14.md](fixes-2026-12-14.md) and [gpui-path.md](gpui-path.md); this page is the
target a builder can work to.

## What exists now

- The shell is one window (`crates/app/src/ui.rs:500`). Its procedure is `guard_window_proc`
  (`win32.rs:340`). It handles paint, size, move, DPI, style, timer and power messages. It has no
  `WM_GETOBJECT` case.
- Each pane's video is a second top-level window, class `SpectateVideoHost` (`win32.rs:761`),
  title `Spectate video`, owned by the shell. It uses the host class registered by
  `ensure_video_host_class` and created by `create_video_window`; the host paints itself and
  subclassed `video_window_proc` forwards messages.
- So Windows sees two or more windows with no provider. Each gets the default window provider: one
  node, no name, no children. That is the whole of what a reader gets.
- The shell paints its controls as `div()`s. There is no child window and no role, name or
  rectangle anywhere. The paint cannot be asked for a tree; the tree has to be published.

Seven windows exist: the shell, the channel search list, the follow menu, the chat copy menu, the
follow hover card, the emote hover card, and the scrub preview (`cx.open_window`, `ui.rs:500`,
`6452`, `10336`, `10439`, `11310`, `11654`, `12413`). Each is its own window, so each needs its own
provider, or it enters the reader's window list as an unnamed pane.

mpv draws into a child window it owns inside the video host. That window belongs to mpv, has no
provider, and this repo cannot give it one. Treat it as an unknown until step 6 measures it.

## What Windows must be offered

| Object | Window or painted | What the tree must say |
| --- | --- | --- |
| Shell | window | a window named from the title, `{channel} - {stream title} - Spectate`, or `{channel} - Spectate` with no stream title, and `Spectate` with no channel (`window_title`, `ui.rs`) |
| Channel field | painted | an edit field named by its placeholder, Channel name or URL (`ui.rs:23121`), with the typed text as its value and a text pattern |
| Top-bar actions | painted | one button per painted action: Watch, History, Update, Account, Log in, Settings, and the sidebar toggle |
| Sidebar channel list | painted | a list named Followed channels; one item per row, `{login}, live, {game}` or `{login}, offline`; the channel that plays is the selected item; a favourite is a state, not part of the name. Rows already key on `followed-{id}` (`ui.rs:28952`) |
| Player bar | painted | a group named Player; one button per control; Pause, Mute, Fill and Chat report on or off; Seek and Volume are sliders; the Live button carries its number, `Live, 12 seconds behind` |
| Chat | painted | a list named Chat; one item per painted row, `{author}: {text}`; the item key is the message id, not the paint position |
| Composer | painted | a group named Message; an edit field with the draft; a button named Emotes; a button named Send, disabled while the slow-mode hold runs |
| Status line | painted | text with a live setting, so a failure is read without moving focus |
| Video host | window, one per pane | one image named Video, no children |

The player bar's controls come from `player_bar_keys::controls` (`crates/app/src/ui/player_bar_keys.rs`):
14 possible, 8 on a live stream whose DVR window can seek back. A tree that offers a fixed 14 would
announce controls that are not painted. The bar hides controls as the pane narrows, so the tree has
to ask the same question the paint asks.

The chat list is virtual (`list()`, `ui.rs:24617`): only the rows in the viewport and its overdraw
exist. The tree must offer exactly those.

## Windows versus painted children

- The shell's nodes are virtual. They are not child windows, and a UIA fragment cannot contain
  another top-level window. So the video host can never be a node in the shell's tree, however the
  tree is written.
- The video host needs its own root on its own window. A split view has two of them.
- Each popup needs its own root. The channel search list, the follow menu, the chat copy menu, the
  hover cards and the scrub preview are separate windows, not painted layers in the shell.

## The order to build

Each step is additive and leaves a shippable app. A bad object is then found with one group
exposed, not with the whole interface on.

0. **Built. The description, no COM.** `a11y::tree` in `crates/app/src/a11y.rs`, built by
   `SpectateApp::a11y_description` inside `render` (`ui.rs`) from the same state and visibility
   rules the paint uses, into a versioned `a11y::Snapshot` published once per frame. Unit tests
   hold the node ids, roles, names and values, the version rule, and that every focus stop has
   exactly one node. This is the only part with a unit test, and it carries no risk.
1. **The root only.** The adapter next to the hwnd lookup (`ui.rs:3341`), one node named from the
   title, no children, updated when the title changes.
2. **The composer.** A group, an edit field, Emotes, Send. This is where the text pattern is
   proven, and the two buttons are already Tab stops.
3. **The player bar.** Buttons first, then Seek and Volume. The names already exist in the paint.
4. **Chat.** The list and one item per painted row. Insert, trim and trim-to-bottom raise the
   structure events.
5. **The sidebar.** The list, its items, and selection for the channel that plays.
6. **The video host.** One labelled node per pane. Then measure mpv's child window.
7. **The six popups**, one at a time. Each is a separate window, so each is a separate adapter.

Steps 1 to 5 can ship without rectangles: a node with a name, a role and a focus handle is read on
Tab. The rectangles are needed for the mouse-to-node lookup and the focus highlight, and they are
what drifts, so they can follow the names.

Why this order: the root and the plain buttons are proven before anything with a pattern, and the
two pieces that need the most code (a hand-painted text field, then a virtual list) come after
them. Chat comes last of the painted pieces because it is the one place a wrong key moves a reader
to another message.

## The Narrator steps

Narrator starts with Ctrl+Windows+Enter and stops with the same keys. `Caps Lock + Down arrow`
reads the line where focus sits. Use a live channel whose DVR window can seek back, and wait for
the picture before each step.

The Tab walk is: the channel field, then the player bar controls, then the quality toggle and
chips when that drawer is open, then the followed list, then the top-bar actions and the
sidebar toggle, then Emotes, the composer, Send, and the volume slider (`focus_order`, `ui.rs:2170`).

| Step | Keys | What Narrator must say |
| --- | --- | --- |
| 1 | `Caps Lock + Down arrow` | the window and the channel. Today it says only the window title. |
| 2 | Tab on to the composer, read, type a word, read again, press Enter | Message, edit, the draft as a value, the draft changing, then the sent message in the chat |
| 3 | Four Tab presses from the channel field, reading each line | 1 Pause, 2 Live with its seconds, 3 Back to live, 4 Forward. Tab on for Mute, Sleep, Fullscreen, Fill. Space on Pause must pause. Today all four are silent. |
| 4 | Read the last chat row, let a message arrive, then scroll up until the 2,000 row cap trims | `{author}: {text}` for the row; the new message read on arrival; the reader still on the same row after the trim |
| 5 | Tab to the followed list, Down, Enter | the first row as a list item with its live state, the playing channel as selected, the next channel playing after Enter |
| 6 | Narrator's window list | one element named Video, not a nameless pane, and not a second pane for mpv |
| 7 | open each popup in turn | its own contents while it is open, and nothing while it is closed |

If a step is silent, that step is not done. A hang on the first Tab means the vtable or a
reference count is wrong, not that the tree is late.

## The risky calls, plainly

1. **Reference counts and vtables.** A provider returned with one `AddRef` too few is freed while
   Narrator holds it. The reader hangs, usually on the first Tab, and the app looks fine. Let the
   adapter crate own the COM objects instead of writing the vtable.
2. **Building the adapter inside `WM_GETOBJECT`, or during a paint.** This re-enters the window
   procedure or blocks the thread that asked. Create the adapter at window setup and update it
   outside the paint.
3. **A tree per frame.** A full description at 60 frames a second costs paint time and can starve
   the reader. Diff only when the snapshot's version changes.
4. **Rectangles.** gpui 0.2.2 hands a laid-out rectangle to app code only inside a `canvas`
   closure. The app uses that twice today, for the volume slider and the settings slider. Every
   control in the tree needs its own measuring closure, about 70 of them. A wrong rectangle makes
   the reader point at the wrong control, and the mouse-to-node lookup fails without an error.
5. **Actions from another thread.** UIA delivers Invoke and SetValue on its own thread. Queue them
   into gpui's executor; never seek or send chat from the COM thread.
6. **Focus.** There are 25 `track_focus` sites. A node without a matching focus handle sends focus
   nowhere, and Tab stops working.
7. **One structure event per repaint.** A virtual list raises a structure event only when its row
   set changes. One per frame stalls a reader.
8. **A second `windows` major.** `accesskit_windows` 0.34 needs `windows` 0.62 beside the app's
   0.57. If that is not acceptable, the hand-written route is 1,200 to 1,800 lines and 4 to 5
   weeks, and its first announced control comes late.
9. **The video host.** It is a separate window, so a label is all it can get. mpv's child window
   may still appear as a pane, and no supported way to remove it from the tree has been found.
10. **Two descriptions of the interface.** The paint and the tree will drift. A node for a control
    that is not painted is announced and does nothing, which is worse than silence.

## What can be tested without a reader

Nothing in the repo proves a UIA tree today. The nearest tests are
`the_tab_order_has_no_repeats_and_no_hidden_stops` (`ui.rs`), which holds the Tab walk, and
`every_focus_stop_has_exactly_one_accessibility_node` (`ui.rs`), which holds the description tree
against that same Tab walk. Neither of them sees UIA.

Step 0 is built and gives the first honest test: the node list is a value, so tests hold its ids,
roles, names and values, the snapshot version, and that every focus stop has exactly one node.
That proves our description, not what Windows delivers. Delivery needs a live window and a
reader, and this repo has no stand-in for either. Steps 1 to 7 stay open until the adapter route
(the second `windows` major or the hand-written route) is decided.

## What this plan does not settle

- Whether Narrator lists mpv's child window inside the video host.
- Whether the second `windows` major is acceptable.
- The real cost of the rectangles until the first ten are measured.
- What any of it sounds like. No screen reader has run against Spectate.
