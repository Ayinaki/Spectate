use serde_json::Value;
use spectate_twitch::{CLIENT_ID, Client, GQL_URL, USER_AGENT};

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
