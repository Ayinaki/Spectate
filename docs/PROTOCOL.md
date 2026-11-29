# Twitch playback protocol

Observed from SummaDiaboli's Chrome fork (`main`, checked 2026-11-29) and CoolCmd's Firefox build 2026.6.21. Line references point at the Chrome fork's `src/`. Both builds share the same core logic; the Chrome fork split `player.js` into modules without changing the protocol.

This is a description of what the clients do, not a supported API. Treat every endpoint as private and every field as optional.

## What Twitch serves

Live video is HLS. There is no DASH endpoint in use.

Two container shapes appear:

- MPEG-TS, the classic live format. Segments are typically 2 seconds with a target duration of 2.
- fMP4, used for HEVC and AV1 variants and increasingly for H.264. These playlists carry `#EXT-X-MAP` with an initialization segment.

As of this writing live HLS is clear. Both clients reject `#EXT-X-KEY`, and neither implements Widevine despite `cdm=wv` being present in the usher query. If Twitch starts encrypting live segments, native playback is the wrong project.

The playlist parser is strict on purpose. It handles `#EXT-X-STREAM-INF`, `#EXT-X-MEDIA`, `#EXT-X-TARGETDURATION`, `#EXT-X-MEDIA-SEQUENCE`, `#EXT-X-DISCONTINUITY`, `#EXT-X-DISCONTINUITY-SEQUENCE`, `#EXT-X-ENDLIST`, `#EXT-X-MAP`, `#EXT-X-PROGRAM-DATE-TIME`, `#EXT-X-DATERANGE`, and two Twitch tags, `#EXT-X-TWITCH-INFO` and `#EXT-X-TWITCH-LIVE-SEQUENCE`. Anything else either asserts or is ignored.

## Identity

The web client uses:

| Item | Value |
| --- | --- |
| Client ID | `kimne78kx3ncx6brgo4mv6wki5h1ko` |
| GQL endpoint | `https://gql.twitch.tv/gql` |
| Device header | `X-Device-ID: <opaque device string>` |
| Viewer header | `Authorization: OAuth <authToken>` when signed in |
| Integrity header | `Client-Integrity: <token>` on selected GQL calls |

The device ID is an opaque string, taken from the `unique_id` cookie when present and otherwise generated once (32 alphanumeric characters) and kept. The viewer token comes from the `twilight-user` cookie (`authToken` field). Neither is required for public playback.

`Client-Integrity` is a token minted by Twitch's KPSDK JavaScript. The Chrome fork fetches it by POSTing to `https://gql.twitch.tv/integrity` with the viewer token, the web build ID, a session ID, and the device ID, then stores the result in a `tw5~gqltoken` cookie. Calls that fail with `failed integrity check` clear the token, request a new one, and retry once (`src/player/twitch.js:129`).

The playback token query does not send `Client-Integrity` (`src/player/twitch.js:387`, arguments `true, false, true`). That is the detail that makes a non-browser client practical today.

## Step 1: playback access token

POST to `https://gql.twitch.tv/gql` with the headers above and `Content-Type: text/plain; charset=UTF-8`.

```graphql
query(
  $login: String!
  $playerType: String!
  $disableHTTPS: Boolean!
) {
  streamPlaybackAccessToken(
    channelName: $login
    params: {
      disableHTTPS: $disableHTTPS
      playerType: $playerType
      platform: "web"
      playerBackend: "mediaplayer"
    }
  ) {
    value
    signature
  }
}
```

Variables:

```json
{ "login": "channel", "playerType": "site", "disableHTTPS": false }
```

`value` is a JSON string, not an object. It contains `channel`, `channel_id`, `expires`, and other fields. Parse it once; the player only needs `channel` and `channel_id`.

`playerType` has two values that matter:

- `"site"` returns the normal playlist.
- `"picture-by-picture"` returns the ad-free playlist. Used only during an ad break. Whether it needs a viewer session is untested.

The normal URL is cached for 15 minutes (`src/player/twitch.js:357`). The ad-free URL is never cached, because it is a separate short-lived session.

## Step 2: usher

Build a URL from the token, not from a fixed channel path:

```
https://usher.ttvnw.net/api/channel/hls/{channel}.m3u8
  ?allow_source=true
  &allow_audio_only=true
  &cdm=wv
  &fast_bread=true
  &platform=web
  &player_backend=mediaplayer
  &playlist_include_framerate=true
  &reassignments_supported=true
  &supported_codecs=av1,h265,h264
  &transcode_mode=cbr_v1
  &p={random 0..9999999}
  &token={urlencoded value}
  &sig={urlencoded signature}
```

For the normal list only, add `&play_session_id={32 random alphanumeric chars}`. The ad-free list omits it.

