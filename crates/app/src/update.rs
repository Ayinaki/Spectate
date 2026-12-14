use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const LATEST_RELEASE: &str = "https://api.github.com/repos/Ayinaki/Spectate/releases/latest";
const USER_AGENT: &str = concat!("Spectate/", env!("CARGO_PKG_VERSION"));
const INSTALLER_PREFIX: &str = "Spectate-Setup";

/// A newer release and the installer that should replace this build.
#[derive(Clone, Debug)]
pub struct UpdateInfo {
    pub version: Version,
    installer_url: String,
    checksum: Checksum,
}

/// What the title bar shows for a newer release. Nothing downloads until the
/// viewer asks for it, and a release that is already downloading gives
/// nothing to start, so Continue twice starts one download.
#[derive(Clone, Debug)]
pub enum UpdateState {
    Hidden,
    Available(UpdateInfo),
    Downloading(UpdateInfo),
    Failed(UpdateInfo),
}

impl UpdateState {
    /// Take the release to start, and mark it as downloading in one step.
    pub fn start(&mut self) -> Option<UpdateInfo> {
        let info = match &*self {
            UpdateState::Available(info) | UpdateState::Failed(info) => info.clone(),
            UpdateState::Downloading(_) | UpdateState::Hidden => return None,
        };
        *self = UpdateState::Downloading(info.clone());
        Some(info)
    }

    /// The release the dialog names. Only a release that is waiting to be
    /// installed has one.
    pub fn pending(&self) -> Option<&UpdateInfo> {
        match self {
            UpdateState::Available(info) | UpdateState::Failed(info) => Some(info),
            UpdateState::Downloading(_) | UpdateState::Hidden => None,
        }
    }
}

/// The dialog's two answers. Cancel is the safe one and holds the focus when
/// the dialog opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptAnswer {
    Cancel,
    Continue,
}

/// What a key or a press in the dialog asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptAction {
    None,
    Close,
    Start,
}

/// The dialog between the title bar's Update control and the download. It
/// holds no release and starts nothing: it only reports what the viewer chose,
/// so it can be driven and checked without a window.
#[derive(Clone, Debug)]
pub struct Prompt {
    open: bool,
    answer: PromptAnswer,
}

impl Prompt {
    pub fn new() -> Self {
        Self {
            open: false,
            answer: PromptAnswer::Cancel,
        }
    }

    /// Open on the safe answer, with the update left exactly as it was.
    pub fn open(&mut self) {
        self.open = true;
        self.answer = PromptAnswer::Cancel;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn answer(&self) -> PromptAnswer {
        self.answer
    }

    /// Move the focus between the two answers. There is nothing else in the
    /// dialog, so Tab stays inside it, and with two stops forward and back
    /// land on the same control.
    pub fn step_answer(&mut self) {
        self.answer = match self.answer {
            PromptAnswer::Cancel => PromptAnswer::Continue,
            PromptAnswer::Continue => PromptAnswer::Cancel,
        };
    }

    /// A key while the dialog is open. Enter takes the focused answer, and
    /// Escape takes Cancel, so no key starts an update by accident.
    pub fn on_key(&mut self, key: &str) -> PromptAction {
        if !self.open {
            return PromptAction::None;
        }
        match key {
            "escape" => self.press(PromptAnswer::Cancel),
            "tab" => {
                self.step_answer();
                PromptAction::None
            }
            "enter" => self.press(self.answer),
            _ => PromptAction::None,
        }
    }

    /// A press on one of the two answers. Continue closes the dialog before it
    /// reports Start, so the dialog cannot start twice.
    pub fn press(&mut self, answer: PromptAnswer) -> PromptAction {
        if !self.open {
            return PromptAction::None;
        }
        self.answer = answer;
        self.close();
        match answer {
            PromptAnswer::Cancel => PromptAction::Close,
            PromptAnswer::Continue => PromptAction::Start,
        }
    }
}

impl Default for Prompt {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug)]
enum Checksum {
    Sha256(String),
    /// A published `.sha256` file next to the installer.
    Asset(String),
}

