use serde_json::Value;
use spectate_twitch::{AccessToken, CLIENT_ID, Client, Error, GQL_URL, USER_AGENT};

fn live_channels() -> Vec<String> {
    let body = serde_json::json!({
        "query": "query { streams(first: 5) { edges { node { broadcaster { login } } } } }"
    })
    .to_string();

    let text = ureq::post(GQL_URL)
        .header("Client-ID", CLIENT_ID)
        .header("Content-Type", "text/plain; charset=UTF-8")
        .header("User-Agent", USER_AGENT)
        .send(&body)
        .expect("top streams request")
        .body_mut()
        .read_to_string()
        .expect("top streams body");

    let value: Value = serde_json::from_str(&text).expect("top streams json");
    value["data"]["streams"]["edges"]
        .as_array()
        .expect("stream edges")
        .iter()
        .filter_map(|edge| {
            edge["node"]["broadcaster"]["login"]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

#[test]
#[ignore = "network: resolves a live channel through twitch"]
fn resolves_a_live_channel() {
    let channels = live_channels();
    assert!(!channels.is_empty(), "twitch returned no live channels");

    let client = Client::new();
    let channel = &channels[0];
    let resolved = client
        .resolve(channel)
        .unwrap_or_else(|err| panic!("could not resolve {channel}: {err}"));

    println!(
        "{}: {} variants, selected {} at {} kbps",
        resolved.channel,
        resolved.master.variants.len(),
        resolved.selected.id,
        resolved.selected.bitrate_kbps,
    );

    let media = client
        .media_playlist(&resolved.selected.url)
        .unwrap_or_else(|err| panic!("could not fetch media playlist: {err}"));

    println!(
        "{} segments, target {}s, ends with ad: {}",
        media.segments.len(),
        media.target_duration,
        media.ends_with_ad(),
    );
    assert!(!media.segments.is_empty(), "media playlist has no segments");
}

#[test]
#[ignore = "network: lists and resolves a VOD through twitch"]
fn resolves_a_vod() {
    let client = Client::new();
    let vods = client
        .channel_vods("shroud")
        .expect("channel VOD list request");
    assert!(!vods.is_empty(), "shroud returned no VODs");

    let vod = vods
        .iter()
        .find(|vod| !vod.thumbnail_url.contains("404_processing"))
        .unwrap_or(&vods[0]);
    let resolved = client
        .resolve_vod(&vod.id, "shroud", None)
        .unwrap_or_else(|err| panic!("could not resolve VOD {}: {err}", vod.id));

    println!(
        "{}: {}, {} variants, selected {} at {} kbps",
        vod.id,
        vod.title,
        resolved.master.variants.len(),
        resolved.selected.id,
        resolved.selected.bitrate_kbps,
    );

    let media = client
        .media_playlist(&resolved.selected.url)
        .unwrap_or_else(|err| panic!("could not fetch the VOD playlist: {err}"));

    println!("{} VOD segments", media.segments.len());
    assert!(!media.segments.is_empty(), "VOD playlist has no segments");
}

#[test]
#[ignore = "network: loads muted ranges through the VOD seek bar query"]
fn loads_vod_muted_ranges() {
    let client = Client::new();
    let vods = client
        .channel_vods("shroud")
        .expect("channel VOD list request");

    for vod in vods.iter().take(5) {
        let segments = client
            .vod_muted_segments(&vod.id)
            .unwrap_or_else(|err| panic!("could not load muted ranges for {}: {err}", vod.id));
        if !segments.is_empty() {
            println!(
                "{}: {} muted ranges, first at {}s for {}s",
                vod.id,
                segments.len(),
                segments[0].offset,
                segments[0].duration,
            );
            return;
        }
    }

    panic!("no recent shroud VOD exposed a muted range");
}

#[test]
#[ignore = "network: loads a VOD storyboard and one sheet"]
fn loads_a_vod_storyboard() {
    let client = Client::new();
    let vods = client
        .channel_vods("shroud")
        .expect("channel VOD list request");
    let vod = vods
        .iter()
        .find(|vod| !vod.thumbnail_url.contains("404_processing"))
        .unwrap_or(&vods[0]);

    let storyboard = client
        .vod_storyboard(&vod.id)
        .unwrap_or_else(|err| panic!("could not load the storyboard for {}: {err}", vod.id));
    let tile = storyboard.tile_at(0.0).expect("first storyboard tile");
    let sheet = &storyboard.images[tile.image];

    let response = ureq::get(sheet.as_str())
        .header("User-Agent", USER_AGENT)
        .call()
        .expect("storyboard sheet request");
    assert_eq!(response.status().as_u16(), 200);

    println!(
        "{}: {} sheets, {}x{} tiles of {}x{}, every {}s",
        vod.id,
        storyboard.images.len(),
        storyboard.cols,
        storyboard.rows,
        storyboard.tile_width,
        storyboard.tile_height,
        storyboard.interval,
    );
}

#[test]
#[ignore = "network: checks Twitch's token validation error path"]
fn rejects_an_invalid_token() {
    let token = AccessToken::new("spectate-not-a-real-token");
    let err = Client::new()
        .validate_token(&token)
        .expect_err("an invalid token must not validate");

    println!("validation error: {err}");
    assert!(matches!(err, Error::Unauthorized));
}

#[test]
#[ignore = "network: loads public Helix profile data for a channel"]
fn loads_a_channel_profile() {
    let profile = Client::new()
        .channel_profile("zackrawrr")
        .expect("channel profile request");

    println!(
        "{}: partner={}, joined={}, tags={:?}, avatar={}",
        profile.login,
        profile.is_partner(),
        profile.created_at,
        profile.tags,
        !profile.avatar_url.is_empty(),
    );
    assert!(!profile.id.is_empty());
    assert_eq!(profile.login, "zackrawrr");
    assert!(profile.avatar_url.starts_with("https://"));
    assert!(!profile.created_at.is_empty());
}

#[test]
#[ignore = "network: resolves the picture-by-picture preview"]
fn resolves_a_preview_session() {
    let channels = live_channels();
    assert!(!channels.is_empty(), "twitch returned no live channels");

    let client = Client::new();
    let channel = &channels[0];
    let full = client
        .resolve(channel)
        .unwrap_or_else(|err| panic!("could not resolve {channel}: {err}"));
    let preview = client
        .resolve_clean(channel, &full.selected)
        .unwrap_or_else(|err| panic!("could not resolve the preview for {channel}: {err}"));

    println!(
        "{}: full {} at {:?}, preview {} at {:?}",
        preview.channel,
        full.selected.id,
        full.selected.resolution,
        preview.selected.id,
        preview.selected.resolution,
    );

    let media = client
        .media_playlist(&preview.selected.url)
        .unwrap_or_else(|err| panic!("could not fetch the preview playlist: {err}"));

    println!(
        "{} preview segments, ends with ad: {}",
        media.segments.len(),
        media.ends_with_ad(),
    );
    assert!(
        !media.segments.is_empty(),
        "preview playlist has no segments"
    );
}
