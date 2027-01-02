# Twitch playback protocol

Observed from SummaDiaboli's Chrome fork (`main`, checked 2026-11-29) and CoolCmd's Firefox build 2026.6.21. Line references point at the Chrome fork's `src/`. Both builds share the same core logic; the Chrome fork split `player.js` into modules without changing the protocol.

This is a description of what the clients do, not a supported API. Treat every endpoint as private and every field as optional.

Spectate's implementation covers steps 1 and 2, the master and media parsers, the two-list ad loop, the local HLS proxy for live playback (M4), the IRC reader, the 7TV, FFZ and BTTV set and image paths, the two Helix chat emote lists, the 7TV emote-owner lookup, the anonymous stream metadata and channel search queries, and the optional viewer identity path for followed channels. It sends nothing except the requests below.

## What Twitch serves

Live video is HLS. There is no DASH endpoint in use.

Two container shapes appear:

- MPEG-TS, the classic live format. Segments are typically 2 seconds with a target duration of 2.
- fMP4, used for HEVC and AV1 variants and increasingly for H.264. These playlists carry `#EXT-X-MAP` with an initialization segment.

As of this writing live HLS is clear. Both clients reject `#EXT-X-KEY`, and neither implements Widevine despite `cdm=wv` being present in the usher query. If Twitch starts encrypting live segments, native playback is the wrong project.

The playlist parsers are strict on purpose. `parse_master` reads `#EXT-X-STREAM-INF` and skips every other tag. `parse_media` reads `#EXT-X-TARGETDURATION`, `#EXT-X-MEDIA-SEQUENCE`, `#EXT-X-DISCONTINUITY`, `#EXT-X-ENDLIST`, `#EXT-X-MAP`, `#EXT-X-PROGRAM-DATE-TIME`, `#EXT-X-CUE-OUT` and `#EXT-X-CUE-IN`. It ignores `#EXT-X-DATERANGE`, `#EXT-X-DISCONTINUITY-SEQUENCE`, `#EXT-X-TWITCH-INFO` and `#EXT-X-TWITCH-LIVE-SEQUENCE`, and any line it does not recognise is skipped.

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

Spectate logs in with Twitch's device code grant, using Spectate's built-in public app client id, or the viewer's own id when `twitch_client_id` is set in settings. A pasted `auth-token` cookie value remains as a fallback. Neither path reads `twilight-user`, and neither needs the device ID for identity.

`Client-Integrity` is a token minted by Twitch's KPSDK JavaScript. The Chrome fork fetches it by POSTing to `https://gql.twitch.tv/integrity` with the viewer token, the web build ID, a session ID, and the device ID, then stores the result in a `tw5~gqltoken` cookie. Calls that fail with `failed integrity check` clear the token, request a new one, and retry once (`src/player/twitch.js:129`).

The playback token query does not send `Client-Integrity` (`src/player/twitch.js:387`, arguments `true, false, true`). That is the detail that makes a non-browser client practical today.

## Spectate's viewer identity

Playback never uses a token. Login feeds the account row, the followed-channel sidebar, and chat sending, which needs both chat scopes.

### Device code login

The desktop client uses the device code grant, the only Twitch OAuth flow that fits a public app: no secret, no loopback redirect.

```
POST https://id.twitch.tv/oauth2/device
Content-Type: application/x-www-form-urlencoded

client_id=<app client id>&scopes=user%3Aread%3Afollows%20chat%3Aedit%20chat%3Aread
```

The response carries `device_code`, `user_code`, `verification_uri` (`https://www.twitch.tv/activate`), `expires_in`, and `interval`. The app shows `user_code` and polls:

```
POST https://id.twitch.tv/oauth2/token
Content-Type: application/x-www-form-urlencoded

client_id=<app client id>&scopes=user%3Aread%3Afollows%20chat%3Aedit%20chat%3Aread&device_code=<device_code>&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code
```

Until approval Twitch answers 400 with `{"status":400,"message":"authorization_pending"}`. `slow_down` means add five seconds to the poll interval. `expired_token` and `access_denied` end the flow. Success returns `access_token`, `refresh_token`, `expires_in`, `scope`, and `token_type`.

The app asks for `user:read:follows`, `chat:edit` and `chat:read` up front, so a pairing login always has the scope the follows endpoint needs and both chat scopes. Pasting a website token is the fallback and may lack them; that case shows the pairing prompt instead of an error.