`supported_codecs` is a request, not a guarantee. Requesting all three lets Twitch return HEVC or AV1 when the channel and the viewer's region support it. mpv can decode all three. A native client that only wants H.264 can request `h264` alone and avoid the fMP4 path entirely.

The response is a master playlist. Variants carry `BANDWIDTH`, `CODECS`, `RESOLUTION`, and a `VIDEO` attribute naming a rendition group. `#EXT-X-MEDIA:TYPE=VIDEO` maps group IDs to names such as `chunked` (source) or `720p60`. The client keeps the group name as the variant identifier and the bitrate as the fallback key, so a saved choice survives a bitrate change.

Audio is muxed into each variant. In the playlists these clients see, there are no separate audio renditions, despite `allow_audio_only=true`. `audio_only` appears as a normal variant.

## Step 3: media playlist

Fetch the selected variant's URL. It is a live media playlist with a rolling window.

Segment fields the client keeps:

| Field | Source |
| --- | --- |
| `duration` | `#EXTINF` before the comma |
| `isAd` | `#EXTINF` title after the comma |
| `address` | line after `#EXTINF`, resolved against the playlist URL |
| `sequenceNumber` | `#EXT-X-MEDIA-SEQUENCE` plus index |

The ad predicate is one line (`src/player/twitch.js:281`):

```js
function isAdSegment(segmentName) {
    return segmentName !== '' && segmentName !== 'live';
}
```

In other words: an `#EXTINF` title that is empty, or exactly `live`, is content. Any other title is an ad. Twitch writes the ad title as the ad ID, but the client never parses it.

Ad metadata lives in `#EXT-X-DATERANGE` with `CLASS=twitch-stitched-ad` (`src/player/variants.js:380`). It carries `X-TV-TWITCH-AD-ROLL-TYPE`, `-POD-LENGTH`, `-POD-POSITION`, `DURATION`, `-RADS-TOKEN`, advertiser, creative, line item, order and session IDs, and `-AD-FORMAT`. The player stores these for reporting only. They are not needed to skip.

## Step 4: the ad break

The client runs two playlist pollers.

`updateListsWithAds` always runs. It enqueues non-ad segments unless an ad is playing and the list ends with an ad.

`updateListsWithoutAds` starts only when a break begins. It resolves a second token with `playerType: "picture-by-picture"`, fetches that master, picks the matching variant, and polls its media playlist. If that list also ends with an ad, it throws and stops. Otherwise it enqueues its segments.

The break trigger is the last segment of the normal list:

```js
function thisListEndsWithAd(list) {
    return list !== null
        && list.segments.length !== 0
        && list.segments[list.segments.length - 1].isAd;
}
```

Why the last segment: the playlist is live, so an ad at the live edge means the break is happening now. Older ad segments have already been skipped.

The poll interval is `max(targetDuration / 2, 500ms)` normally, and 2 seconds during a break (`src/player/variants.js:172`, `:199`).

Pseudocode for the whole loop:

```
poll_normal():
    list = fetch(selected_variant)
    if list.ends_with_ad():
        if not in_break:
            in_break = true
            clean = resolve_pbv_variant()
        # do not enqueue ad segments
    else:
        if in_break:
            in_break = false
            clean.stop()
        enqueue(list.non_ad_segments())

poll_clean():
    list = fetch(clean_variant)
    if list.ends_with_ad():
        stop()                  # this session is unusable
    else:
        enqueue(list.segments)
```

Joining the clean list costs a jump, because it is a different session with its own sequence numbers and no shared buffer. In the browser the jump is small: the client appends both lists into one MediaSource buffer. With mpv, changing the URL reloads the stream and loses the cache. That is the reason for the local proxy milestone.

## Ad reporting, and why not to copy it

The clients report skipped ads. Three seconds after a break starts they send one GQL mutation containing six `recordAdEvent` calls: `video_ad_impression`, four `video_ad_quartile_complete` events, and `video_ad_pod_complete`. The request uses the viewer token but no integrity token, with a 30 second timeout (`src/player/twitch.js:294`).

This keeps the streamer's revenue attribution intact. It also reports an impression and four quartiles for an ad that never rendered, which is false delivery data. Spectate should not do this. Skipping is a viewing choice; fabricating the metrics is not part of it.

## Chat

Twitch chat is IRC over WebSocket:

```
wss://irc-ws.chat.twitch.tv:443
CAP REQ :twitch.tv/tags twitch.tv/commands
PASS oauth:<token>
NICK <nick>
JOIN #<channel>
```

Read-only access works with a `justinfan` nick and no PASS, subject to Twitch's tolerance of anonymous readers. Verify this in a spike before designing around it.

