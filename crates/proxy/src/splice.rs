use std::collections::VecDeque;
use std::fmt::Write as _;
use std::time::Duration;

use spectate_twitch::MediaPlaylist;
use url::Url;

/// Never prune the playlist below this many segments.
const MIN_ENTRIES: usize = 3;
/// The tail join keeps this many segments when the sessions cannot be
/// aligned by program date time.
const TAIL_JOIN: usize = 4;
/// A break return jumps to the newest normal segment only when it is further
/// ahead than this. Twitch segments are about 2 s, so a gap of one segment or
/// less is not worth a skip; the reported return gap is 2 to 3 s.
const RETURN_JUMP_THRESHOLD: f64 = 2.0;
/// The shortest DVR window the proxy will keep. A shorter window cannot
/// cover a useful seek back.
pub const WINDOW_MIN: Duration = Duration::from_secs(30);
/// The longest DVR window the proxy will keep, so a stalled poll cannot pin
/// minutes of segments in memory.
pub const WINDOW_MAX: Duration = Duration::from_secs(300);
/// The largest target duration the proxy will render. A live segment lasts
/// seconds; a broken playlist asking for more must not pin the tag at the top
/// of the type.
const TARGET_DURATION_MAX: u32 = 600;

/// Which upstream session a playlist came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The channel's normal session, the one Twitch stitches ads into.
    Normal,
    /// A fresh session whose live tail is clean while the break runs.
    Clean,
}

impl Source {
    fn slot(self) -> usize {
        match self {
            Source::Normal => 0,
            Source::Clean => 1,
        }
    }
}

/// What one upstream poll changed in the synthetic playlist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Append {
    /// Content segments added.
    pub added: usize,
    /// Ad segments skipped.
    pub ads: usize,
    /// Segments left the upstream window before they were seen.
    pub jumped: bool,
    /// A discontinuity was inserted before the first added segment.
    pub spliced: bool,
}

/// What the synthetic playlist currently holds. This is a media sequence
/// range and the total segment duration, not a playback timestamp.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindowInfo {
    /// The oldest media sequence still in the playlist.
    pub start_sequence: Option<u64>,
    /// The newest media sequence still in the playlist.
    pub end_sequence: Option<u64>,
    /// The total duration of the segments in the playlist, in seconds.
    pub seconds: f64,
    /// True when the window holds more than one segment, so a seek back can
    /// land on an earlier one.
    pub seekable: bool,
}

/// Keep the DVR window in the range the proxy can serve and test. The app
/// passes its configured window through this before starting a proxy.
pub fn clamp_window(window: Duration) -> Duration {
    window.clamp(WINDOW_MIN, WINDOW_MAX)
}

/// The `BYTERANGE` attribute on an `#EXT-X-MAP` line: `<length>@<offset>`.
/// An absent offset is zero, as the HLS specification says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub offset: u64,
    pub length: u64,
}

impl ByteRange {
    /// Parse the attribute. A malformed value is declined.
    pub fn parse(text: &str) -> Option<Self> {
        let (length, offset) = match text.split_once('@') {
            Some((length, offset)) => (length, Some(offset)),
            None => (text, None),
        };
        let length = length.trim().parse().ok()?;
        let offset = match offset {
            Some(offset) => offset.trim().parse().ok()?,
            None => 0,
        };

        Some(Self { offset, length })
    }

    /// The bytes this range names in an upstream init section.
    pub fn bytes(self, data: &[u8]) -> Option<&[u8]> {
        let start = usize::try_from(self.offset).ok()?;
        let end = start.checked_add(usize::try_from(self.length).ok()?)?;

        data.get(start..end)
    }
}

/// The synthetic playlist, ready to serve.
#[derive(Debug, Clone, Default)]
pub struct Rendered {
    pub body: String,
    /// Segment ids and the upstream URLs they stand for.
    pub segments: Vec<(u64, Url)>,
    /// Init section ids, the upstream URLs they stand for, and the upstream
    /// byte range each section occupies.
    pub inits: Vec<(u64, Url, Option<ByteRange>)>,
}

#[derive(Debug, Clone, Default)]
struct Cursor {
    /// The newest upstream sequence observed, ads included.
    seen: Option<u64>,
    /// The sequence and path of the last non-empty upstream window. A changed
    /// path at an overlapping sequence, or a start that moves backwards, means
    /// the session renumbered its parts instead of continuing the stream.
    window: Vec<(u64, String)>,
}

fn window_paths(playlist: &MediaPlaylist) -> Vec<(u64, String)> {
    playlist
        .segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let sequence = playlist
                .media_sequence
                .saturating_add(u64::try_from(index).unwrap_or(u64::MAX));
            (sequence, segment.url.path().to_string())
        })
        .collect()
}

fn numbering_changed(previous: &[(u64, String)], playlist: &MediaPlaylist) -> bool {
    if previous.is_empty() || playlist.segments.is_empty() {
        return false;
    }
    if playlist.media_sequence < previous[0].0 {
        return true;
    }
    playlist
        .segments
        .iter()
        .enumerate()
        .any(|(index, segment)| {
            let sequence = playlist
                .media_sequence
                .saturating_add(u64::try_from(index).unwrap_or(u64::MAX));
            previous
                .iter()
                .any(|(seen, path)| *seen == sequence && path != segment.url.path())
        })
}

#[derive(Debug, Clone)]
struct InitMark {
    id: u64,
    url: Url,
    /// The `BYTERANGE` attribute. It selects the bytes the proxy fetches;
    /// the rendered tag omits it because the init URI is already that slice.
    byterange: Option<String>,
}

#[derive(Debug, Clone)]
struct Entry {
    id: u64,
    sequence: u64,
    duration: f32,
    url: Url,
    init: Option<InitMark>,
    /// The segment's start in Unix seconds, when the upstream playlist dated
    /// it. An undated segment writes no program date time tag.
    start: Option<f64>,
    discontinuity: bool,
}

