use std::time::Duration;

use spectate_player::{Mpv, MpvOptions, VideoBackend};
use spectate_twitch::Client;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let channel = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "monstercat".to_string());

    let resolved = Client::new().resolve(&channel)?;
    println!(
        "{}: selected {} at {} kbps",
        resolved.channel, resolved.selected.id, resolved.selected.bitrate_kbps
    );

    let executable =
        std::env::var("SPECTATE_MPV").unwrap_or_else(|_| "tools/mpv/mpv.exe".to_string());
    let mut options = MpvOptions::new(executable);
    options.audio = false;
    options.video = false;

    let mut mpv = Mpv::spawn(options)?;
    mpv.load(&resolved.selected.url, false)?;

    let (events, loaded) = mpv.wait_for_file_loaded(Duration::from_secs(20));
    if !loaded {
        println!("events before the load failed: {events:?}");
        return Err("mpv did not report file-loaded".into());
    }

    std::thread::sleep(Duration::from_secs(3));
    println!("stats: {:?}", mpv.stats());
    mpv.stop()?;

    Ok(())
}