/// Ask GitHub for the latest public release. `None` covers no release and a
/// release that is not newer; network and server errors are returned after one
/// jittered retry so the caller can log them.
pub fn check() -> Result<Option<UpdateInfo>, String> {
    // Debug builds skip the public release feed so a stale dev build does not
    // offer an installed release. The test feed still exercises the updater.
    #[cfg(debug_assertions)]
    let test_feed = std::env::var_os("SPECTATE_UPDATE_FEED");
    #[cfg(not(debug_assertions))]
    let test_feed: Option<std::ffi::OsString> = None;

    #[cfg(debug_assertions)]
    if !release_check_allowed(test_feed.as_deref()) {
        return Ok(None);
    }

    let current = Version::parse(env!("CARGO_PKG_VERSION"))
        .map_err(|err| format!("app version is not semver: {err}"))?;
    with_retry(|| check_once(&current, test_feed.as_deref()))
}

#[cfg(debug_assertions)]
fn release_check_allowed(test_feed: Option<&std::ffi::OsStr>) -> bool {
    test_feed.is_some()
}

fn with_retry<T>(mut attempt: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    match attempt() {
        Ok(value) => Ok(value),
        Err(first) => {
            std::thread::sleep(Duration::from_millis(retry_delay_millis()));
            attempt().map_err(|second| format!("{first}; retry: {second}"))
        }
    }
}

fn check_once(
    current: &Version,
    test_feed: Option<&std::ffi::OsStr>,
) -> Result<Option<UpdateInfo>, String> {
    let agent = agent(Duration::from_secs(20));
    let mut response = agent
        .get(latest_release_url(test_feed))
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|err| format!("update check failed: {err}"))?;

    let status = response.status().as_u16();
    if status == 404 {
        return Ok(None);
    }
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|err| format!("update check body failed: {err}"))?;
    if !(200..300).contains(&status) {
        return Err(format!("update check returned HTTP {status}"));
    }

    let release: Release = serde_json::from_str(&body)
        .map_err(|err| format!("update release did not parse: {err}"))?;
    plan(release, current)
}

fn retry_delay_millis() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos() as u64)
        .unwrap_or(0);
    200 + nanos % 300
}

/// Whether the debug hook was asked for. Only the exact value `1` counts, so an
/// empty or stray variable leaves the app alone.
#[cfg(debug_assertions)]
pub fn preview_requested(value: Option<&str>) -> bool {
    value == Some("1")
}

/// The dialog preview the debug hook shows: the offer is one patch above this
/// build, and the notes range starts one patch below it, so the shipped
/// section for this build is listed in a real changelog shape. Nothing here
/// can download: the update state stays Hidden, so `install_update` returns at
/// once.
#[cfg(debug_assertions)]
pub fn preview_offer() -> (String, String) {
    let current =
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0));
    let from = Version::new(
        current.major,
        current.minor,
        current.patch.saturating_sub(1),
    );
    let offer = Version::new(current.major, current.minor, current.patch + 1);
    (from.to_string(), offer.to_string())
}