/// One live media playlist built by splicing the normal and clean sessions.
///
/// The splicer does no I/O: every decision is a function of the playlists it
/// is handed. Ad removal, discontinuities, init maps, and the sliding window
/// are tested with recorded Twitch playlists.
pub struct Splicer {
    /// The path prefix every segment and init URI is built from.
    base: String,
    window: Duration,
    /// A live pause holds the window: appends stop pruning until release, so
    /// the segment under the paused playhead stays in the playlist.
    held: bool,
    entries: VecDeque<Entry>,
    cursors: [Cursor; 2],
    active: Option<Source>,
    /// A new session replaced the active one in the same slot.
    switching_in_place: Option<Source>,
    next_id: u64,
    next_init: u64,
    next_sequence: u64,
    media_sequence: u64,
    discontinuity_sequence: u64,
    target_duration: u32,
    /// The last init id, its URI, and its byte range: a changed range on the
    /// same URI is a different init section.
    last_init: Option<(u64, Url, Option<String>)>,
    /// The end of the newest emitted segment, in program date time seconds.
    last_end: Option<f64>,
}

/// The newest content segment to jump to at a break return, and how far
/// ahead of the listener it starts. `join` is the index continuation would
/// use, so a jump never goes backwards and never names the segment the
/// listener would already continue with.
fn return_jump(
    listener_end: Option<f64>,
    playlist: &MediaPlaylist,
    join: usize,
    threshold: f64,
) -> Option<(usize, f64)> {
    let listener_end = listener_end?;
    let (index, start) =
        playlist
            .segments
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, segment)| {
                if segment.is_ad {
                    return None;
                }
                segment.program_date_time.map(|start| (index, start))
            })?;

    if index <= join {
        return None;
    }
    let gap = start - listener_end;

    (gap.is_finite() && gap > threshold).then_some((index, gap))
}