Refresh a public client without a secret:

```
POST https://id.twitch.tv/oauth2/token
Content-Type: application/x-www-form-urlencoded

client_id=<app client id>&refresh_token=<refresh_token>&grant_type=refresh_token
```

Refresh tokens are single use and expire after 30 days idle. Save the new pair on every refresh.

The access token lasts about four hours. Validate it after login and when restoring a saved session; a 401 on validate is retried through the refresh grant. Only a rejection of the grant clears the saved login: a timeout, a 5xx, or a rate limit keeps the session for the next attempt, and the renewed pair is saved before any later step can fail.

### Validate

Validate the access token first:

```
GET https://id.twitch.tv/oauth2/validate
Authorization: OAuth <token>
```

The response carries `client_id`, `login`, `user_id`, `scopes`, and `expires_in`. Use the returned `client_id` as `Client-ID` on every Helix request. A 401 means the token is invalid or expired; the app maps it to one `Unauthorized` error and either refreshes the session or clears the saved login.

Follows use Helix with the viewer token:

```
GET https://api.twitch.tv/helix/channels/followed?user_id={id}&first=100&after={cursor}
GET https://api.twitch.tv/helix/users?id={id}&id={id}
GET https://api.twitch.tv/helix/streams?user_id={id}&first=100
Authorization: Bearer <token>
Client-ID: <client_id from validate>
```

The follows endpoint needs the `user:read:follows` scope. Pairing requests it; a pasted token may not include it, and the list then shows a pairing prompt. The app stops after five pages of 100 and renders every fetched channel in a scrolling column. `/helix/users` supplies avatars and display names for followed broadcaster ids; the viewer's own account row uses the public GQL profile below, so login does not depend on a second Helix lookup. `/helix/streams` supplies live state, game, title, viewers, and the preview thumbnail. The thumbnail URL carries `{width}` and `{height}` placeholders; the app fills them at 320x180 for the sidebar hover card. Merge by broadcaster id, then sort live first, by viewers, then by name.

The emote picker reads two more Helix lists with the viewer token:

```
GET https://api.twitch.tv/helix/chat/emotes?broadcaster_id={id}&first=100&after={cursor}
GET https://api.twitch.tv/helix/chat/emotes/user?user_id={id}&first=100&after={cursor}
Authorization: Bearer <token>
Client-ID: <client_id from validate>
```

`broadcaster_id` is the channel being watched and `user_id` is the signed-in viewer. Each page carries `data[]` with `id`, `name`, `images.url_2x`, and `pagination.cursor`; the app reads `id`, `name`, and `images.url_2x` and follows the cursor for at most ten pages of 100. `/helix/chat/emotes` needs only a user token. `/helix/chat/emotes/user` needs the `user:read:emotes` scope: pairing asks for it up front, and a token saved before that scope existed, or a pasted website token without it, gets `Unauthorized`, and the picker shows one line with a Sign in again action in place of that section. These emotes count as native Twitch emotes, not 7TV ones.

Public channel profiles do not come from Helix. Anonymous Helix calls with the site `Client-ID` return 401 even for `GET /helix/users?login=`. Use GQL instead:

```graphql
query($login: String!) {
  user(login: $login) {
    id
    displayName
    createdAt
    profileImageURL(width: 70)
    roles { isPartner }
    stream { tags { localizedName } }
  }
}
```

`profileImageURL(width: 70)` returns the small avatar directly. `roles.isPartner` gives the partner pill. `stream` is null offline and its `tags` array can be empty even when live. This query works anonymously.

The access token and rotating refresh token are sealed with Windows DPAPI in `%APPDATA%\Spectate\auth.bin`, never in `settings.json`, a log line, or an error string. The public app client id is not a secret. Spectate ships with its own public app id, and a viewer's id set as `twitch_client_id` in settings overrides it. Logging out deletes the auth file.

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

The player types that matter:

- `"site"` returns the normal full-quality playlist.
- `"popout"`, `"mobile_web"`, and `"embed"` return other full-quality sessions. They can receive a different ad decision from the same live edge.
- `"picture-by-picture"` returns a 640x360 preview session. It was clean during a break where `site` carried ads, but it is not full quality.

A playback probe during a pge4 break found four Amazon ad segments on `site` while `popout`, `mobile_web`, and `embed` all returned 1080p clean `live` tails. Ads are conditional per session, not guaranteed absent, and a channel-wide break can hit every type.