/// Whether the Continue button's rect was logged for the open dialog, so a
/// paint pass does not write it again every frame.
#[cfg(debug_assertions)]
static CONTINUE_RECT_LOGGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Forget the last rect, so the next dialog logs its own.
#[cfg(debug_assertions)]
pub fn reset_continue_rect() {
    CONTINUE_RECT_LOGGED.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// Log the Continue button's rect in window pixels, once per dialog. A run
/// with no one at the window reads it and puts the pointer on the middle of
/// that rect.
#[cfg(debug_assertions)]
pub fn log_continue_rect(bounds: gpui::Bounds<gpui::Pixels>) {
    if CONTINUE_RECT_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let x = f32::from(bounds.origin.x).round() as i32;
    let y = f32::from(bounds.origin.y).round() as i32;
    let width = f32::from(bounds.size.width).round() as i32;
    let height = f32::from(bounds.size.height).round() as i32;
    tracing::info!(x, y, width, height, "update continue rect");
}

/// Download the installer to a temporary file and verify its hash before it is
/// ever allowed to run.
pub fn download(info: &UpdateInfo) -> Result<PathBuf, String> {
    let agent = agent(Duration::from_secs(300));
    let expected = expected_checksum(&agent, info)?;
    let path = std::env::temp_dir().join(format!("spectate-update-{}.exe", info.version));

    let mut response = agent
        .get(&info.installer_url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|err| format!("installer download failed: {err}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("installer download returned HTTP {status}"));
    }

    let mut file =
        File::create(&path).map_err(|err| format!("could not create {}: {err}", path.display()))?;
    if let Err(err) = std::io::copy(&mut response.body_mut().as_reader(), &mut file) {
        let _ = fs::remove_file(&path);
        return Err(format!("installer download did not finish: {err}"));
    }
    if let Err(err) = file.flush() {
        let _ = fs::remove_file(&path);
        return Err(format!("installer download did not flush: {err}"));
    }
    drop(file);

    let actual = sha256_file(&path)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        let _ = fs::remove_file(&path);
        return Err("installer checksum did not match the release".to_string());
    }

    Ok(path)
}

/// Start the installer. The caller quits so the executable is no longer in
/// use; Inno Setup replaces it and relaunches the app.
pub fn launch(path: &Path) -> Result<(), String> {
    std::process::Command::new(path)
        .args(["/SILENT", "/CLOSEAPPLICATIONS", "/NORESTART"])
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("could not start the installer: {err}"))
}

fn latest_release_url(_test_feed: Option<&std::ffi::OsStr>) -> String {
    #[cfg(debug_assertions)]
    if let Some(url) = _test_feed {
        return url.to_string_lossy().into_owned();
    }

    LATEST_RELEASE.to_string()
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// The updater runs whatever it downloads, so the release JSON cannot point it
/// at an arbitrary host. GitHub serves the API, the release page, and the
/// redirected asset bodies from these hosts.
fn trusted_update_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    matches!(
        host.as_str(),
        "github.com" | "api.github.com" | "objects.githubusercontent.com" | "githubusercontent.com"
    ) || host.ends_with(".githubusercontent.com")
}

fn plan(release: Release, current: &Version) -> Result<Option<UpdateInfo>, String> {
    let version = Version::parse(release.tag_name.trim().trim_start_matches('v'))
        .map_err(|err| format!("release tag is not a version: {err}"))?;
    if version <= *current {
        return Ok(None);
    }

    let installer = release
        .assets
        .iter()
        .find(|asset| asset.name == format!("{INSTALLER_PREFIX}-{version}.exe"))
        .ok_or_else(|| format!("release {version} has no installer"))?;

    if !trusted_update_url(&installer.browser_download_url) {
        return Err(format!("release {version} has an untrusted installer URL"));
    }

    let checksum = installer
        .digest
        .as_deref()
        .and_then(parse_digest)
        .map(Checksum::Sha256)
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|asset| asset.name == format!("{}.sha256", installer.name))
                .map(|asset| Checksum::Asset(asset.browser_download_url.clone()))
        })
        .ok_or_else(|| format!("release {version} has no installer checksum"))?;

    let checksum = match checksum {
        Checksum::Sha256(hash) => Checksum::Sha256(hash),
        Checksum::Asset(url) if trusted_update_url(&url) => Checksum::Asset(url),
        Checksum::Asset(_) => {
            return Err(format!("release {version} has an untrusted checksum URL"));
        }
    };

    Ok(Some(UpdateInfo {
        version,
        installer_url: installer.browser_download_url.clone(),
        checksum,
    }))
}