impl Splicer {
    pub fn new(base: impl Into<String>, window: Duration) -> Self {
        Self {
            base: base.into(),
            window,
            held: false,
            entries: VecDeque::new(),
            cursors: [Cursor::default(), Cursor::default()],
            active: None,
            switching_in_place: None,
            next_id: 0,
            next_init: 0,
            next_sequence: 0,
            media_sequence: 0,
            discontinuity_sequence: 0,
            target_duration: 1,
            last_init: None,
            last_end: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Hold or release the window. A hold stops the prune in `append`; the
    /// next append after release trims the playlist back to the window.
    pub fn hold(&mut self, hold: bool) {
        self.held = hold;
    }

    /// The id of the oldest segment still in the window.
    pub fn oldest_id(&self) -> Option<u64> {
        self.entries.front().map(|entry| entry.id)
    }

    /// The sequence range and total duration of the playlist. A caller uses
    /// this to draw a live seek control; `seconds` is the window length, not
    /// a playback position.
    pub fn window_info(&self) -> WindowInfo {
        let start_sequence = self.entries.front().map(|entry| entry.sequence);
        let end_sequence = self.entries.back().map(|entry| entry.sequence);
        let seconds: f64 = self
            .entries
            .iter()
            .map(|entry| f64::from(entry.duration))
            .sum();

        WindowInfo {
            start_sequence,
            end_sequence,
            seconds,
            seekable: self.entries.len() > 1 && seconds > 0.0,
        }
    }

    /// Move a source's cursor over a playlist without adding anything. The
    /// server uses this for the normal list while the clean session plays, so
    /// the exit starts after the ad segments instead of replaying them. Returns
    /// how many ad segments in this playlist are new since the cursor passed,
    /// so the server can report what it refused to hand the player.
    pub fn observe(&mut self, source: Source, playlist: &MediaPlaylist) -> u64 {
        if playlist.segments.is_empty() {
            return 0;
        }
        if numbering_changed(&self.cursors[source.slot()].window, playlist) {
            let slot = source.slot();
            self.cursors[slot].seen = None;
            if self.active == Some(source) {
                self.switching_in_place = Some(source);
            }
        }

        // The sequence range comes from the playlist, so it must not overflow
        // when a body names a value at the end of the u64 range.
        let count = u64::try_from(playlist.segments.len()).unwrap_or(u64::MAX);
        let last = playlist
            .media_sequence
            .saturating_add(count.saturating_sub(1));
        let cursor = &mut self.cursors[source.slot()];
        let previous = cursor.seen;
        let dropped = playlist
            .segments
            .iter()
            .enumerate()
            .filter(|(index, segment)| {
                segment.is_ad
                    && previous.is_none_or(|seen| {
                        playlist
                            .media_sequence
                            .saturating_add(u64::try_from(*index).unwrap_or(u64::MAX))
                            > seen
                    })
            })
            .count();
        cursor.seen = Some(previous.map_or(last, |seen| seen.max(last)));
        cursor.window = window_paths(playlist);

        u64::try_from(dropped).unwrap_or(u64::MAX)
    }

    /// A new session took the place of the active one (a fresh clean list, or
    /// the 360p preview upgraded to full quality). Its media sequence has no
    /// relation to the old one, so its cursor starts over and the next append
    /// is joined by time behind a discontinuity.
    pub fn restart(&mut self, source: Source) {
        self.cursors[source.slot()] = Cursor::default();
        if self.active == Some(source) {
            self.switching_in_place = Some(source);
        }
    }

    /// Add the content segments of one playlist. Ad segments never reach the
    /// synthetic playlist.
    pub fn append(&mut self, source: Source, playlist: &MediaPlaylist) -> Append {
        let mut outcome = Append::default();
        let switching = self.active.is_some() && self.active != Some(source);
        let mut cursor = self.cursors[source.slot()].clone();
        if numbering_changed(&cursor.window, playlist) {
            cursor.seen = None;
            if self.active == Some(source) {
                self.switching_in_place = Some(source);
            }
        }
        let restarting = self.switching_in_place == Some(source);
        let mut jump_to_edge = false;

        let join = if restarting {
            self.join_index(playlist)
        } else {
            match self.active {
                None => 0,
                Some(active) if active == source => match cursor.seen {
                    // Nothing follows the highest sequence, and `seen + 1`
                    // would wrap to zero and replay the whole window.
                    Some(u64::MAX) => playlist.segments.len(),
                    Some(seen) => usize::try_from(
                        seen.saturating_add(1)
                            .saturating_sub(playlist.media_sequence),
                    )
                    .unwrap_or(usize::MAX),
                    None => 0,
                },
                Some(active) => {
                    let by_time = self.join_index(playlist);
                    // A new session must not replay a sequence the previous
                    // one already observed, ads included.
                    let base = match cursor.seen {
                        Some(seen) => {
                            let by_sequence = usize::try_from(
                                seen.saturating_add(1)
                                    .saturating_sub(playlist.media_sequence),
                            )
                            .unwrap_or(usize::MAX);
                            by_time.max(by_sequence)
                        }
                        None => by_time,
                    }
                    .min(playlist.segments.len());

                    // The return from a break is the one switch that must not
                    // keep the listener at the position the clean session has
                    // already passed. Jump to the newest normal segment when
                    // the normal stream has moved ahead of it.
                    if active == Source::Clean && source == Source::Normal {
                        match return_jump(self.last_end, playlist, base, RETURN_JUMP_THRESHOLD) {
                            Some((index, gap)) => {
                                tracing::info!(
                                    from_seconds = self.last_end.unwrap_or(0.0),
                                    to_seconds =
                                        playlist.segments[index].program_date_time.unwrap_or(0.0),
                                    skipped_seconds = gap,
                                    "ad break return jumped to the live edge"
                                );
                                jump_to_edge = true;
                                outcome.jumped = true;
                                index
                            }
                            None => base,
                        }
                    } else {
                        base
                    }
                }
            }
        }
        .min(playlist.segments.len());

        let mut seen = cursor.seen;
        let mut discontinuity = switching || restarting || jump_to_edge;

        for (index, segment) in playlist.segments.iter().enumerate().skip(join) {
            let sequence = playlist
                .media_sequence
                .saturating_add(u64::try_from(index).unwrap_or(u64::MAX));

            // A duration from the playlist can be NaN or negative. Rendering
            // it would hand mpv a playlist it cannot use, so the segment is
            // dropped and the gap becomes a discontinuity.
            if !segment.duration.is_finite() || segment.duration <= 0.0 {
                discontinuity = true;
                continue;
            }

            // A jump forward means segments left the upstream window before
            // they were seen. Never fabricate one; splice at a discontinuity.
            if let Some(last) = seen
                && sequence > last.saturating_add(1)
            {
                outcome.jumped = true;
                discontinuity = true;
            }
            seen = Some(seen.map_or(sequence, |last| last.max(sequence)));

            if segment.discontinuity {
                discontinuity = true;
            }
            if segment.is_ad {
                outcome.ads += 1;
                // The content after a dropped ad is not contiguous with the
                // content before it, so mpv has to see the gap.
                discontinuity = true;
                continue;
            }

            let init = segment.init.as_ref().map(|section| {
                let id = match &self.last_init {
                    Some((id, url, byterange))
                        if *url == section.url && *byterange == section.byterange =>
                    {
                        *id
                    }
                    _ => {
                        let id = self.next_init;
                        self.next_init += 1;
                        self.last_init = Some((id, section.url.clone(), section.byterange.clone()));
                        id
                    }
                };

                InitMark {
                    id,
                    url: section.url.clone(),
                    byterange: section.byterange.clone(),
                }
            });

            if discontinuity {
                outcome.spliced = true;
            }
            self.entries.push_back(Entry {
                id: self.next_id,
                sequence: self.next_sequence,
                duration: segment.duration,
                url: segment.url.clone(),
                init,
                start: segment.program_date_time,
                discontinuity,
            });
            self.next_id += 1;
            self.next_sequence += 1;
            outcome.added += 1;
            discontinuity = false;

            self.last_end = segment
                .program_date_time
                .map(|start| start + f64::from(segment.duration));
        }

        if restarting && outcome.added > 0 {
            self.switching_in_place = None;
        }

        cursor.seen = seen;
        if !playlist.segments.is_empty() {
            cursor.window = window_paths(playlist);
        }
        self.cursors[source.slot()] = cursor;
        self.target_duration = self
            .target_duration
            .max(ceil_duration(playlist.target_duration));

        if outcome.added > 0 {
            self.active = Some(source);
        }

        // While held, the playlist keeps growing past the window, so a paused
        // player can reload it and still find the segment it sits on.
        if !self.held {
            self.prune();
        }
        self.media_sequence = self
            .entries
            .front()
            .map_or(self.next_sequence, |entry| entry.sequence);
        outcome
    }

    /// The first segment of a new session to emit. With program date time on
    /// both sides the splice joins exactly where the emitted content ended;
    /// otherwise it joins at the live edge with a short runway.
    fn join_index(&self, playlist: &MediaPlaylist) -> usize {
        let tail = playlist.segments.len().saturating_sub(TAIL_JOIN);

        let Some(target) = self.last_end else {
            return tail;
        };
        // A playlist with no program date time cannot be aligned by time;
        // fall back to the live edge instead of waiting for a target that
        // will never appear.
        if playlist
            .segments
            .iter()
            .all(|segment| segment.program_date_time.is_none())
        {
            return tail;
        }
        let Some(index) = playlist.segments.iter().position(|segment| {
            segment
                .program_date_time
                .is_some_and(|start| start >= target)
        }) else {
            // The target is not in this window yet. Wait for the next poll
            // instead of jumping backwards into content already played.
            return playlist.segments.len();
        };

        // Repeat the straddling segment when the target falls in its second
        // half, so the splice loses less than one segment of audio.
        if let Some(previous) = index
            .checked_sub(1)
            .and_then(|previous| playlist.segments.get(previous))
            && let Some(start) = previous.program_date_time
            && target - start < f64::from(previous.duration) / 2.0
        {
            return index - 1;
        }

        index
    }

    fn prune(&mut self) {
        let mut total: f64 = self
            .entries
            .iter()
            .map(|entry| f64::from(entry.duration))
            .sum();
        let window = self.window.as_secs_f64();

        while total > window && self.entries.len() > MIN_ENTRIES {
            let Some(entry) = self.entries.pop_front() else {
                break;
            };
            total -= f64::from(entry.duration);
            if entry.discontinuity {
                self.discontinuity_sequence += 1;
            }
        }
    }

    /// The playlist mpv reads. Every URI points back at the proxy, so the
    /// body never carries an upstream address.
    pub fn render(&self) -> Rendered {
        let mut body = String::with_capacity(160 + self.entries.len() * 96);
        body.push_str("#EXTM3U\n");
        // EXT-X-MAP needs version 6; a plain TS stream stays at 3.
        let version = if self.entries.iter().any(|entry| entry.init.is_some()) {
            6
        } else {
            3
        };
        let _ = writeln!(body, "#EXT-X-VERSION:{version}");
        let _ = writeln!(
            body,
            "#EXT-X-TARGETDURATION:{}",
            self.target_duration.max(1)
        );
        let _ = writeln!(body, "#EXT-X-MEDIA-SEQUENCE:{}", self.media_sequence);
        if self.discontinuity_sequence > 0 {
            let _ = writeln!(
                body,
                "#EXT-X-DISCONTINUITY-SEQUENCE:{}",
                self.discontinuity_sequence
            );
        }

        let mut segments = Vec::with_capacity(self.entries.len());
        let mut inits = Vec::new();
        let mut current_init: Option<u64> = None;

        for (index, entry) in self.entries.iter().enumerate() {
            if entry.discontinuity {
                body.push_str("#EXT-X-DISCONTINUITY\n");
            }

            match &entry.init {
                Some(init) if current_init != Some(init.id) => {
                    // The URI below serves only the tagged slice, so the tag
                    // must not repeat BYTERANGE: mpv would range-request the
                    // already sliced body and cut it a second time.
                    let _ = writeln!(body, "#EXT-X-MAP:URI=\"{}/init/{}\"", self.base, init.id);
                    current_init = Some(init.id);
                    inits.push((
                        init.id,
                        init.url.clone(),
                        init.byterange.as_deref().and_then(ByteRange::parse),
                    ));
                }
                Some(_) => {}
                None => current_init = None,
            }

            // Date the window start and each splice. A segment without a
            // Twitch timestamp writes no tag.
            if (index == 0 || entry.discontinuity)
                && let Some(start) = entry.start
                && let Some(stamp) = program_date_time(start)
            {
                let _ = writeln!(body, "#EXT-X-PROGRAM-DATE-TIME:{stamp}");
            }

            let _ = writeln!(body, "#EXTINF:{:.3},", entry.duration);
            let _ = writeln!(body, "{}/seg/{}", self.base, entry.id);
            segments.push((entry.id, entry.url.clone()));
        }

        Rendered {
            body,
            segments,
            inits,
        }
    }
}

fn ceil_duration(duration: f32) -> u32 {
    if !duration.is_finite() || duration <= 0.0 {
        return 1;
    }

    // The cast saturates, but an absurd target duration is still unusable, so
    // it is capped at a value a long segment can reach.
    duration.ceil().clamp(1.0, TARGET_DURATION_MAX as f32) as u32
}

/// Format Unix seconds as the UTC timestamp `#EXT-X-PROGRAM-DATE-TIME` uses.
fn program_date_time(seconds: f64) -> Option<String> {
    if !seconds.is_finite() {
        return None;
    }

    let millis = (seconds * 1000.0).round() as i64;
    let days = millis.div_euclid(86_400_000);
    let day_millis = millis.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);

    Some(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        day_millis / 3_600_000,
        (day_millis / 60_000) % 60,
        (day_millis / 1_000) % 60,
        day_millis % 1_000
    ))
}

