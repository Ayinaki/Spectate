//! The viewer login, kept out of `settings.json`. The token is sealed with
//! Windows DPAPI for the current user before it reaches disk.

use std::fmt;
use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use spectate_twitch::AccessToken;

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
        let sealed = fs::read(auth_path()).ok()?;
        let plain = crate::win32::unprotect(&sealed)?;
        let stored: Self = serde_json::from_slice(&plain).ok()?;
        (!stored.token.is_empty()).then_some(stored)
    }

    pub fn save(&self) -> io::Result<()> {
        let plain = serde_json::to_vec(self).map_err(io::Error::other)?;
        let sealed = crate::win32::protect(&plain)
            .ok_or_else(|| io::Error::other("could not encrypt the Twitch login"))?;

        let path = auth_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("bin.tmp");
        fs::write(&tmp, sealed)?;
        if path.exists() {
            fs::remove_file(&path)?;
        }
        fs::rename(&tmp, &path)
    }

    pub fn clear() {
        let _ = fs::remove_file(auth_path());
    }
}

#[cfg(test)]
mod tests {
    use super::StoredAuth;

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
}