Tags on `PRIVMSG` carry what the UI needs: `display-name`, `color`, `badges`, `emotes`, `id`, `mod`, `room-id`, `tmi-sent-ts`, `user-id`. `CLEARCHAT`, `USERNOTICE`, and `ROOMSTATE` cover timeouts, subs and raids, and room modes.

Sending needs a chat-scoped OAuth token. The web `authToken` may or may not be accepted by TMI; do not assume it is. v1 is read-only.

EventSub is the fallback if IRC is retired. It needs an app token, a WebSocket connection, and explicit subscriptions per channel, which is more moving parts for the same messages.

### 7TV emotes

7TV is independent of Twitch. Nothing in the Twitch protocol changes: emotes arrive as ordinary words in `PRIVMSG`, and the client replaces matching tokens with images. This is the same client-side matching that Chatterino and other third-party clients do.

Channel lookup needs the channel's numeric Twitch ID, available as `room-id` on `ROOMSTATE` and `PRIVMSG` tags. Then:

```
GET https://7tv.io/v3/users/twitch/{channel_id}
```

The response carries `emote_set` with an `emotes` array. Version 3 can return `emote_set: null` and only `emote_set_id`, in which case fetch `GET https://7tv.io/v3/emote-sets/{emote_set_id}`. Clients call this the split fetch, and it is common enough to implement from the start.

The global set is `GET https://7tv.io/v3/emote-sets/global`, with the same `emotes` shape. Resolve channel names first, then global. A channel emote and a global emote with the same name are different images; the channel one wins.

An emote carries `id`, `name`, `flags`, and `data.host`. `data.host.url` is a protocol-relative base such as `//cdn.7tv.app/emote/{id}`. `data.host.files` lists formats (`avif`, `webp`, `png`, `gif`) and sizes (1x to 4x). Pick static WebP for still emotes and WebP or GIF for animated ones, at 2x or 3x for a chat panel on a high-DPI display.

Zero-width emotes have a flag set in `flags`; clients test bit 256. They draw on top of the previous emote instead of taking a space, which is the one case where a word-to-image map is not enough.

Badges and paints are on the 7TV user object, not the emote set, so they need a lookup per chatter and a cache keyed by Twitch user ID. The plan puts them in v3.

For live emote-set changes, the EventAPI at `wss://events.7tv.io/v3` takes subscriptions such as `emote_set.update<object_id={set_id}>`. Refetching on channel join is enough for v1 and v2; a long session can miss a mid-stream change.

Third-party clients report a rate limit of roughly 10 requests per second. That is generous for set fetches and tight for per-user lookups, so cache sets per channel and images by emote ID.

## Metadata

Channel and stream metadata come from GQL, not Helix. The Chrome fork's `updateViewerAndChannelMetadata` (`src/player/twitch.js:522`) is the reference: title, game, viewer count, avatar, follower counts, subscription state. Most of it works without a viewer token.

Helix remains useful for followed channels, because that needs a user token and the `/helix/users/follows` endpoint. It has no playback URL.

## Portable and browser-bound

| Piece | Browser dependency | Rust plan |
| --- | --- | --- |
| Playback token query | `fetch` only | `ureq` |
| Usher URL | `fetch` only | `ureq` |
| Master and media playlist parsing | strings | hand-written parser |
| Ad predicate and list switch | strings | same logic, pure functions |
| Segment download | `XMLHttpRequest` | mpv |
| MPEG-TS to fMP4 remux | Web Worker plus WASM | delete it |
| MediaSource buffering | MSE | delete it |
| Integrity token | KPSDK JavaScript | not portable; avoid or keep a WebView |
| Chat | Twitch iframe | IRC client |
| Chat rendering | DOM | GPUI |
| 7TV emotes and badges | plain HTTP | `ureq` plus a bounded cache |

The remuxer and the MSE buffer are the hardest parts of the old codebase. A native client that hands HLS to mpv deletes both.

The core uses blocking `ureq`, not `reqwest`. It has no async runtime of its own, and reqwest would pull tokio into a crate that only does request/response. The app runs resolution on GPUI's background executor, so the UI thread never blocks.

## Minimal Rust surface

```rust
// spectate-twitch (blocking; the app runs it on GPUI's background executor)
pub fn resolve(channel: &str) -> Result<Resolved>;
pub fn pick_variant(master: &MasterPlaylist, saved: Option<&str>) -> Option<&Variant>;
pub fn parse_master(text: &str, base: &Url) -> Result<MasterPlaylist>;
pub fn parse_media(text: &str, base: &Url) -> Result<MediaPlaylist>;

// spectate-player
pub trait VideoBackend { /* load, pause, volume, stop, stats */ }
```

Everything above is testable without a network: feed recorded playlist text into the parser and the ad predicate.