/// The civil date for a day count from 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    (year, month, day)
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::time::Duration;

    use spectate_twitch::{MediaPlaylist, Segment, parse_media};
    use url::Url;

    use super::{
        ByteRange, RETURN_JUMP_THRESHOLD, Rendered, Source, Splicer, WINDOW_MAX, WINDOW_MIN,
        clamp_window, return_jump,
    };

    const NORMAL_CONTENT: &str = include_str!("../tests/fixtures/normal-content.m3u8");
    const NORMAL_ADS: &str = include_str!("../tests/fixtures/normal-ads.m3u8");
    const NORMAL_AFTER_BREAK: &str = include_str!("../tests/fixtures/normal-after-break.m3u8");
    const NORMAL_AFTER_BREAK_FAR: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:647
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:10.000Z
#EXTINF:2.000,live
https://video-edge.test/live/647.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:12.000Z
#EXTINF:2.000,live
https://video-edge.test/live/648.ts
"#;
    const NORMAL_MIXED: &str = include_str!("../tests/fixtures/normal-mixed.m3u8");
    const CLEAN: &str = include_str!("../tests/fixtures/clean.m3u8");
    const CLEAN_NEXT: &str = include_str!("../tests/fixtures/clean-next.m3u8");
    const FMP4: &str = include_str!("../tests/fixtures/fmp4.m3u8");

    const EDGE: &str = "https://video-edge.test/live";

    fn media(text: &str) -> spectate_twitch::MediaPlaylist {
        parse_media(text, &Url::parse(EDGE).unwrap()).unwrap()
    }

    fn splicer(window_secs: u64) -> Splicer {
        Splicer::new("/t", Duration::from_secs(window_secs))
    }

    fn has(rendered: &Rendered, needle: &str) -> bool {
        rendered
            .segments
            .iter()
            .any(|(_, url)| url.path().contains(needle))
    }

    fn ad_urls(rendered: &Rendered) -> usize {
        rendered
            .segments
            .iter()
            .filter(|(_, url)| url.path().contains("ad-"))
            .count()
    }

    /// A media playlist of `count` two second segments starting at `sequence`.
    fn window_media(sequence: u64, count: u64) -> MediaPlaylist {
        let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n");
        let _ = writeln!(text, "#EXT-X-MEDIA-SEQUENCE:{sequence}");
        for index in 0..count {
            let id = sequence + index;
            let _ = writeln!(
                text,
                "#EXTINF:2.000,live\nhttps://video-edge.test/live/{id}.ts"
            );
        }
        media(&text)
    }

    #[test]
    fn a_held_window_keeps_the_paused_segment() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &window_media(0, 10));
        splicer.hold(true);
        for sequence in 10..70 {
            splicer.append(Source::Normal, &window_media(sequence, 1));
        }

        assert_eq!(splicer.len(), 70, "the held window keeps every segment");
        assert_eq!(splicer.oldest_id(), Some(0));
        assert!(splicer.render().body.contains("#EXT-X-MEDIA-SEQUENCE:0\n"));
    }

    #[test]
    fn releasing_the_hold_prunes_back_to_the_window() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &window_media(0, 10));
        splicer.hold(true);
        for sequence in 10..70 {
            splicer.append(Source::Normal, &window_media(sequence, 1));
        }
        splicer.hold(false);
        splicer.append(Source::Normal, &window_media(70, 1));

        assert!(
            splicer.window_info().seconds <= 62.0,
            "the window is back to its length"
        );
        assert!(
            splicer.oldest_id().is_some_and(|id| id > 0),
            "the oldest segment was pruned again"
        );
    }

    #[test]
    fn never_appends_an_ad_segment() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));

        let outcome = splicer.append(Source::Normal, &media(NORMAL_ADS));
        let rendered = splicer.render();

        assert_eq!(outcome.added, 0);
        assert_eq!(outcome.ads, 2);
        assert_eq!(ad_urls(&rendered), 0);
        assert_eq!(rendered.body.matches("#EXTINF").count(), 2);
        assert!(has(&rendered, "641.ts"));
        assert!(has(&rendered, "642.ts"));
        assert!(!has(&rendered, "643.ts"));
    }

    #[test]
    fn a_sequence_at_the_end_of_the_range_does_not_overflow() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:18446744073709551615\n#EXTINF:2.000,live\nhttps://video-edge.test/live/1.ts\n";
        let terminal = media(text);
        let mut splicer = splicer(60);

        splicer.append(Source::Normal, &terminal);
        // Both the cursor and the observe path add one past the sequence.
        splicer.observe(Source::Clean, &terminal);
        let outcome = splicer.append(Source::Normal, &terminal);

        assert_eq!(outcome.added, 0, "the same window was added twice");
        assert!(splicer.render().body.contains("#EXT-X-MEDIA-SEQUENCE:"));
    }

    #[test]
    fn a_segment_with_an_unusable_duration_is_dropped() {
        let segment = |duration: f32, name: &str| Segment {
            duration,
            title: "live".to_string(),
            url: Url::parse(&format!("https://video-edge.test/live/{name}")).unwrap(),
            is_ad: false,
            init: None,
            program_date_time: None,
            discontinuity: false,
        };
        let playlist = MediaPlaylist {
            target_duration: 2.0,
            media_sequence: 0,
            segments: vec![segment(2.0, "1.ts"), segment(f32::NAN, "2.ts")],
            has_endlist: false,
        };
        let mut splicer = splicer(60);

        let outcome = splicer.append(Source::Normal, &playlist);
        let rendered = splicer.render();

        assert_eq!(outcome.added, 1, "the usable segment is kept");
        assert!(has(&rendered, "1.ts"));
        assert!(!has(&rendered, "2.ts"), "a NaN duration was rendered");
        assert!(!rendered.body.contains("NaN"));
    }

    #[test]
    fn an_absurd_target_duration_is_capped() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:4000000000\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.000,live\nhttps://video-edge.test/live/1.ts\n";
        let mut splicer = splicer(60);

        splicer.append(Source::Normal, &media(text));

        assert!(
            splicer
                .render()
                .body
                .contains("#EXT-X-TARGETDURATION:600\n"),
            "a broken target duration reached the rendered playlist"
        );
    }

    #[test]
    fn an_init_byte_range_selects_only_its_bytes() {
        let body: Vec<u8> = (0..4096).map(|byte| (byte % 251) as u8).collect();
        let range = ByteRange::parse("720@512").unwrap();

        assert_eq!(
            range,
            ByteRange {
                offset: 512,
                length: 720
            }
        );
        assert_eq!(range.bytes(&body).unwrap().len(), 720);
        assert_eq!(range.bytes(&body).unwrap(), &body[512..1232]);
        assert_eq!(
            ByteRange::parse("720").unwrap(),
            ByteRange {
                offset: 0,
                length: 720
            }
        );
        assert!(ByteRange::parse("720@4096").unwrap().bytes(&body).is_none());
        assert!(ByteRange::parse("nonsense").is_none());
        assert!(ByteRange::parse("-1@0").is_none());
    }

    #[test]
    fn splices_across_an_ad_inside_a_window() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));
        let outcome = splicer.append(Source::Normal, &media(NORMAL_MIXED));
        let rendered = splicer.render();

        assert_eq!(outcome.ads, 1);
        assert!(outcome.spliced, "the content after the ad is a new splice");
        assert_eq!(ad_urls(&rendered), 0);
        assert!(has(&rendered, "643.ts"));
        assert!(has(&rendered, "645.ts"));
        assert!(!has(&rendered, "644.ts"));
        assert_eq!(rendered.body.matches("#EXT-X-DISCONTINUITY\n").count(), 1);

        // The post-ad content must not join across the dropped segment.
        let body = &rendered.body;
        let before = body.find("/seg/2\n").unwrap();
        let gap = body.find("#EXT-X-DISCONTINUITY\n").unwrap();
        let after = body.find("/seg/3\n").unwrap();
        assert!(before < gap, "the ad is dropped after the last content");
        assert!(gap < after, "the splice comes before the post-ad content");
    }

    #[test]
    fn splices_the_clean_session_at_a_discontinuity() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));

        let outcome = splicer.append(Source::Clean, &media(CLEAN));
        let rendered = splicer.render();

        assert_eq!(outcome.added, 2);
        assert!(outcome.spliced);
        assert_eq!(rendered.body.matches("#EXT-X-DISCONTINUITY\n").count(), 1);

        let discontinuity = rendered.body.find("#EXT-X-DISCONTINUITY\n").unwrap();
        let clean = rendered.body.find("/seg/2\n").unwrap();
        assert!(
            discontinuity < clean,
            "the splice comes before the clean list"
        );

        // The emitted content ended at 10:00:04. Clean segment 88 starts at
        // 10:00:02 and is skipped; 89 starts exactly at the target.
        assert!(!has(&rendered, "clean-88.ts"));
        assert!(has(&rendered, "clean-89.ts"));
        assert!(has(&rendered, "clean-90.ts"));
    }

    #[test]
    fn the_window_start_writes_its_program_date_time() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(TIMED_NORMAL));
        let rendered = splicer.render();

        assert!(
            rendered
                .body
                .contains("#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:00.000Z\n")
        );
        assert_eq!(
            rendered.body.matches("#EXT-X-PROGRAM-DATE-TIME:").count(),
            1,
            "only the first segment dates the window"
        );
    }

    #[test]
    fn an_undated_segment_writes_no_program_date_time() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(CLEAN_AGAIN));
        let rendered = splicer.render();

        assert_eq!(rendered.body.matches("#EXTINF").count(), 2);
        assert!(!rendered.body.contains("#EXT-X-PROGRAM-DATE-TIME"));
    }

    #[test]
    fn a_splice_writes_its_own_program_date_time() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(TIMED_NORMAL));
        let outcome = splicer.append(Source::Clean, &media(TIMED_CLEAN));
        assert!(outcome.spliced);

        let rendered = splicer.render();
        assert_eq!(
            rendered.body.matches("#EXT-X-PROGRAM-DATE-TIME:").count(),
            2,
            "the window start and the splice are dated"
        );
        assert!(
            rendered
                .body
                .contains("#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:04.000Z\n")
        );

        let body = &rendered.body;
        let gap = body.find("#EXT-X-DISCONTINUITY\n").unwrap();
        let stamp = body
            .find("#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:04.000Z\n")
            .unwrap();
        let spliced = body.find("/seg/2\n").unwrap();
        assert!(
            gap < stamp && stamp < spliced,
            "the tag dates the first segment after the splice"
        );
    }

    #[test]
    fn continues_a_clean_session_without_duplicates() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));
        splicer.append(Source::Clean, &media(CLEAN));

        let before = splicer.len();
        let repeat = splicer.append(Source::Clean, &media(CLEAN));
        assert_eq!(repeat.added, 0, "the same window adds nothing twice");
        assert_eq!(splicer.len(), before);

        let next = splicer.append(Source::Clean, &media(CLEAN_NEXT));
        assert_eq!(next.added, 2);
        assert!(!next.spliced, "a continuing session needs no discontinuity");
        assert_eq!(
            splicer
                .render()
                .body
                .matches("#EXT-X-DISCONTINUITY\n")
                .count(),
            1
        );
        assert!(has(&splicer.render(), "clean-91.ts"));
        assert!(has(&splicer.render(), "clean-92.ts"));
    }

    #[test]
    fn a_break_return_jumps_only_when_the_new_edge_is_far_enough() {
        let playlist = media(
            r"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:00.000Z
#EXTINF:2.000,live
https://video-edge.test/live/0.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:02.000Z
#EXTINF:2.000,live
https://video-edge.test/live/1.ts
",
        );
        let start = playlist.segments[0].program_date_time.unwrap();
        let newest = playlist.segments[1].program_date_time.unwrap();

        // Above the threshold: jump to the newest segment.
        let jumped = return_jump(Some(newest - 4.0), &playlist, 0, RETURN_JUMP_THRESHOLD)
            .expect("a 4 s gap is worth a jump");
        assert_eq!(jumped.0, 1);
        assert!((jumped.1 - 4.0).abs() < 1e-6);

        // Below it: keep the continuous join.
        assert_eq!(
            return_jump(Some(newest - 1.0), &playlist, 0, RETURN_JUMP_THRESHOLD),
            None
        );

        // Nothing new: the newest segment starts at the listener.
        assert_eq!(
            return_jump(Some(newest), &playlist, 0, RETURN_JUMP_THRESHOLD),
            None
        );

        // Already at the edge: the chosen join is the newest index.
        assert_eq!(
            return_jump(Some(start), &playlist, 1, RETURN_JUMP_THRESHOLD),
            None
        );
    }

    #[test]
    fn the_break_return_jump_skips_to_the_newest_segment() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));
        splicer.observe(Source::Normal, &media(NORMAL_ADS));
        splicer.append(Source::Clean, &media(CLEAN));

        let outcome = splicer.append(Source::Normal, &media(NORMAL_AFTER_BREAK_FAR));
        let rendered = splicer.render();

        assert_eq!(outcome.added, 1, "only the newest normal segment is kept");
        assert!(outcome.jumped, "the skipped content is a jump");
        assert!(has(&rendered, "648.ts"));
        assert!(
            !has(&rendered, "647.ts"),
            "the old return segment is skipped"
        );

        let body = &rendered.body;
        let before = body.find("/seg/3").expect("the clean tail");
        let jump = body.rfind("#EXT-X-DISCONTINUITY").expect("the jump");
        let after = body.find("/seg/4").expect("the newest segment");
        assert!(
            before < jump && jump < after,
            "the discontinuity comes right before the segment the jump keeps"
        );
    }

    #[test]
    fn rejoins_the_normal_list_after_the_break() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));
        splicer.observe(Source::Normal, &media(NORMAL_ADS));
        splicer.append(Source::Clean, &media(CLEAN));

        let outcome = splicer.append(Source::Normal, &media(NORMAL_AFTER_BREAK));
        let rendered = splicer.render();

        assert_eq!(outcome.added, 2);
        assert!(outcome.spliced);
        assert!(has(&rendered, "645.ts"));
        assert!(has(&rendered, "646.ts"));
        assert_eq!(ad_urls(&rendered), 0);
        assert_eq!(rendered.body.matches("#EXT-X-DISCONTINUITY\n").count(), 2);
    }

    #[test]
    fn a_reopened_session_starts_its_own_sequence_cursor() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));
        splicer.append(Source::Clean, &media(CLEAN));

        splicer.restart(Source::Clean);
        let outcome = splicer.append(Source::Clean, &media(CLEAN_AGAIN));
        let rendered = splicer.render();

        assert_eq!(outcome.added, 2, "a fresh session must not be skipped");
        assert!(outcome.spliced, "the new session follows a discontinuity");
        assert!(
            rendered
                .segments
                .iter()
                .any(|(_, url)| url.path().ends_with("clean/2.ts"))
        );
    }

    #[test]
    fn a_restarted_session_waits_for_the_join_instead_of_replaying_its_window() {
        let mut splicer = splicer(60);
        // The normal list ends at 10:00:04; the clean session ends at 10:00:06.
        splicer.append(Source::Normal, &media(TIMED_NORMAL));
        splicer.append(Source::Clean, &media(TIMED_CLEAN));

        // The new session is behind the emitted timeline, so the splice has to
        // wait rather than start at its oldest segment.
        splicer.restart(Source::Clean);
        let waiting = splicer.append(Source::Clean, &media(TIMED_BEHIND));
        assert_eq!(waiting.added, 0);
        assert!(!waiting.spliced);

        // The next poll covers the target; the join starts there, not at the
        // front of the new window.
        let joined = splicer.append(Source::Clean, &media(TIMED_CAUGHT_UP));
        assert_eq!(joined.added, 2);
        assert!(joined.spliced);
        let rendered = splicer.render();
        assert!(
            !rendered
                .segments
                .iter()
                .any(|(_, url)| url.path().ends_with("d/701.ts")),
            "the segment before the join target must not be replayed"
        );
    }

    #[test]
    fn keeps_the_media_sequence_and_a_sticky_target_duration() {
        let mut full = Splicer::new("/t", Duration::from_secs(60));
        full.append(Source::Normal, &media(NORMAL_CONTENT));
        let rendered = full.render();
        assert!(rendered.body.contains("#EXT-X-MEDIA-SEQUENCE:0\n"));
        assert!(rendered.body.contains("#EXT-X-TARGETDURATION:2\n"));
        assert_eq!(rendered.body.matches("#EXTINF").count(), 2);

        // A zero window prunes to the floor, so the sequence advances and the
        // target duration never drops.
        let mut windowed = Splicer::new("/t", Duration::ZERO);
        windowed.append(Source::Normal, &media(NORMAL_LONG));
        let rendered = windowed.render();
        assert_eq!(rendered.body.matches("#EXTINF").count(), 3);
        assert!(rendered.body.contains("#EXT-X-MEDIA-SEQUENCE:2\n"));
        assert!(rendered.body.contains("#EXT-X-TARGETDURATION:2\n"));
    }

    #[test]
    fn advances_the_discontinuity_sequence_when_a_splice_rolls_off() {
        let mut splicer = Splicer::new("/t", Duration::ZERO);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));
        splicer.append(Source::Clean, &media(CLEAN));
        splicer.append(Source::Clean, &media(CLEAN_NEXT));

        let rendered = splicer.render();
        assert!(rendered.body.contains("#EXT-X-DISCONTINUITY-SEQUENCE:1\n"));
        assert!(!rendered.body.contains("#EXT-X-DISCONTINUITY\n"));
        assert!(!has(&rendered, "clean-88.ts"));
        assert!(has(&rendered, "clean-92.ts"));
    }

    /// The playlist mpv holds advances by sequence number. A sequence that
    /// goes backwards, or a sequence that names a different segment than it
    /// did on the previous render, is the classic way an HLS client ends a
    /// live stream with `eof`. The break rejoin and the clean upgrade are the
    /// two paths that could do it, so both run here.
    #[test]
    fn a_rejoin_or_an_upgrade_never_rewinds_a_sequence() {
        let mut splicer = splicer(60);
        let mut last_start = 0;
        let mut last_end = 0;

        let mut check = |splicer: &Splicer| {
            let window = splicer.window_info();
            let rendered = splicer.render();
            let start = window
                .start_sequence
                .expect("a rendered window has a sequence");
            let end = window
                .end_sequence
                .expect("a rendered window has a sequence");
            assert!(start >= last_start, "the start sequence went backwards");
            assert!(end >= last_end, "the end sequence went backwards");
            assert!(
                rendered
                    .body
                    .contains(&format!("#EXT-X-MEDIA-SEQUENCE:{start}\n")),
                "the body names the start sequence the window reports"
            );
            // The render numbers segments by id, and ids advance with
            // sequences, so the first URI has to carry the start sequence.
            let first = rendered
                .segments
                .first()
                .map(|(id, _)| *id)
                .unwrap_or(start);
            assert_eq!(first, start);
            let ordered = rendered
                .segments
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0);
            assert!(ordered, "segment ids render in order");
            last_start = start;
            last_end = end;
        };

        splicer.append(Source::Normal, &media(NORMAL_CONTENT));
        check(&splicer);

        // The break: the normal list goes to ads and the clean session splices
        // in behind a discontinuity.
        splicer.observe(Source::Normal, &media(NORMAL_ADS));
        splicer.append(Source::Clean, &media(CLEAN));
        check(&splicer);

        splicer.append(Source::Clean, &media(CLEAN_NEXT));
        check(&splicer);

        // The rejoin, after the normal cursor has moved through the break.
        splicer.append(Source::Normal, &media(NORMAL_AFTER_BREAK));
        check(&splicer);

        // The clean upgrade: a new session replaces the active one in place.
        splicer.restart(Source::Clean);
        splicer.append(Source::Clean, &media(CLEAN_AGAIN));
        check(&splicer);
    }

    #[test]
    fn a_part_numbering_reset_restarts_the_window() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &window_media(100, 4));

        let outcome = splicer.append(Source::Normal, &window_media(0, 4));
        let rendered = splicer.render();

        assert_eq!(outcome.added, 4, "the renumbered window was skipped");
        assert!(outcome.spliced, "a numbering reset is a new splice");
        assert_eq!(rendered.body.matches("#EXT-X-DISCONTINUITY\n").count(), 1);
        for id in 0..=3 {
            assert!(has(&rendered, &format!("/live/{id}.ts")));
        }
    }

    #[test]
    fn a_changed_url_at_an_overlapping_sequence_restarts_the_window() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &window_media(10, 4));
        let renumbered = media(
            "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:12\n\
#EXTINF:2.000,live\nhttps://video-edge.test/live/new-12.ts\n\
#EXTINF:2.000,live\nhttps://video-edge.test/live/new-13.ts\n\
#EXTINF:2.000,live\nhttps://video-edge.test/live/new-14.ts\n\
#EXTINF:2.000,live\nhttps://video-edge.test/live/new-15.ts\n",
        );

        let outcome = splicer.append(Source::Normal, &renumbered);
        let rendered = splicer.render();

        assert_eq!(outcome.added, 4, "the changed window was skipped");
        assert!(outcome.spliced);
        for id in 12..=15 {
            assert!(has(&rendered, &format!("new-{id}.ts")));
        }
    }

    #[test]
    fn jumps_over_missing_segments_with_a_discontinuity() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));
        let outcome = splicer.append(Source::Normal, &media(NORMAL_GAP));

        let rendered = splicer.render();
        assert!(outcome.jumped);
        assert!(outcome.spliced);
        assert!(has(&rendered, "655.ts"));
        for sequence in 643..=654 {
            assert!(
                !has(&rendered, &format!("/{sequence}.ts")),
                "segment {sequence} was never seen and must not be fabricated"
            );
        }
    }

    #[test]
    fn keeps_init_maps_and_repeats_them_when_they_change() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(FMP4));
        let rendered = splicer.render();

        assert!(rendered.body.contains("#EXT-X-VERSION:6\n"));
        assert_eq!(rendered.body.matches("#EXT-X-MAP:").count(), 1);
        assert!(rendered.body.contains("#EXT-X-MAP:URI=\"/t/init/0\""));
        assert!(!rendered.body.contains("BYTERANGE"));
        assert!(rendered.body.contains("/t/seg/0"));
        assert_eq!(rendered.inits.len(), 1);
        assert_eq!(
            rendered.inits[0].2,
            Some(ByteRange {
                offset: 0,
                length: 720
            })
        );
        assert_eq!(rendered.segments.len(), 2);

        splicer.append(Source::Normal, &media(FMP4_CHANGED));
        let rendered = splicer.render();
        assert_eq!(rendered.body.matches("#EXT-X-MAP:").count(), 2);
        assert!(rendered.body.contains("/t/init/1"));
    }

    #[test]
    fn a_changed_init_byte_range_repeats_the_map() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(FMP4_RANGE_CHANGED));
        let rendered = splicer.render();

        assert_eq!(rendered.body.matches("#EXT-X-MAP:").count(), 2);
        assert!(!rendered.body.contains("BYTERANGE"));
        assert!(rendered.body.contains("/t/init/0"));
        assert!(rendered.body.contains("/t/init/1"));
        assert_eq!(rendered.inits.len(), 2);
        assert_eq!(
            rendered.inits[0].2,
            Some(ByteRange {
                offset: 0,
                length: 720
            })
        );
        assert_eq!(
            rendered.inits[1].2,
            Some(ByteRange {
                offset: 720,
                length: 720
            })
        );
    }

    #[test]
    fn the_body_never_carries_an_upstream_url() {
        let mut splicer = Splicer::new("/t", Duration::ZERO);
        splicer.append(Source::Normal, &media(FMP4));
        splicer.append(Source::Normal, &media(NORMAL_ADS));
        splicer.append(Source::Clean, &media(CLEAN));

        let rendered = splicer.render();
        assert!(!rendered.body.contains("https://"));
        assert!(!rendered.body.contains("http://"));
        assert!(!rendered.body.contains("video-edge.test"));
    }

    #[test]
    fn a_fresh_playlist_starts_with_the_whole_window() {
        let mut splicer = splicer(60);
        splicer.append(Source::Normal, &media(NORMAL_CONTENT));

        let rendered = splicer.render();
        assert_eq!(rendered.body.matches("#EXTINF").count(), 2);
        assert_eq!(rendered.body.matches("#EXT-X-DISCONTINUITY").count(), 0);
    }

    #[test]
    fn clamps_the_dvr_window_to_a_servable_range() {
        assert_eq!(clamp_window(Duration::ZERO), WINDOW_MIN);
        assert_eq!(clamp_window(Duration::from_secs(10)), WINDOW_MIN);
        assert_eq!(
            clamp_window(Duration::from_secs(120)),
            Duration::from_secs(120)
        );
        assert_eq!(clamp_window(Duration::from_secs(3_600)), WINDOW_MAX);
    }

    #[test]
    fn trimming_keeps_the_window_and_reports_it() {
        let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n");
        for index in 0..20 {
            let _ = writeln!(
                text,
                "#EXTINF:2.000,live\nhttps://video-edge.test/w/{index}.ts"
            );
        }

        let mut splicer = Splicer::new("/t", Duration::from_secs(30));
        splicer.append(Source::Normal, &media(&text));
        let rendered = splicer.render();
        let window = splicer.window_info();

        assert_eq!(rendered.body.matches("#EXTINF").count(), 15);
        assert!(rendered.body.contains("#EXT-X-MEDIA-SEQUENCE:5\n"));
        assert_eq!(splicer.len(), 15);
        assert_eq!(window.start_sequence, Some(5));
        assert_eq!(window.end_sequence, Some(19));
        assert!((window.seconds - 30.0).abs() < 1e-6);
        assert!(window.seekable);
    }

    #[test]
    fn a_fresh_window_is_not_seekable() {
        let splicer = Splicer::new("/t", Duration::from_secs(60));
        let window = splicer.window_info();

        assert_eq!(window.start_sequence, None);
        assert_eq!(window.end_sequence, None);
        assert_eq!(window.seconds, 0.0);
        assert!(!window.seekable);
    }

    const TIMED_NORMAL: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:10
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:00.000Z
#EXTINF:2.000,live
https://video-edge.test/n/10.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:02.000Z
#EXTINF:2.000,live
https://video-edge.test/n/11.ts
"#;

    const TIMED_CLEAN: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:500
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:00.000Z
#EXTINF:2.000,live
https://video-edge.test/c/500.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:02.000Z
#EXTINF:2.000,live
https://video-edge.test/c/501.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:04.000Z
#EXTINF:2.000,live
https://video-edge.test/c/502.ts
"#;

    const TIMED_BEHIND: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:700
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:02.000Z
#EXTINF:2.000,live
https://video-edge.test/d/700.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:04.000Z
#EXTINF:2.000,live
https://video-edge.test/d/701.ts
"#;

    const TIMED_CAUGHT_UP: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:701
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:04.000Z
#EXTINF:2.000,live
https://video-edge.test/d/701.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:06.000Z
#EXTINF:2.000,live
https://video-edge.test/d/702.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:08.000Z
#EXTINF:2.000,live
https://video-edge.test/d/703.ts
"#;

    const CLEAN_AGAIN: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:1