The normal URL is cached for 15 minutes (`src/player/twitch.js:357`). A backup URL is never cached, because it is a separate short-lived session.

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

## VOD playback

A VOD uses its own token and usher path. The token query is:

```graphql
query($id: ID!, $playerType: String!) {
  videoPlaybackAccessToken(
    id: $id
    params: {
      platform: "web"
      playerBackend: "mediaplayer"
      playerType: $playerType
    }
  ) {
    value
    signature
  }
}
```

`id` is the numeric video id, not a channel login. The `value` string is VOD-shaped: it carries `vod_id`, authorization, and expiry fields, not the live `channel` and `channel_id` object. Do not run the live token-value parser on it for identity; the caller already knows the channel.

The usher URL is shorter than the live one, but it carries the web player's rendition parameters:

```
https://usher.ttvnw.net/vod/{id}.m3u8
  ?allow_source=true
  &allow_audio_only=true
  &playlist_include_framerate=true
  &player=twitchweb
  &supported_codecs=av1,h265,h264
  &type=any
  &p={random 0..9999999}
  &token={urlencoded value}
  &sig={urlencoded signature}
```

`playlist_include_framerate` and `supported_codecs` keep the 2K and HEVC/AV1 renditions in the list. Twitch lists those renditions only to a web viewer session, so the token request carries the saved web token when there is one and retries anonymously if Twitch rejects it. There is no `play_session_id`. The response is a master playlist with the same `#EXT-X-STREAM-INF` and rendition-group shape as live, so the master parser and variant picker work unchanged. VOD media playlists are finite; `end-file` means the VOD reached its end, not that it should reconnect.

The list comes from GQL and needs no viewer token:

```graphql
query($login: String!) {
  user(login: $login) {
    videos(first: 100, type: ARCHIVE, sort: TIME) {
      edges {
        node {
          id
          title
          lengthSeconds
          publishedAt
          previewThumbnailURL(width: 320)
          game {
            displayName
          }
        }
      }
    }
  }
}
```

`previewThumbnailURL` returns a width and a literal `{height}` placeholder. Replace `{height}` with `180` for a 320x180 thumbnail. A null `user` means the channel does not exist; an empty `edges` array means the channel has no archives.

### Muted ranges

The VOD list does not include mute ranges. The web player reads them from an unauthenticated persisted GQL query with the site client id:

```
operationName: VideoPlayer_VODSeekbar
sha256Hash: c67d32eba8f1c93b02e7efa6a278be46009e390ed5195c02dd0621e4c7ca14ac
variables: { includePrivate: false, vodID: "<numeric video id>" }
```

The POST body is a one-element JSON array holding that operation. The useful response fields are:

```
[0].data.video.id
[0].data.video.lengthSeconds
[0].data.video.muteInfo.mutedSegmentConnection.nodes[]
  { offset, duration }
```

`muteInfo` is null when the VOD has no muted ranges. Offsets and durations are seconds from the start. Treat this as optional metadata: if the query fails, play the VOD and paint no muted ranges. The hash belongs to Twitch's web player and can change without notice.

### Chat replay

VOD chat replay is the web player's persisted GQL comment query, not IRC:

```
operationName: VideoCommentsByOffsetOrCursor
sha256Hash: b70a3591ff0f4e0313d126c6a1502d79a1c02baebb288227c582044aa76adf6a
variables: { videoID: "<numeric video id>", contentOffsetSeconds: <seconds> }
```

POST `https://gql.twitch.tv/gql` with header `Client-ID: kimne78kx3ncx6brgo4mv6wki5h1ko`, the public client id of Twitch's own web player, not a secret. The body is a one-element JSON array holding that operation and `extensions` with version 1 and the hash. `contentOffsetSeconds` is an integer: a fractional value is rejected with `Int cannot represent non-integer value`, so the playhead is floored to a whole second.

One fetch returns a window of comments around that second, not only the comments at or after it: at second 1000 the first comment can sit at 915 and the last near 1207. Spectate pages with another integer offset, the page's last whole second (one second on when a page was entirely overlap or before the seek point), drops the overlap by message id, and ignores comments more than five seconds before the seek point so a resumed VOD does not dump old chat. It asks for another page when its queue runs low rather than per message, because Twitch rate limits bursts. The operation's `cursor` variable is the cleaner paging surface, but a plain client's second cursor page failed an integrity check in a live test while integer offset pages kept working, so Spectate stays on offsets. The useful response fields are:

