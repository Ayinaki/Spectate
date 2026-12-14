//! Chat emote images kept on disk between sessions, keyed by 7TV emote id.
//! A channel the viewer opened before draws its emotes from these bytes, so no
//! download stands between the message and its image. Only the download is
//! stored. The decoder still runs on every use, so a stored GIF decodes the
//! same way a fresh one does.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::SystemTime;

const DIR_NAME: &str = "emote-cache";
/// The folder stops at this size. One emote is up to the decoder's input cap,
/// and a viewer visits many channels, so an unbounded folder would grow with
/// every visit.
const MAX_DIR_BYTES: u64 = 256 * 1024 * 1024;
/// The longest 7TV object id this cache accepts.
const ID_LEN: usize = 26;

/// The prune walks the whole folder, so it runs once per run. A walk on every
/// save would cost more than the space it recovers.
static PRUNE: Once = Once::new();

pub fn dir() -> PathBuf {
    spectate_store::config_dir().join(DIR_NAME)
}

pub fn load(id: &str) -> Option<Vec<u8>> {
    load_from(&dir(), id)
}

/// Keep one emote's bytes on disk. The folder is pruned before the first write
/// of the run, so the cap holds even after a long run.
pub fn save(id: &str, bytes: &[u8]) -> io::Result<()> {
    let root = dir();
    PRUNE.call_once(|| {
        prune_at(&root, MAX_DIR_BYTES);
    });
    save_to(&root, id, bytes)
}

pub fn remove(id: &str) {
    remove_from(&dir(), id);
}

fn remove_from(root: &Path, id: &str) {
    if !valid_id(id) {
        return;
    }
    let _ = fs::remove_file(file_path(root, id));
}

/// The emote id in a chat image URL, or None for another source's URL. The id
/// names the file, so anything that is not a plain 7TV or Twitch id is refused
/// here and never reaches a path. A Twitch id is all digits, so the two hosts
/// cannot name the same file.
pub fn cache_id(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("//"))?;
    if let Some(rest) = rest.strip_prefix("cdn.7tv.app/emote/") {
        let (id, file) = rest.split_once('/')?;
        if file.is_empty() || !valid_id(id) {
            return None;
        }
        return Some(id);
    }
    let rest = rest.strip_prefix("static-cdn.jtvnw.net/emoticons/v2/")?;
    let (id, file) = rest.split_once('/')?;
    if file.is_empty()
        || id.is_empty()
        || id.len() > ID_LEN
        || !id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some(id)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= ID_LEN
        && id
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

fn file_path(root: &Path, id: &str) -> PathBuf {
    root.join(format!("{id}.img"))
}

/// A missing, empty, or oversized file is treated as no stored emote, so the
/// caller downloads the image again instead of failing it.
fn load_from(root: &Path, id: &str) -> Option<Vec<u8>> {
    if !valid_id(id) {
        return None;
    }
    let path = file_path(root, id);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    if meta.len() > crate::image_decode::MAX_INPUT_BYTES as u64 {
        return None;
    }

    let bytes = fs::read(&path).ok()?;
    (!bytes.is_empty() && bytes.len() <= crate::image_decode::MAX_INPUT_BYTES).then_some(bytes)
}

/// Write atomically, the same way the login and the remembered avatar are
/// written: a temp file beside the target is renamed over it, so a crash
/// cannot leave half an image under a good name.
fn save_to(root: &Path, id: &str, bytes: &[u8]) -> io::Result<()> {
    if !valid_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the emote id is not a 7TV id",
        ));
    }
    if bytes.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the emote image was empty",
        ));
    }
    if bytes.len() > crate::image_decode::MAX_INPUT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the emote image is over the size limit",
        ));
    }

    fs::create_dir_all(root)?;
    let path = file_path(root, id);
    let tmp = path.with_extension("img.tmp");
    fs::write(&tmp, bytes)?;
    if let Err(err) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Delete the least recently written files until the folder fits `cap`.
