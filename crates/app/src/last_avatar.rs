//! The remembered account's avatar, kept beside settings.json and auth.bin.
//! It is written once at login and read on a signed-out boot, so the Account
//! row can draw the last avatar without touching the network.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "last-avatar.img";

pub fn path() -> PathBuf {
    spectate_store::config_dir().join(FILE_NAME)
}

pub fn save(bytes: &[u8]) -> io::Result<()> {
    save_to(&path(), bytes)
}

pub fn load() -> Option<Vec<u8>> {
    load_from(&path())
}

pub fn clear() {
    remove_at(&path());
}

fn remove_at(path: &Path) {
    let _ = fs::remove_file(path);
}

/// Write atomically, the same way the sealed login is written: a temp file
/// beside the target is renamed over it, so a crash cannot leave half an image.
pub fn save_to(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the avatar image was empty",
        ));
    }
    if bytes.len() > crate::image_decode::MAX_INPUT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the avatar image is over the size limit",
        ));
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("img.tmp");
    fs::write(&tmp, bytes)?;
    // `rename` replaces the destination, so the old avatar stays until the new
    // one is complete. A refused rename leaves that old avatar in place.
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// A missing, empty, or oversized file is treated as no remembered avatar, so
/// the row falls back to the initial instead of showing a broken image.
pub fn load_from(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    if meta.len() > crate::image_decode::MAX_INPUT_BYTES as u64 {
        return None;
    }

    let bytes = fs::read(path).ok()?;
    (!bytes.is_empty() && bytes.len() <= crate::image_decode::MAX_INPUT_BYTES).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::{load_from, remove_at, save_to};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    const AVATAR: &[u8] = b"\x89PNG\r\n\x1a\nremembered";

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("spectate-last-avatar-{name}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trips_the_avatar_bytes() {
        let dir = temp_dir("round-trip");
        let path = dir.join("last-avatar.img");

        save_to(&path, AVATAR).unwrap();

        assert_eq!(load_from(&path).as_deref(), Some(AVATAR));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_save_keeps_the_old_avatar_and_no_temp_file() {
        let dir = temp_dir("failed-save");
        let path = dir.join("last-avatar.img");
        save_to(&path, AVATAR).unwrap();

        // A read-only destination is refused by `rename` on Windows, which is
        // the failure the delete-then-rename order turned into a lost avatar.
        let writable = fs::metadata(&path).unwrap().permissions();
        let mut readonly = writable.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&path, readonly).unwrap();

        let result = save_to(&path, b"a different image");
        let tmp = path.with_extension("img.tmp");

        fs::set_permissions(&path, writable).unwrap();

        assert!(result.is_err(), "a read-only destination must be refused");
        assert_eq!(load_from(&path).as_deref(), Some(AVATAR));
        assert!(!tmp.exists(), "a failed save must not leave a temp file");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clear_removes_the_file() {
        let dir = temp_dir("clear");
        let path = dir.join("last-avatar.img");
        save_to(&path, AVATAR).unwrap();

        remove_at(&path);

        assert!(!path.exists());
        assert_eq!(load_from(&path), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_file_loads_none() {
        let dir = temp_dir("missing");
        assert_eq!(load_from(&dir.join("last-avatar.img")), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_bytes_are_rejected() {
        let dir = temp_dir("empty");
        let err = save_to(&dir.join("last-avatar.img"), b"").unwrap_err();

        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn oversized_bytes_are_rejected() {
        let dir = temp_dir("oversized");
        let bytes = vec![0u8; crate::image_decode::MAX_INPUT_BYTES + 1];
        let err = save_to(&dir.join("last-avatar.img"), &bytes).unwrap_err();

        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_oversized_file_loads_none() {
        let dir = temp_dir("oversized-file");
        let path = dir.join("last-avatar.img");
        fs::write(&path, vec![0u8; crate::image_decode::MAX_INPUT_BYTES + 1]).unwrap();

        assert_eq!(load_from(&path), None);
        fs::remove_dir_all(&dir).unwrap();
    }
}