```
[0].data.video
  { creator { id },
    comments.edges[].node
      { id, contentOffsetSeconds, createdAt, commenter { displayName, login },
        message { fragments[], userColor, userBadges[] } } }
```

`video.creator.id` is the VOD channel's numeric Twitch id and is present even when `comments` is null. Spectate uses it to start the channel and global 7TV sets from the first replay page. `createdAt` is the comment's real wall clock, and the row shows it in the same local time format live chat uses.

A null commenter or message is skipped, and a null `video` or `comments` is an empty page. An empty page at an offset is not necessarily the end: it can be a quiet stretch or a VOD whose chat starts late, so Spectate probes forward by a minute, up to the VOD's length, before it stops the replay. Twitch can also reject the very end with a service error even when a nearby page works; a fresh start that lands there steps back a minute once, and a failure still at the end stops the replay. A page skipped after its retries leaves one notice row with the minutes it covered, so a gap does not look like continuous chat; an empty page is quiet chat and leaves no notice. The hash belongs to the web player and can change without notice, like the seekbar hash.

### Seek previews

The storyboard location is public and needs no persisted hash:

```
query { video(id: "<numeric video id>") { seekPreviewsURL } }
```

That URL points at a JSON info file. Its array has one entry per quality; the high entry names one or more sheet images and their grid:

```
[{ "quality": "high", "count": 200, "interval": 154, "cols": 5, "rows": 10,
   "width": 220, "height": 124, "images": ["<id>-high-0.jpg", "<id>-high-1.jpg"] }]
```

The tile index is `floor(seconds / interval)`. Divide that index by `cols * rows` to pick the image, then take the remainder: the column is `remainder % cols` and the row is `remainder / cols`. Sheet names resolve against the info file's directory. This is optional metadata: a failed request means no hover previews, and playback is unaffected. The info file and sheets are public; no token is involved. The client refuses an info or sheet URL that is not on a Twitch media host, so a compromised response cannot point the fetcher at a local address.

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

Spectate implements the same idea in two paths, with a different backup choice. Both poll the active media playlist every second and treat the live tail as an ad when `#EXT-X-CUE-OUT` is open or the segment title is not empty and not `live`. On a break they open fresh full-quality sessions as `popout`, `mobile_web`, and `embed`, fetch each candidate's selected media playlist, and accept the first one whose live tail is content at the requested rendition. If no candidate is clean they fall back to the clean 360p `picture-by-picture` preview and keep retrying the full-quality lists.

The direct path (no proxy) hands mpv the accepted media playlist URL. That reloads the stream, so the join jump is visible, roughly one to two seconds after detection. The proxy path is described next.

## Local HLS proxy (M4)

`spectate-proxy` is a loopback HTTP server that gives mpv one synthetic live playlist. A release build enables it by default. A debug build keeps it off unless `SPECTATE_HLS_PROXY=1` or the setting turns it on. The direct path stays as the fallback. Routes, all under a per-run 32-character hex path token:

| Route | Body |
| --- | --- |
| `GET /{token}/master.m3u8` | The upstream master rewritten for the selected rendition. |
| `GET /{token}/v/{index}/live.m3u8` | The synthetic media playlist. |
| `GET /{token}/seg/{id}` | One segment body, fetched from the upstream CDN or served from the segment cache. |
| `GET /{token}/init/{id}` | One `#EXT-X-MAP` init section, sliced to its `BYTERANGE` when the tag carries one. |

The master rewrite copies `#EXT-X-MEDIA` lines and every `#EXT-X-STREAM-INF` attribute verbatim, so audio groups and renditions survive; each variant URI becomes a loopback URI. `#EXT-X-I-FRAME-STREAM-INF` is dropped because the proxy does not serve trick-play playlists. Any other tag that names a URI and is not rewritten (`#EXT-X-KEY`, `#EXT-X-SESSION-KEY`) is declined for the same reason, while `#EXT-X-SESSION-DATA` with a URI is dropped because it is metadata, not media. A master whose renditions live on separate URIs (`#EXT-X-MEDIA:...,URI=...`) is declined: the app streams directly rather than handing mpv an upstream audio address. Twitch's live masters are muxed, so this does not affect normal playback. This is the one bypass: on a master with separate rendition URIs the app streams directly and mpv gets upstream URLs, because there is no second proxy path for those renditions. The master it serves holds only the rendition the app selected, because mpv would otherwise choose the highest bandwidth from the master and ignore the quality picker. A quality change starts a new proxy. A split view runs one proxy per pane on its own port, and a second-pane quality change restarts only that pane's proxy.