/// The newest files stay, because they belong to the emotes a viewer used
/// most recently. Returns how many files it removed.
fn prune_at(dir: &Path, cap: u64) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut files: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        total = total.saturating_add(meta.len());
        files.push((modified, entry.path(), meta.len()));
    }
    if total <= cap {
        return 0;
    }

    files.sort_by_key(|(modified, _, _)| *modified);
    let mut removed = 0;
    for (_, path, len) in files {
        if total <= cap {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::{cache_id, load_from, prune_at, remove_from, save_to};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const EMOTE: &[u8] = b"GIF89a a stored emote";

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("spectate-emote-cache-{name}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_modified(path: &Path, seconds: u64) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        let at = UNIX_EPOCH + Duration::from_secs(seconds);
        file.set_times(fs::FileTimes::new().set_modified(at))
            .unwrap();
    }

    #[test]
    fn reads_the_id_from_a_seven_tv_url() {
        let id = "01F6MQ33FJ0000000000000000";
        assert_eq!(
            cache_id(&format!("https://cdn.7tv.app/emote/{id}/2x.gif")),
            Some(id)
        );
        assert_eq!(
            cache_id(&format!("//cdn.7tv.app/emote/{id}/1x.webp")),
            Some(id)
        );
    }

    #[test]
    fn reads_the_id_from_a_twitch_url() {
        assert_eq!(
            cache_id("https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0"),
            Some("25")
        );
        assert_eq!(
            cache_id("https://static-cdn.jtvnw.net/emoticons/v2/304590227/default/dark/2.0"),
            Some("304590227")
        );
    }

    #[test]
    fn refuses_a_url_without_a_seven_tv_id() {
        for url in [
            "https://static-cdn.jtvnw.net/emoticons/v2/abc/default/dark/2.0",
            "https://cdn.frankerfacez.com/emote/12345/2",
            "https://cdn.7tv.app/ZOOM:card",
            "https://cdn.7tv.app/emote//2x.gif",
            "https://cdn.7tv.app/emote/01abc/2x.gif",
            "https://cdn.7tv.app/emote/01ABC",
            "https://cdn.7tv.app/emote/01ABC/",
            "https://example.com/emote/01ABC/2x.gif",
            "https://static-cdn.jtvnw.net/emoticons/v2//default/dark/2.0",
            "https://static-cdn.jtvnw.net/emoticons/v2/25",
        ] {
            assert_eq!(cache_id(url), None, "{url}");
        }
    }

    #[test]
    fn round_trips_the_emote_bytes() {
        let dir = temp_dir("round-trip");

        save_to(&dir, "01ABC", EMOTE).unwrap();

        assert_eq!(load_from(&dir, "01ABC").as_deref(), Some(EMOTE));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bad_id_is_refused_on_both_paths() {
        let dir = temp_dir("bad-id");

        assert!(save_to(&dir, "01abc", EMOTE).is_err());
        assert_eq!(load_from(&dir, "01abc"), None);
        assert!(!dir.join("01abc.img").exists());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_or_empty_file_loads_none() {
        let dir = temp_dir("empty");

        assert_eq!(load_from(&dir, "01ABC"), None);
        fs::write(dir.join("01ABC.img"), b"").unwrap();
        assert_eq!(load_from(&dir, "01ABC"), None);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_and_oversized_bytes_are_rejected() {
        let dir = temp_dir("rejected");
        let oversized = vec![0u8; crate::image_decode::MAX_INPUT_BYTES + 1];

        let empty = save_to(&dir, "01ABC", b"").unwrap_err();
        let huge = save_to(&dir, "01ABC", &oversized).unwrap_err();

        assert_eq!(empty.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(huge.kind(), std::io::ErrorKind::InvalidInput);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_oversized_file_loads_none() {
        let dir = temp_dir("oversized-file");
        let oversized = vec![0u8; crate::image_decode::MAX_INPUT_BYTES + 1];
        fs::write(dir.join("01ABC.img"), oversized).unwrap();

        assert_eq!(load_from(&dir, "01ABC"), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prune_removes_the_oldest_files_until_the_folder_fits() {
        let dir = temp_dir("prune");
        for (id, seconds) in [("01AAA", 100), ("01BBB", 200), ("01CCC", 300)] {
            let path = dir.join(format!("{id}.img"));
            fs::write(&path, b"four").unwrap();
            set_modified(&path, seconds);
        }

        // Twelve bytes over a cap of eight removes the oldest file only.
        let removed = prune_at(&dir, 8);

        assert_eq!(removed, 1);
        assert!(!dir.join("01AAA.img").exists(), "the oldest file goes");
        assert!(dir.join("01BBB.img").exists());
        assert!(dir.join("01CCC.img").exists());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prune_keeps_every_file_under_the_cap() {
        let dir = temp_dir("under-cap");
        fs::write(dir.join("01AAA.img"), b"four").unwrap();
        fs::write(dir.join("01BBB.img"), b"four").unwrap();

        assert_eq!(prune_at(&dir, 8), 0);
        assert!(dir.join("01AAA.img").exists());
        assert!(dir.join("01BBB.img").exists());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_refused_stored_emote_is_dropped() {
        let dir = temp_dir("refused");
        // Bytes the decoder cannot read would fail on every later run.
        save_to(&dir, "01ABC", b"not an image").unwrap();
        let bytes = load_from(&dir, "01ABC").unwrap();
        assert!(crate::image_decode::decode_image_with_dimension(&bytes, 1024).is_err());

        remove_from(&dir, "01ABC");

        assert_eq!(load_from(&dir, "01ABC"), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn remove_ignores_a_bad_id_and_a_missing_file() {
        let dir = temp_dir("remove");
        save_to(&dir, "01ABC", EMOTE).unwrap();

        remove_from(&dir, "../01ABC");
        assert!(
            dir.join("01ABC.img").exists(),
            "a bad id never reaches a path"
        );

        remove_from(&dir, "01ABC");
        assert!(!dir.join("01ABC.img").exists());
        // A second remove of the same file is not an error.
        remove_from(&dir, "01ABC");

        fs::remove_dir_all(&dir).unwrap();
    }
}
