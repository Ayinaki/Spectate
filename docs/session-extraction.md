# Session extraction

`crates/app/src/ui.rs` is 16k lines. Playback state is the part most likely to
break and the hardest part to test, because the same channel lifecycle is split
between `PlaybackSession`, `handle_ad_poll`, `start_clean`,
`handle_clean_resolve`, `recover`, and the proxy's own `BreakState`.

Status on 17 December 2026: steps 1 to 4 of "What moves first" are built.
Step 1 (`77c0c77`, PR #299) moved `PlaybackSession`, `QualityChips`,
`needs_clean_backup`, `break_return_url`, and `clean_result_is_current` into
`crates/app/src/session.rs`. Steps 2 to 4 built `SessionEvent`,
`SessionAction`, and `PlaybackSession::apply` there: the ad poll and the clean
resolve become one event sequence returning shell actions, and the tests cover
the break, preview upgrade, return, retry, and offline paths without a window.
`RecoveryBackoff`, `RecoveryStep`, `recovery_step`, and the new `Recovery`
clock moved to `session.rs`, so `recover_at` and the ladder are no longer
fields on `SpectateApp`. A proxy stop is a `SessionEvent::ProxyStopped` that
drops the proxy and returns to the direct break state. The shell still executes
`Proxy::start` and `load_url` around the video window, as the boundary above
requires. The rest of this page is the original proposal.

## Boundary

One new module owns one channel's playback lifecycle:

```
crates/app/src/session.rs
```

It decides *what* should happen. It never draws, never touches GPUI, never
writes settings, and never owns a socket. The UI keeps building widgets and
applying effects.

`Session` owns:

- whether the current media is live or a VOD
- the selected rendition and the saved channel preference
- direct playback versus the local proxy
- the normal, clean, and preview source choice during a break
- clean-session retry and cancellation generations
- the recovery ladder and its next attempt time
- the media playlist cursor for the normal source

`Session` does not own:

- `ChatConnection` and chat rows
- authentication and token refresh
- `Settings` persistence, export, and import
- window placement, video window handles, and drawing
- the proxy's own splicer. The proxy stays a separate process boundary.

## Shapes

Events are facts that already happened. Actions are requests to the shell.

```rust
pub enum SessionEvent {
    Resolved(Resolved),
    ResolveFailed(Error),
    PlaylistPolled { source: Source, result: Result<MediaPlaylist, Error> },
    CleanResolved { attempt: u64, result: Result<(Resolved, bool), Error> },
    PlayerLoaded,
    PlayerEnded { reason: String },
    PlayerDied,
    Tick(Instant),
    QualityPicked { id: String, remember: bool },
    ProxyStatus(ProxyStatus),
}

pub enum SessionAction {
    LoadUrl { url: Url, label: String, paused: bool },
    StartProxy { variant: Variant },
    DropProxy,
    Seek(f64),
    RecoverIn(Duration),
    PollPlaylist { source: Source, url: Url, generation: u64 },
    ResolveClean { attempt: u64, wanted: Variant },
    SaveQuality(String),
    SavePosition { video_id: String, position: f64 },
    Status { text: String, is_error: bool },
    Stop,
}
```

The shell turns an action into the existing call: `load_url`, `drop_proxy`,
`start_hls_proxy_with`, `persist_settings`, `recover`. Keeping these as data
makes the break logic testable without a window, mpv, or a network.

## State

```rust
pub struct Session {
    channel: String,
    mode: Mode,                 // Live | Vod
    source: Source,             // Normal | Clean | Preview | Direct
    selected: String,
    normal_url: Url,
    normal_cursor: Option<u64>,
    break_state: BreakState,    // normal, in break, preview, ended
    clean_attempt: u64,
    ad_generation: u64,
    recovery: RecoveryBackoff,
    recover_at: Option<Instant>,
    quality_floor: Option<String>,
}
```

The proxy's `BreakState` is close to this, but it has different constraints:
it serves HTTP on its own thread and must keep the splicer bounded. The app
side stays the authority for "what should mpv load", and the proxy stays the
authority for "which segments are clean right now". The shared vocabulary is
`Source`, not a shared type.

## What moves first

1. `PlaybackSession` and the break transition helpers (`needs_clean_backup`,
   `break_return_url`, `clean_result_is_current`) move into `session.rs` with
   their tests. No behavior change; the UI calls the same functions through a
   thin wrapper.
2. `handle_ad_poll` and `handle_clean_resolve` become `Session::apply(event)`
   returning `Vec<SessionAction>`. The `cx.spawn` network calls stay in the UI
   for one PR, then move behind a `SessionDriver` that owns the async tasks.
3. Recovery moves in. `recover_at` and `RecoveryBackoff` leave `SpectateApp`.
4. Proxy start and drop move last. That step is the one that needs care around
   the video window and the shutdown path.

Each step keeps the old test suite green. A step that needs a UI behavior
change is out of scope for the extraction.

## Tests it unblocks

The recorded-resolve test already protects the proxy. The app equivalent is a
sequence of events with no sockets:

```rust
let mut session = Session::live(resolved);
assert!(session.apply(SessionEvent::PlaylistPolled { source: Source::Normal, result: Ok(ads) })
    .contains(&SessionAction::ResolveClean { .. }));

let actions = session.apply(SessionEvent::CleanResolved {
    attempt: 1,
    result: Ok((clean, false)),
});
assert!(actions.iter().any(|action| matches!(action, SessionAction::LoadUrl { .. })));
```

That test would cover the break, preview upgrade, return, retry, and recovery
paths without mpv or Twitch. Today those paths are only covered by the proxy
integration tests, and the app side is covered by nothing.

## What it unblocks

- One place to reason about cancellation: every resolve and playlist request
  carries a generation.
- A break decision that can be tested without a window.
- Fewer fields on `SpectateApp` and a smaller `ui.rs`.
- A clear seam for a future change: multiple concurrent sessions, a second
  player backend, or a different proxy policy.

## Non-goals

- Splitting `ui.rs` by drawing area. That is a separate, mostly mechanical job.
- Moving chat, auth, settings, or the proxy.
- Changing the user-visible behavior of breaks, recovery, or quality.