The server binds `127.0.0.1:0`, answers only its own token (403 otherwise, 404 for unknown paths), sends `Cache-Control: no-store`, and closes the connection. It serves at most eight segment or init fetches at once and answers a ninth with 503, and it keeps two further connections for playlist requests, so a slow segment fetch cannot refuse mpv the media playlist it reloads every couple of seconds. A request head has to arrive within ten seconds however slowly the client sends it, so a trickling local socket cannot hold a thread; a request that misses that deadline gets 408. Segment bodies are held in a bounded per-window cache, so a repeat request can be served without an upstream fetch. A segment or init fetch that fails with a transport error or a 5xx, or returns an empty body, is retried once after 100 ms; the retry is not repeated. It never logs a URL, a segment address, or the token.

The splicer keeps its own deque of content segments and its own `#EXT-X-MEDIA-SEQUENCE`:

- Ad segments are never appended. An ad dropped from the middle of a window inserts `#EXT-X-DISCONTINUITY` before the next content segment, so mpv does not join across the missing ad.
- Continuing a session appends only sequences after the last one seen. A sequence jump inserts `#EXT-X-DISCONTINUITY`; no segment is fabricated.
- On a break it resolves a clean session itself and appends that session's content behind `#EXT-X-DISCONTINUITY`.
- With `#EXT-X-PROGRAM-DATE-TIME` on both sides, the proxy skips segments that start more than 2 ms before the last segment ended. This allows for timestamp rounding. Without timestamps it uses the last four segments. The normal cursor excludes sequences it already saw.
- `#EXT-X-PROGRAM-DATE-TIME` is written before the first segment of the window and before the first segment after each splice, which gives mpv a clock for the live window. A segment whose upstream playlist had no timestamp writes no tag.
- The proxy keeps polling the clean session until it appends new content from the normal stream. If the normal stream lags, the clean session keeps playing. If it leads, the proxy appends all available content from the join point, with a discontinuity at the switch.
- `#EXT-X-MAP` is emitted at the top of the playlist and whenever the init section changes. The loopback URI already addresses only the tagged slice, so the rendered tag omits `BYTERANGE`: keeping it made mpv range-request the sliced body and cut it a second time, which no demuxer could read. The range still travels in the proxy's init map, and the init route returns exactly those bytes: the proxy fetches the whole upstream section and slices it, and answers 502 if the body is shorter than the range.
- The rolling window is the DVR window setting: Short is 60 seconds, Normal is 180 and is the default, and Long is 300, clamped between 30 and 300. Changing it restarts live playback. The Live delay setting picks the start index and the jump margin: Small is 2 seconds and starts two segments in, Normal is 4 seconds and starts three, and Large is 8 seconds and starts five. The extra segment is the runway the demuxer needs, because its playable end trails the playlist tail by about one segment. A load and a jump to live land on the same margin behind that playable end. Pruning advances `#EXT-X-MEDIA-SEQUENCE` and `#EXT-X-DISCONTINUITY-SEQUENCE`, and the segment map forgets ids a grace period behind it. mpv's demuxer cache sits in front of the window, so a seek back needs the playlist to keep listing the target for as long as the cache cannot cover it.

No ad events are sent, same as the direct path. Normal-list failures are counted only when no clean session is playing: while a clean session serves content, a 401, 403, 404, a token error, or repeated normal failures are logged and the clean playlist keeps playing. A fatal normal-list poll with no clean session gets three fresh resolves with 5 and 10 second waits, about 15 seconds. Each attempt resolves the channel and fetches the media playlist, so a stale URL or a channel that restarts in that window can come back. If all three fail, or ten seconds of the break pass without any clean content, the proxy marks itself dead; the app restarts playback on the direct stream and plays the ad instead of leaving mpv frozen on an empty playlist. An empty clean playlist or a stream end during the break keeps its own fatal reason so the app does not call it a clean-session timeout. A 404 from a segment is not retried. A segment rejected with 401 or 403 makes the proxy re-read the media playlist once and retry the segment by path, at most once every 30 seconds.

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

