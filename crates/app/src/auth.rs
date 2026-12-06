//! The viewer login, kept out of `settings.json`. The token is sealed with
//! Windows DPAPI for the current user before it reaches disk.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use spectate_twitch::{AccessToken, Error};

/// Whether a failed refresh means the login is actually dead. Only Twitch's
/// own rejection is fatal; a timeout, a 5xx, or a rate limit must keep the
/// saved session so the next attempt can still use the refresh token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshFailure {
    Revoked,
    Transient,
}

pub fn classify_refresh_failure(err: &Error) -> RefreshFailure {
    match err {
        // A 401 from the grant endpoint is a rejection even when the body is
        // not Twitch's usual `invalid_grant` shape. Transport, 5xx, and 429
        // stay retryable.
        Error::Unauthorized | Error::RefreshRejected | Error::Status(401, _) => {
            RefreshFailure::Revoked
        }
        _ => RefreshFailure::Transient,
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StoredAuth {
    pub token: AccessToken,
    pub client_id: String,
    pub user_id: String,
    pub login: String,
    pub display_name: String,
    pub avatar_url: String,
    /// Granted Twitch scopes. Older files without this field load with none,
    /// which keeps chat sending disabled until the viewer logs in again.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Present only for pairing logins; Twitch rotates it on every refresh.
    #[serde(default)]
    pub refresh_token: Option<AccessToken>,
}

impl fmt::Debug for StoredAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredAuth")
            .field("login", &self.login)
            .field("user_id", &self.user_id)
            .finish_non_exhaustive()
    }
}

pub fn auth_path() -> PathBuf {
    spectate_store::config_dir().join("auth.bin")
}

impl StoredAuth {
    pub fn load() -> Option<Self> {
        Self::load_from(&auth_path())
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let sealed = fs::read(path).ok()?;
        let plain = crate::win32::unprotect(&sealed)?;
        let stored: Self = serde_json::from_slice(&plain).ok()?;
        (!stored.token.is_empty()).then_some(stored)
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&auth_path())
    }

    /// Write the sealed login beside the target and rename it over the old
    /// file. `rename` replaces an existing destination on Windows, so there is
    /// no window where the only copy has been deleted.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let plain = serde_json::to_vec(self).map_err(io::Error::other)?;
        let sealed = crate::win32::protect(&plain)
            .ok_or_else(|| io::Error::other("could not encrypt the Twitch login"))?;

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("bin.tmp");
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&sealed)?;
        // A rotated refresh token is the only copy; flush it before the rename
        // so a crash cannot leave an empty auth file behind.
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    }

    pub fn clear() {
        let _ = fs::remove_file(auth_path());
    }

    /// Remove the saved login after Twitch rejects a refresh, unless the file
    /// already holds a rotated pair. Twitch invalidates the refresh token it
    /// replaces, so a rejection for the older token says nothing about the
    /// newer one.
    pub fn clear_rejected(tried: Option<&AccessToken>) {
        Self::clear_rejected_at(&auth_path(), tried);
    }

    fn clear_rejected_at(path: &Path, tried: Option<&AccessToken>) -> bool {
        let rotated = match (tried, Self::load_from(path)) {
            (Some(tried), Some(stored)) => stored
                .refresh_token
                .as_ref()
                .is_some_and(|saved| saved.as_str() != tried.as_str()),
            _ => false,
        };
        if !rotated {
            let _ = fs::remove_file(path);
        }
        rotated
    }
}