fn expected_checksum(agent: &ureq::Agent, info: &UpdateInfo) -> Result<String, String> {
    match &info.checksum {
        Checksum::Sha256(hash) => Ok(hash.clone()),
        Checksum::Asset(url) => {
            let mut response = agent
                .get(url)
                .header("User-Agent", USER_AGENT)
                .call()
                .map_err(|err| format!("checksum download failed: {err}"))?;
            let status = response.status().as_u16();
            let body = response
                .body_mut()
                .read_to_string()
                .map_err(|err| format!("checksum body failed: {err}"))?;
            if !(200..300).contains(&status) {
                return Err(format!("checksum download returned HTTP {status}"));
            }
            parse_sha256(&body).ok_or_else(|| "checksum file is malformed".to_string())
        }
    }
}

fn parse_digest(digest: &str) -> Option<String> {
    parse_sha256(digest.strip_prefix("sha256:")?)
}

fn parse_sha256(text: &str) -> Option<String> {
    let hash = text.split_whitespace().next()?;
    (hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        File::open(path).map_err(|err| format!("could not read {}: {err}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| format!("could not hash {}: {err}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }

    Ok(format!("{:x}", hasher.finalize()))
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str, url: &str, digest: Option<&str>) -> Asset {
        Asset {
            name: name.to_string(),
            browser_download_url: url.to_string(),
            digest: digest.map(str::to_string),
        }
    }

    fn release(tag: &str, assets: Vec<Asset>) -> Release {
        Release {
            tag_name: tag.to_string(),
            assets,
        }
    }

    fn setup_asset() -> Asset {
        asset(
            "Spectate-Setup-0.2.0.exe",
            "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe",
            Some(&digest()),
        )
    }

    fn pending_update() -> UpdateInfo {
        plan(
            release("v0.2.0", vec![setup_asset()]),
            &Version::parse("0.1.0").unwrap(),
        )
        .unwrap()
        .expect("an update")
    }

    fn digest() -> String {
        format!("sha256:{}", "a".repeat(64))
    }

    #[test]
    fn a_newer_release_with_a_digest_is_an_update() {
        let release = release(
            "v0.2.0",
            vec![
                asset(
                    "spectate-v0.2.0-windows-x86_64.zip",
                    "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/spectate-v0.2.0-windows-x86_64.zip",
                    None,
                ),
                asset(
                    "Spectate-Setup-0.2.0.exe",
                    "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe",
                    Some(&digest()),
                ),
            ],
        );

        let info = plan(release, &Version::parse("0.1.0").unwrap())
            .unwrap()
            .expect("an update");
        assert_eq!(info.version, Version::parse("0.2.0").unwrap());
        assert_eq!(
            info.installer_url,
            "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe"
        );
        assert!(matches!(info.checksum, Checksum::Sha256(ref hash) if hash == &"a".repeat(64)));
    }

    #[test]
    fn an_older_or_equal_release_is_not_an_update() {
        let installer = asset(
            "Spectate-Setup-0.1.0.exe",
            "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe",
            Some(&digest()),
        );

        assert!(
            plan(
                release("v0.1.0", vec![installer.clone()]),
                &Version::parse("0.1.0").unwrap()
            )
            .unwrap()
            .is_none()
        );
        assert!(
            plan(
                release("v0.0.9", vec![installer]),
                &Version::parse("0.1.0").unwrap()
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn a_published_checksum_asset_is_used_without_a_digest() {
        let release = release(
            "v0.2.0",
            vec![
                asset(
                    "Spectate-Setup-0.2.0.exe",
                    "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe",
                    None,
                ),
                asset(
                    "Spectate-Setup-0.2.0.exe.sha256",
                    "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe.sha256",
                    None,
                ),
            ],
        );

        let info = plan(release, &Version::parse("0.1.0").unwrap())
            .unwrap()
            .expect("an update");
        assert!(matches!(
            info.checksum,
            Checksum::Asset(ref url) if url == "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe.sha256"
        ));
    }

    #[test]
    fn a_release_without_an_installer_is_an_error() {
        let release = release(
            "v0.2.0",
            vec![asset(
                "spectate-v0.2.0-windows-x86_64.zip",
                "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/spectate-v0.2.0-windows-x86_64.zip",
                None,
            )],
        );

        let err = plan(release, &Version::parse("0.1.0").unwrap()).unwrap_err();
        assert!(err.contains("no installer"));
    }

    #[test]
    fn a_release_without_a_checksum_is_an_error() {
        let release = release(
            "v0.2.0",
            vec![asset(
                "Spectate-Setup-0.2.0.exe",
                "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe",
                None,
            )],
        );

        let err = plan(release, &Version::parse("0.1.0").unwrap()).unwrap_err();
        assert!(err.contains("no installer checksum"));
    }

    #[test]
    fn only_github_https_urls_are_trusted() {
        for url in [
            "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe",
            "https://api.github.com/repos/Ayinaki/Spectate/releases/latest",
            "https://objects.githubusercontent.com/github-production-release-asset/x",
            "https://raw.githubusercontent.com/Ayinaki/Spectate/main/x",
        ] {
            assert!(trusted_update_url(url), "{url}");
        }

        for url in [
            "http://github.com/x",
            "https://localhost/x",
            "https://127.0.0.1/x",
            "https://example.test/x",
            "https://github.com.evil.test/x",
            "https://github.com@evil.test/x",
        ] {
            assert!(!trusted_update_url(url), "{url}");
        }
    }

    #[test]
    fn an_untrusted_installer_url_is_rejected() {
        let release = release(
            "v0.2.0",
            vec![asset(
                "Spectate-Setup-0.2.0.exe",
                "https://example.test/spectate-setup.exe",
                Some(&digest()),
            )],
        );

        let err = plan(release, &Version::parse("0.1.0").unwrap()).unwrap_err();
        assert!(err.contains("untrusted installer URL"), "{err}");
    }

    #[test]
    fn an_untrusted_checksum_url_is_rejected() {
        let release = release(
            "v0.2.0",
            vec![
                asset(
                    "Spectate-Setup-0.2.0.exe",
                    "https://github.com/Ayinaki/Spectate/releases/download/v0.2.0/Spectate-Setup-0.2.0.exe",
                    None,
                ),
                asset(
                    "Spectate-Setup-0.2.0.exe.sha256",
                    "https://example.test/spectate-setup.exe.sha256",
                    None,
                ),
            ],
        );

        let err = plan(release, &Version::parse("0.1.0").unwrap()).unwrap_err();
        assert!(err.contains("untrusted checksum URL"), "{err}");
    }

    #[test]
    fn the_dialog_opens_on_cancel_and_starts_nothing() {
        let mut prompt = Prompt::new();
        prompt.open();
        assert!(prompt.is_open());
        assert_eq!(prompt.answer(), PromptAnswer::Cancel);

        // Enter takes the safe answer, so the update is still waiting.
        assert_eq!(prompt.on_key("enter"), PromptAction::Close);
        assert!(!prompt.is_open());
    }

    #[test]
    fn the_control_opens_the_dialog_and_starts_nothing() {
        let state = UpdateState::Available(pending_update());
        let mut prompt = Prompt::new();
        prompt.open();

        assert!(prompt.is_open());
        assert!(state.pending().is_some());
        assert!(matches!(state, UpdateState::Available(_)));
        assert!(!matches!(state, UpdateState::Downloading(_)));
    }

    #[test]
    fn continue_starts_the_update_exactly_once() {
        let mut state = UpdateState::Available(pending_update());
        let mut prompt = Prompt::new();
        prompt.open();

        prompt.step_answer();
        assert_eq!(prompt.answer(), PromptAnswer::Continue);
        assert_eq!(prompt.on_key("enter"), PromptAction::Start);
        assert!(!prompt.is_open());

        assert!(state.start().is_some());
        assert!(matches!(state, UpdateState::Downloading(_)));
        assert!(state.start().is_none());
    }

    #[test]
    fn cancel_closes_the_dialog_and_starts_nothing() {
        let state = UpdateState::Available(pending_update());
        let mut prompt = Prompt::new();
        prompt.open();

        assert_eq!(prompt.press(PromptAnswer::Cancel), PromptAction::Close);
        assert!(!prompt.is_open());
        assert!(matches!(state, UpdateState::Available(_)));
        assert!(state.pending().is_some());
    }

    #[test]
    fn escape_takes_cancel_and_starts_nothing() {
        let mut prompt = Prompt::new();
        prompt.open();
        prompt.step_answer();
        assert_eq!(prompt.answer(), PromptAnswer::Continue);

        assert_eq!(prompt.on_key("escape"), PromptAction::Close);
        assert!(!prompt.is_open());
    }

    #[test]
    fn tab_stays_between_the_two_answers() {
        let mut prompt = Prompt::new();
        prompt.open();

        prompt.step_answer();
        assert_eq!(prompt.answer(), PromptAnswer::Continue);
        prompt.step_answer();
        assert_eq!(prompt.answer(), PromptAnswer::Cancel);
        prompt.step_answer();
        assert_eq!(prompt.answer(), PromptAnswer::Continue);
    }

    #[test]
    fn a_download_that_failed_can_be_started_again() {
        let mut state = UpdateState::Failed(pending_update());
        assert!(state.start().is_some());
        assert!(state.start().is_none());
    }

    #[test]
    fn sha256_file_hashes_the_bytes() {
        let path =
            std::env::temp_dir().join(format!("spectate-update-test-{}.bin", std::process::id()));
        std::fs::write(&path, b"spectate").unwrap();
        let hash = sha256_file(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            hash,
            "847a77973b7360cbde0d9337dcce82d38b2f4490c874bd76a7be8d2c691d7254"
        );
    }

    #[test]
    fn sha256_text_is_strict() {
        assert_eq!(parse_sha256(&"a".repeat(64)), Some("a".repeat(64)));
        assert_eq!(
            parse_sha256(&format!("{}  Spectate-Setup.exe", "B".repeat(64))),
            Some("b".repeat(64))
        );
        assert_eq!(parse_sha256("not-a-hash"), None);
        assert_eq!(parse_sha256(&"a".repeat(63)), None);
    }

    #[test]
    fn digests_require_the_sha256_prefix() {
        assert_eq!(
            parse_digest(&format!("sha256:{}", "a".repeat(64))),
            Some("a".repeat(64))
        );
        assert_eq!(parse_digest(&format!("sha512:{}", "a".repeat(64))), None);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_preview_offers_one_version_up_and_lists_this_build() {
        let (from, offer) = preview_offer();
        let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        assert_eq!(
            offer,
            Version::new(current.major, current.minor, current.patch + 1).to_string()
        );
        assert_eq!(
            from,
            Version::new(current.major, current.minor, current.patch - 1).to_string()
        );

        let listed: Vec<String> = crate::release_notes::between(&from, &offer)
            .into_iter()
            .map(|section| section.version)
            .collect();
        assert!(
            listed.contains(&env!("CARGO_PKG_VERSION").to_string()),
            "the running build's section is listed: {listed:?}"
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn only_the_value_one_asks_for_the_preview() {
        assert!(preview_requested(Some("1")));
        for value in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some("yes"),
            Some(" 1"),
        ] {
            assert!(!preview_requested(value), "{value:?}");
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn debug_builds_skip_the_release_check_without_a_test_feed() {
        assert!(!release_check_allowed(None));
        assert!(release_check_allowed(Some(std::ffi::OsStr::new(
            "http://127.0.0.1:8000/latest.json"
        ))));
    }

    #[test]
    fn check_retries_once() {
        let mut attempts = 0;
        let started = std::time::Instant::now();
        let result: Result<(), String> = with_retry(|| {
            attempts += 1;
            Err(format!("attempt {attempts}"))
        });
        assert_eq!(attempts, 2);
        assert_eq!(result.unwrap_err(), "attempt 1; retry: attempt 2");
        assert!(started.elapsed() >= Duration::from_millis(200));
    }
}