Read access works with a `justinfan` nick and no PASS. A live run connected anonymously, joined a channel, and received a tagged `PRIVMSG`.

The reader in `spectate-chat` requests both tags and commands, answers `PING` with `PONG`, parses `ROOMSTATE` for the room id and the emote-only, slow, followers-only, and subs-only modes, and reconnects on a close or a transport error with a ladder of 1, 2, 4, 8, 16, then 30 second waits plus up to 500ms of jitter, reset once a link has stayed up for 30 seconds. Every websocket connect is bounded to five seconds at the TCP layer, so a blackholed network cannot leave the reader stuck inside the connect. A missing `@` tag block on `PRIVMSG` causes that line to be skipped rather than rendered with guessed fields.

Tags on `PRIVMSG` carry what the UI needs: `display-name`, `color`, `badges`, `emotes`, `id`, `mod`, `room-id`, `user-id`. A reply also carries `reply-parent-msg-id`, `reply-parent-user-login`, `reply-parent-display-name`, and `reply-parent-msg-body`. The parser keeps all four when the parent id is present. The body is the plain text Twitch sent, so an emote in it is its name, not an image. The row draws the parent's name and a short cut of the body above the reply. A message without the parent id stays a plain row. A `NOTICE` with `msg-id` reports a rejected send or login; a chat notice targets `#channel` and a login notice targets `*`. `CLEARCHAT` covers a `/clear` and a timeout, `CLEARMSG` carries `target-msg-id` for a moderator-deleted message, `ROOMSTATE` covers the room modes, and `USERNOTICE` covers a raid, a sub, a resub, a gift, and an announcement.

Twitch web GQL supplies global `badges` and the channel's `user.broadcastBadges`. Match `setID` and `version` against IRC or replay badges, preferring channel artwork. Visible badges use the shared image cache and the double-size Twitch CDN image. Known roles retain their text label if artwork is unavailable.

While live chat is visible, query `user.channel.pinnedChatMessages.edges` at ten-second intervals. Display the `MOD` node's `pinnedMessage` sender and text, respecting `endsAt` when present. An empty result clears the pin. A failed request keeps the previous pin and delays the next check for 30 seconds. Switching channels cancels pending updates.

A raid arrives as `USERNOTICE #channel` with `msg-id=raid` plus `msg-param-displayName`, `msg-param-login`, and `msg-param-viewerCount`, next to the usual `id`, `color`, `display-name`, `login`, `room-id`, `system-msg`, and `tmi-sent-ts` tags. A captured raid line also carried `badges`, `flags`, `msg-param-profileImageURL`, `subscriber`, `user-id`, `user-type`, and `vip`; none of those is used. Spectate parses that one msg-id: the raider comes from `msg-param-displayName` and `msg-param-login`, the audience from `msg-param-viewerCount`. A line without a login tag is skipped, because there is no channel to open. A raid with no viewer count still becomes a row, without a number. The raid row is painted apart from normal chat and carries one control that opens the raider's channel through the same switch the channel field uses. Nothing switches on its own, and there is no follow action.

The other notices Spectate shows are `msg-id=subscription`, `resub`, `subgift`, `submysterygift`, and `announcement`. For these the row text is the `system-msg` tag, which already names the user and carries the tier and the month count, with the trailing parameter as the fallback for a line that omits it. The user's login comes from `login`, then `display-name`. The id comes from `id`, or a value derived from the line when the tag is missing, so two notices cannot collapse into one row. Each becomes one system row with no badges, no emotes, and no control. Every other msg-id, such as `raid_cancel`, `subgift_upgrade`, `charity_donation`, and `viewermilestone`, stays ignored, so a new kind of notice cannot appear as an unexplained line.

Sending needs an OAuth token with `chat:edit` and `chat:read`. Pairing requests both, and the client marks a login without both as read-only. The web `authToken` may or may not be accepted by TMI; do not assume it is. After a successful join, an authenticated client sends `PRIVMSG #channel :message` from a bounded command queue. Messages are trimmed, single-line, and at most 500 characters, and the socket thread drops queued sends when a connection ends. Twitch does not echo a sender's own `PRIVMSG` back on the same connection, so the client adds a local echo. The local budget allows 20 sends in 30 seconds.

EventSub is the fallback if IRC is retired. It needs an app token, a WebSocket connection, and explicit subscriptions per channel, which is more moving parts for the same messages.

### 7TV emotes

