# Chat rate, 14 December 2026

A busy channel delivered 5900 chat rows in 13 minutes on this machine, 3002 emote occurrences among them. This page records what that costs, what happens when it arrives faster than the wall draws it, and the one change that followed.

## How it was measured

- The cost: a release build, `cargo test --release -p spectate-app --bin spectate chat_ingest_cost -- --ignored --nocapture`. It runs 6000 rows over a channel set of 964 names and a global set of 132, both the sizes measured on xqc, with text the shape of a busy chat and an emote in about half the rows.
- The delivered rate: the `chat row` lines in `%APPDATA%\Spectate\spectate.log` from the 13 minute session, 06:07:20 to 06:20:29.
- No window was opened. Layout and paint need one, and they are the two parts this page does not measure.

## What one row costs

| phase | thread | us per row | rows per second |
| --- | --- | --- | --- |
| IRC line parse (`parse_line`) | socket | 2.20 | 455,360 |
| emote resolve (`resolve`) | UI | 0.61 | 1,637,912 |
| plus links and mention | UI | 0.75 | 1,327,962 |
| plus the audit log line, formatted but not written | UI | 0.84 | 1,184,577 |
| row store push and trim at the 2,000 limit | UI | 0.04 | 23,085,802 |

Where the time goes: the IRC parse is the largest single item at 2.2 microseconds, and it runs on the socket thread, so it never delays a frame. On the UI thread the emote resolve is 73% of the row path, the link and mention scans add 18%, the log line's own formatting adds 11%, and the row store is noise. The resolve cost is one `Vec<char>` copy of the text plus a set lookup per word. Together the parse and the row path are 3.04 microseconds a row, 329,000 rows a second across both threads.

## What the wall actually meets

- 5900 rows in 790 seconds: 7.5 rows a second on average, 450 rows a minute.
- The busiest second in the run carried 35 rows, 4.7 times the average. The log has no second above that.
- 3002 emote occurrences, 0.51 per row, and 2034 rows with at least one emote.

At 7.5 rows a second the parse and the row path spend 22.8 microseconds of each second, 0.0023% of it. At the 35 row peak they spend 106 microseconds a second. A 60 Hz frame lasts 16.6 milliseconds, so one frame could carry about 19,700 rows through the UI row path, or 5,400 rows with the socket parse included.

The largest measured cost, the IRC parse, was left alone. It is 158,000 times faster than the delivered rate on the UI path and it runs off the frame, so a faster parse would buy nothing a viewer can see. The emote resolve is the same case at 1.18 million rows a second.

## What bounds the queue today

`crates/chat/src/client.rs`, `EVENT_BACKLOG = 512`, between the socket thread and the UI. The UI drains every pending event on each tick, so a full queue means it is 512 messages behind: 15 seconds at the peak rate, 68 seconds at the average.

Before this change the queue was a `sync_channel` and a full one dropped the message that had just arrived. `send_event` treated `TrySendError::Full` as success, so nothing counted the loss and nothing logged it. The rows kept were the oldest, which is the wrong half for a viewer who has fallen behind: they saw stale chat and never saw the messages that just arrived.

## The change

The queue is now a `Mailbox` around a `Mutex<VecDeque<ChatEvent>>`, still bounded at 512. At the bound it removes the oldest queued message and keeps the newest. A control event, such as a disconnect or a room mode change, is never dropped: it takes the place of a queued message instead. The dropped count is exposed as `ChatConnection::dropped_rows`, and the app writes one `warn` line, `chat queue full; dropped the oldest rows`, when the count rises.

Memory is unchanged: 512 events at most, each a small struct. What it drops is a message the viewer has already not seen for at least a frame, and it drops the one that is furthest behind.

Before and after, 600 rows against a bound of 512:

| | rows delivered | rows lost | which rows |
| --- | --- | --- | --- |
| before | 0 to 511 | 512 to 599 | the newest 88 |
| after | 88 to 599 | 0 to 87 | the oldest 88 |

Tested by `a_burst_keeps_the_newest_rows_and_a_fixed_bound` and `a_control_event_evicts_a_row_not_itself` in `crates/chat/src/client.rs`.

## What only a live channel can show

- Whether a real burst ever reaches 512 queued events. At the measured peak it would take 15 seconds of a stalled UI. The first `chat queue full` line in the log is the evidence if it happens.
- What layout and paint cost. The row path is measured and cheap; the visible rows' layout is the part that scales with the window, and it needs a screen to measure.

The check page for the build is [CHECK_0_1_36.md](CHECK_0_1_36.md). This one is a record, not a pass to run.