#[cfg(test)]
mod tests {
    use super::{RefreshFailure, StoredAuth, classify_refresh_failure};
    use spectate_twitch::{AccessToken, Error};
    use std::fs;
    use std::path::PathBuf;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spectate-auth-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("auth.bin")
    }

    fn stored(token: &str, refresh: Option<&str>) -> StoredAuth {
        StoredAuth {
            token: AccessToken::new(token),
            client_id: "abc123".to_string(),
            user_id: "42".to_string(),
            login: "viewer".to_string(),
            display_name: "Viewer".to_string(),
            avatar_url: "https://example.test/avatar.png".to_string(),
            scopes: vec!["user:read:follows".to_string()],
            refresh_token: refresh.map(AccessToken::new),
        }
    }

    #[test]
    fn old_auth_files_without_scopes_still_load() {
        let text = r#"{
            "token":"access-secret",
            "client_id":"abc123",
            "user_id":"42",
            "login":"viewer",
            "display_name":"Viewer",
            "avatar_url":"https://example.test/avatar.png"
        }"#;

        let stored: StoredAuth = serde_json::from_str(text).unwrap();
        assert!(stored.scopes.is_empty());
        assert_eq!(stored.login, "viewer");
        assert!(!format!("{stored:?}").contains("access-secret"));
    }

    #[test]
    fn only_a_real_rejection_is_a_revocation() {
        assert_eq!(
            classify_refresh_failure(&Error::RefreshRejected),
            RefreshFailure::Revoked
        );
        assert_eq!(
            classify_refresh_failure(&Error::Unauthorized),
            RefreshFailure::Revoked
        );
        assert_eq!(
            classify_refresh_failure(&Error::Http("connection reset".to_string())),
            RefreshFailure::Transient
        );
        assert_eq!(
            classify_refresh_failure(&Error::Status(503, "busy".to_string())),
            RefreshFailure::Transient
        );
        assert_eq!(
            classify_refresh_failure(&Error::Status(429, "slow down".to_string())),
            RefreshFailure::Transient
        );
        assert_eq!(
            classify_refresh_failure(&Error::Status(401, "no".to_string())),
            RefreshFailure::Revoked
        );
    }

    #[test]
    fn a_transport_failure_keeps_the_login_file() {
        let path = temp_path("transport");
        stored("old-token", Some("old-refresh"))
            .save_to(&path)
            .unwrap();
        // The call site passes the refresh token the refresh actually tried.
        let tried = AccessToken::new("old-refresh");

        let failure = classify_refresh_failure(&Error::Http("connection reset".to_string()));
        assert_eq!(failure, RefreshFailure::Transient);
        // The non-modal auth path only clears the file for Revoked.
        if failure == RefreshFailure::Revoked {
            StoredAuth::clear_rejected_at(&path, Some(&tried));
        }
        assert!(
            StoredAuth::load_from(&path).is_some(),
            "a transport error must not erase the saved login"
        );

        let failure = classify_refresh_failure(&Error::RefreshRejected);
        assert_eq!(failure, RefreshFailure::Revoked);
        if failure == RefreshFailure::Revoked {
            StoredAuth::clear_rejected_at(&path, Some(&tried));
        }
        assert!(
            StoredAuth::load_from(&path).is_none(),
            "a real rejection still clears the login"
        );

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    /// A refresh can rotate the pair and save it, then fail on a later step.
    /// A rejection that names the replaced token must leave that pair alone.
    #[test]
    fn a_rejection_for_a_replaced_token_keeps_the_rotated_login() {
        let path = temp_path("rejected-old-token");
        stored("old-token", Some("old-refresh"))
            .save_to(&path)
            .unwrap();
        stored("new-token", Some("new-refresh"))
            .save_to(&path)
            .unwrap();

        let replaced = AccessToken::new("old-refresh");
        assert!(
            StoredAuth::clear_rejected_at(&path, Some(&replaced)),
            "the newer pair stays"
        );
        let kept = StoredAuth::load_from(&path).expect("the rotated login must survive");
        assert_eq!(kept.token.as_str(), "new-token");

        let current = AccessToken::new("new-refresh");
        assert!(!StoredAuth::clear_rejected_at(&path, Some(&current)));
        assert!(
            StoredAuth::load_from(&path).is_none(),
            "a rejection of the current token still clears the login"
        );

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_rotated_login_replaces_the_previous_file() {
        let path = temp_path("rotation");
        stored("old-token", Some("old-refresh"))
            .save_to(&path)
            .unwrap();
        stored("new-token", Some("new-refresh"))
            .save_to(&path)
            .unwrap();

        let loaded = StoredAuth::load_from(&path).expect("the rotated login should load");
        assert_eq!(loaded.token.as_str(), "new-token");
        assert_eq!(
            loaded.refresh_token.as_ref().map(AccessToken::as_str),
            Some("new-refresh")
        );

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