7TV is independent of Twitch. Nothing in the Twitch protocol changes: emotes arrive as ordinary words in `PRIVMSG`, and the client replaces matching tokens with images. This is the same client-side matching that Chatterino and other third-party clients do.

Channel lookup needs the channel's numeric Twitch ID. Spectate takes it from the playback token's `channel_id`, then falls back to `room-id` on `ROOMSTATE` and `PRIVMSG` tags. Then:

```
GET https://7tv.io/v3/users/twitch/{channel_id}
```

The response carries `emote_set` with an `emotes` array. Version 3 can return `emote_set: null` and only `emote_set_id`, in which case fetch `GET https://7tv.io/v3/emote-sets/{emote_set_id}`. Clients call this the split fetch, and it is common enough to implement from the start.

The global set is `GET https://7tv.io/v3/emote-sets/global`, with the same `emotes` shape. Resolve channel names first, then global. A channel emote and a global emote with the same name are different images; the channel one wins.

An emote carries `id`, `name`, `flags`, and `data.host`. A missing or empty `id` or `name`, a missing data block, or a file entry with no name drops that emote instead of failing the whole set. An empty host does not drop it; its base falls back to `https://cdn.7tv.app/emote/{id}`. `data.host.url` is a protocol-relative base such as `//cdn.7tv.app/emote/{id}`. `data.host.files` lists formats (`avif`, `webp`, `png`, `gif`) and sizes (1x to 4x). Pick static WebP for still emotes and an animated GIF for animated ones. A chat row takes the 1x GIF when the set has one, then any GIF, because the smaller file cuts download size and decoded frames. The hover card uses the 2x GIF when the set has one, then the 1x GIF, and otherwise a static 4x WebP. If the chosen GIF exceeds the app's download or decoded-byte cap, the card retries with the 1x GIF and then the static 4x WebP. An animated file keeps its normal name because `static_name` points at a still; the app's decoder does not handle AVIF.

Zero-width emotes have a flag set in `flags`; clients test bit 256. They draw on top of the previous emote instead of taking a space, which is the one case where a word-to-image map is not enough.

Badges and paints are on the 7TV user object, not the emote set, so they need a lookup per chatter and a cache keyed by Twitch user ID. The plan puts them in v3.

For live emote-set changes Spectate opens one EventAPI websocket at `wss://events.7tv.io/v3` per viewed channel. On the server's `[1] HELLO` it sends `{"op":35,"d":{"type":"emote_set.update","condition":{"object_id":"{set_id}"}}}`, using the set id from the join fetch. A dispatch (op 0) for that set id only marks the set stale; once the burst of changes stops, the app refetches the set through the same retry and backoff as the join fetch and swaps it in, so a change made mid-stream renders without a rejoin. The socket reconnects with the same 1 to 30 second ladder plus jitter on a close, a `Reconnect` op, an end of stream, a server `[6] Error` that rejects the subscription, or a transport error, and a refetch that fails is retried after five seconds. An error frame matters because the server leaves the socket open and simply stops dispatching, so ignoring it would keep live emotes stale for the rest of the session. A channel switch drops the socket with the set and joins the old watcher thread, so a replaced channel never leaves a second socket behind.

Third-party clients report a rate limit of roughly 10 requests per second. That is generous for set fetches and tight for per-user lookups, so cache sets per channel and images by emote ID.

Spectate fetches the channel and global sets when playback resolves, using `channel_id` from the playback token for a stream, so its set load does not wait for chat, and the first replay page's `video.creator.id` for a VOD. A VOD token carries no channel id, and a VOD page carries `video.creator.id` even when it has no comments, so the replay starts the sets from its first page. The split fetch runs when the v3 user response has `emote_set: null`. The set endpoints carry `owner: null`, so the hover card's uploader comes from `GET https://7tv.io/v3/emotes/{id}`, fetched lazily for the open card.

Images are fetched inside the app with `ureq`: 2x WebP for still emotes and the 1x GIF for animated chat rows. The `image` crate decodes the frames, and chat paints one frame from a shared epoch with `Window::paint_image`, not GPUI's `img`, so every copy of an emote shows the same frame and a slow paint skips ahead instead of slowing the animation. The memory cache is capped at 400 images and 96 MiB, with at most three decodes in flight. A failed download retries at once, then after 1, 4, and 16 seconds, and then waits 300 seconds, and a decoder-rejected disk copy is dropped and downloaded again; a chat row draws the emote name until an image arrives. The disk cache keeps 7TV images under their 7TV id and Twitch CDN images under their numeric id, in one folder under a 256 MiB cap.