#EXTINF:2.000,live
https://video-edge.test/clean/1.ts
#EXTINF:2.000,live
https://video-edge.test/clean/2.ts
"#;

    const NORMAL_LONG: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:700
#EXTINF:2.000,live
https://video-edge.test/live/700.ts
#EXTINF:2.000,live
https://video-edge.test/live/701.ts
#EXTINF:2.000,live
https://video-edge.test/live/702.ts
#EXTINF:2.000,live
https://video-edge.test/live/703.ts
#EXTINF:2.000,live
https://video-edge.test/live/704.ts
"#;

    const NORMAL_GAP: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:655
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:24.000Z
#EXTINF:2.000,live
https://video-edge.test/live/655.ts
#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:26.000Z
#EXTINF:2.000,live
https://video-edge.test/live/656.ts
"#;

    const FMP4_CHANGED: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:7
#EXT-X-MAP:URI="init-2.mp4"
#EXTINF:2.000,live
https://video-edge.test/live/7.m4s
"#;

    const FMP4_RANGE_CHANGED: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:9
#EXT-X-MAP:URI="init.mp4",BYTERANGE="720@0"
#EXTINF:2.000,live
https://video-edge.test/live/9.m4s
#EXT-X-MAP:URI="init.mp4",BYTERANGE="720@720"
#EXTINF:2.000,live
https://video-edge.test/live/10.m4s
"#;
}