The composer picker is a wrapping grid above the field. Its sections run recently picked, the channel's 7TV set (which merges FFZ and BTTV), the channel's own Twitch emotes, then the viewer's own emotes including sub emotes. A name that appears twice shows once, in its first section, and the grid stops at 512 cells, shared across sections so a large 7TV channel set still leaves room for the Twitch channel and sub emotes. Only cells inside the visible page plus one row of overdraw are requested and protected. A cell shows only the image, and the hovered or keyboard-selected name shows on one line under the grid. Arrow keys move, Enter picks, a click picks, and Escape closes. The picker prefetches its first grid page, then the rest of every section, when the sets arrive, so the visible cells usually paint from the cache instead of starting a download.

## Metadata

Channel and stream metadata come from GQL, not Helix. The Chrome fork's `updateViewerAndChannelMetadata` (`src/player/twitch.js:522`) is the reference: title, game, viewer count, avatar, follower counts, subscription state. Most of it works without a viewer token.

v1 sends one anonymous query per channel with the public `Client-ID`: `user(login:) { displayName stream { title viewersCount game { displayName name } } }`. A null `user` means the channel does not exist. A null `stream` with a user means the channel is offline.

Channel search is another anonymous GQL request, with the web player's persisted operation and the same public client id:

```
operationName: SearchResultsPage_SearchResults
sha256Hash: f6c2575aee4418e8a616e03364d8bcdbf0b10a5c87b59f523569dacc963e8da5
variables: { platform: "web", query: "<40 characters or fewer>", options: { targets: [{ index: "CHANNEL" }], shouldSkipDiscoveryControl: false }, includeIsDJ: true }
```

A term is trimmed, a leading `#` is dropped, and a term longer than 40 characters is rejected. The app requests at most 10 results.

The app shows the display name, live or offline state, title, game, and viewer count in the channel bar. The query runs independently of playback resolution, so a metadata failure only replaces the info block and never stops the video.

Helix is used for identity and for the picker's Twitch emote sets: validate, `/helix/users` for followed profiles, `/helix/channels/followed` for the list, `/helix/streams` for live state, `/helix/chat/emotes` for the channel's emotes, and `/helix/chat/emotes/user` for the viewer's own. The viewer's own display name and avatar come from the public GQL profile, not a Helix lookup. The playback path never calls Helix. Anonymous Helix calls with the site client id are rejected, so public channel profiles come from GQL, not `/helix/users?login=`.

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
pub fn resolve_quality(channel: &str, saved: Option<&str>) -> Result<Resolved>;
pub fn resolve_backup(channel: &str, player_type: PlayerType, saved: Option<&str>) -> Result<Resolved>;
pub fn resolve_clean(channel: &str, saved: Option<&str>) -> Result<Resolved>;
pub fn stream_metadata(channel: &str) -> Result<StreamMetadata>;
pub struct StreamMetadata { /* channel, exists, live, title, game, viewers */ }
pub fn validate_token(&self, token: &AccessToken) -> Result<TokenValidation>;
pub fn viewer(&self, token: &AccessToken, client_id: &str) -> Result<User>;
pub fn followed_channels(&self, creds: &Credentials) -> Result<Vec<FollowedChannel>>;
pub fn channel_profile(&self, channel: &str) -> Result<ChannelProfile>;
pub fn pick_variant(master: &MasterPlaylist, saved: Option<&str>) -> Option<&Variant>;
pub fn parse_master(text: &str, base: &Url) -> Result<MasterPlaylist>;
pub fn parse_media(text: &str, base: &Url) -> Result<MediaPlaylist>;

// spectate-chat
pub struct ChatConnection { /* connect, try_recv */ }
pub fn parse_line(line: &str) -> ParsedLine;
pub fn resolve(text: &str, native: &[NativeEmote], channel: &EmoteSet, global: &EmoteSet) -> Vec<Fragment>;
impl SevenTv {
    pub fn channel_set(&self, channel_id: &str) -> Result<EmoteSet>;
    pub fn global_set(&self) -> Result<EmoteSet>;
}

// spectate-player
pub trait VideoBackend { /* load, pause, volume, stop, stats */ }
```

Everything above is testable without a network: feed recorded playlist text into the parser and the ad predicate.
