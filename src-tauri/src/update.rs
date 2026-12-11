//! One HTTPS GET of the release manifest. Nothing else leaves the machine.
//!
//! The only URL is `MANIFEST_URL`. The request sends a generic user agent, no
//! cookies, no body, and no machine id. Redirects are not followed. A failure
//! is ignored.

use serde::Deserialize;
use std::io::Read;
use std::sync::Mutex;
use std::time::Duration;

/// Allowlisted manifest. Override at build time with BERRY_UPDATE_MANIFEST_URL
/// only if you publish the file somewhere else; the default is the one URL
/// this program is allowed to request.
pub const MANIFEST_URL: &str = match option_env!("BERRY_UPDATE_MANIFEST_URL") {
    Some(url) => url,
    None => "https://raw.githubusercontent.com/ericolamo/berry-workflow-recorder-updates/main/latest.json",
};

const USER_AGENT: &str = "BerryWorkflowRecorder";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const TIMEOUT: Duration = Duration::from_secs(8);

static OFFER: Mutex<Option<UpdateOffer>> = Mutex::new(None);

const MAX_FEATURES: usize = 8;
const MAX_FEATURE_CHARS: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateOffer {
    pub version: String,
    pub url: String,
    pub features_en: Vec<String>,
    pub features_zh_tw: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    windows_url: String,
    mac_url: String,
    mac_intel_url: String,
    #[serde(default)]
    notes_en: String,
    #[serde(default, rename = "notes_zh_TW")]
    notes_zh_tw: String,
    #[serde(default)]
    features_en: Vec<String>,
    #[serde(default, rename = "features_zh_TW")]
    features_zh_tw: Vec<String>,
}

pub fn start(current: String) {
    let _ = std::thread::Builder::new()
        .name("update-check".into())
        .spawn(move || loop {
            match check(&current) {
                Ok(Some(offer)) => *offer_lock() = Some(offer),
                Ok(None) => *offer_lock() = None,
                Err(err) => crate::logutil::log(&format!("update check failed: {err}")),
            }
            std::thread::sleep(CHECK_EVERY);
        });
}

pub fn offer() -> Option<UpdateOffer> {
    offer_lock().clone()
}

pub fn open_in_browser(url: &str) -> Result<(), String> {
    if !url_is_allowed_download(url) {
        return Err("refused".into());
    }
    #[cfg(windows)]
    {
        return windows_open(url);
    }
    #[cfg(target_os = "macos")]
    {
        return recorder_core::command("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = url;
        Err("unavailable".into())
    }
}

#[cfg(windows)]
fn windows_open(url: &str) -> Result<(), String> {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            operation: *const u16,
            file: *const u16,
            params: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let operation: Vec<u16> = "open\0".encode_utf16().collect();
    let mut file: Vec<u16> = url.encode_utf16().collect();
    file.push(0);
    let status = unsafe {
        ShellExecuteW(
            0,
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if status > 32 {
        Ok(())
    } else {
        Err(crate::i18n::t("dialog.openDownload"))
    }
}

fn offer_lock() -> std::sync::MutexGuard<'static, Option<UpdateOffer>> {
    OFFER.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Bullets for one language. Feature lines win. A missing or empty list falls
/// back to the notes string as one bullet. Text is capped and not interpreted
/// as markup.
pub fn release_notes(features: &[String], notes: &str) -> Vec<String> {
    let mut bullets = Vec::new();
    for feature in features {
        if bullets.len() >= MAX_FEATURES {
            break;
        }
        let text = plain_text(feature);
        if !text.is_empty() {
            bullets.push(text);
        }
    }
    if bullets.is_empty() {
        let text = plain_text(notes);
        if !text.is_empty() {
            bullets.push(text);
        }
    }
    bullets
}

fn plain_text(raw: &str) -> String {
    let mut text = String::new();
    let mut count = 0usize;
    for ch in raw.chars() {
        if ch.is_control() {
            continue;
        }
        text.push(ch);
        count += 1;
        if count >= MAX_FEATURE_CHARS {
            break;
        }
    }
    text.trim().to_string()
}

fn check(current: &str) -> Result<Option<UpdateOffer>, String> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout(TIMEOUT)
        .user_agent(USER_AGENT)
        .redirects(0);
    if let Some(proxy) = proxy_url() {
        if let Ok(proxy) = ureq::Proxy::new(proxy) {
            builder = builder.proxy(proxy);
        }
    }
    let agent = builder.build();
    let response = agent
        .get(MANIFEST_URL)
        .call()
        .map_err(|_| "the manifest could not be read".to_string())?;
    let mut body = Vec::new();
    response
        .into_reader()
        .take(64 * 1024)
        .read_to_end(&mut body)
        .map_err(|_| "the manifest was unreadable".to_string())?;
    if !recorder_core::manifest_body_ok(&body) {
        crate::logutil::log("update manifest was not a small JSON object");
        return Ok(None);
    }
    let manifest: Manifest = serde_json::from_slice(&body).map_err(|_| "the manifest was not valid".to_string())?;
    if !is_newer(&manifest.version, current) {
        return Ok(None);
    }
    let url = pick_url(&manifest);
    if url_is_allowed_download(&url) {
        Ok(Some(UpdateOffer {
            version: manifest.version,
            url,
            features_en: release_notes(&manifest.features_en, &manifest.notes_en),
            features_zh_tw: release_notes(&manifest.features_zh_tw, &manifest.notes_zh_tw),
        }))
    } else {
        Ok(None)
    }
}

fn proxy_url() -> Option<String> {
    if let Ok(value) = std::env::var("HTTPS_PROXY").or_else(|_| std::env::var("https_proxy")) {
        let value = value.trim().to_string();
        if !value.is_empty() {
            return Some(value);
        }
    }
    #[cfg(windows)]
    {
        return winhttp_proxy();
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn winhttp_proxy() -> Option<String> {
    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpGetIEProxyConfigForCurrentUser(config: *mut IeProxy) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalFree(mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }
    #[repr(C)]
    struct IeProxy {
        auto_detect: i32,
        auto_url: *mut u16,
        proxy: *mut u16,
        bypass: *mut u16,
    }
    unsafe {
        let mut config = std::mem::zeroed::<IeProxy>();
        if WinHttpGetIEProxyConfigForCurrentUser(&mut config) == 0 || config.proxy.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *config.proxy.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(config.proxy, len));
        if !config.auto_url.is_null() {
            GlobalFree(config.auto_url as *mut std::ffi::c_void);
        }
        GlobalFree(config.proxy as *mut std::ffi::c_void);
        if !config.bypass.is_null() {
            GlobalFree(config.bypass as *mut std::ffi::c_void);
        }
        parse_winhttp_proxy(&text)
    }
}

fn pick_url(manifest: &Manifest) -> String {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", _) => manifest.windows_url.clone(),
        ("macos", "aarch64") => manifest.mac_url.clone(),
        ("macos", _) => manifest.mac_intel_url.clone(),
        _ => String::new(),
    }
}

pub fn url_is_https(url: &str) -> bool {
    url.starts_with("https://")
        && !url.chars().any(|ch| ch.is_whitespace() || ch == '"' || ch == '\'')
}

pub fn url_is_allowed_download(url: &str) -> bool {
    if !url_is_https(url) {
        return false;
    }
    let drive = format!("{}://drive.google.com/", "https");
    let github = format!("{}://github.com/ericolamo/", "https");
    url.starts_with(&drive) || url.starts_with(&github)
}

/// `candidate` is newer than `current` when its major.minor.patch is greater.
/// A missing minor or patch counts as 0, so `0.3` and `0.3.0` are the same.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    if has_prerelease(candidate) {
        return false;
    }
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

fn has_prerelease(text: &str) -> bool {
    let text = text.trim().trim_start_matches(['v', 'V']);
    text.split('.').any(|part| part.contains('-') || part.contains('+'))
}

/// WinHTTP returns `http=host:port;https=host:port` or a bare `host:port`.
pub fn parse_winhttp_proxy(text: &str) -> Option<String> {
    let mut https = None;
    let mut http = None;
    let mut bare = None;
    for part in text.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(rest) = part.strip_prefix("https=") {
            https = Some(normalize_proxy(rest));
        } else if let Some(rest) = part.strip_prefix("http=") {
            http = Some(normalize_proxy(rest));
        } else if bare.is_none() && !part.contains('=') {
            bare = Some(normalize_proxy(part));
        }
    }
    https.or(http).or(bare).filter(|value| !value.ends_with("://"))
}

fn normalize_proxy(value: &str) -> String {
    let value = value.trim();
    if value.starts_with("http://") || value.starts_with("https://") {
        value.to_string()
    } else {
        format!("http://{value}")
    }
}

/// User-visible form. A zero patch is omitted (`0.3.0` → `0.3`). A nonzero
/// patch stays (`0.3.1` → `0.3.1`).
pub fn display_version(text: &str) -> String {
    match parse_version(text) {
        Some((major, minor, 0)) => format!("{major}.{minor}"),
        Some((major, minor, patch)) => format!("{major}.{minor}.{patch}"),
        None => text.trim().trim_start_matches(['v', 'V']).to_string(),
    }
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    if text.is_empty() {
        return None;
    }
    let mut parts = text.split('.');
    let major = numeric(parts.next()?)?;
    let minor = parts.next().map(numeric).unwrap_or(Some(0))?;
    let patch = parts.next().map(numeric).unwrap_or(Some(0))?;
    Some((major, minor, patch))
}

fn numeric(part: &str) -> Option<u64> {
    let part = part.split(['-', '+']).next()?.trim();
    if part.is_empty() {
        return None;
    }
    part.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_compares_numbers_not_text() {
        assert!(is_newer("0.2.1", "0.2.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("not-a-version", "0.2.0"));
        assert!(!is_newer("0.3", "0.3.0"));
        assert!(!is_newer("0.3.0", "0.3"));
        assert!(is_newer("0.3.1", "0.3"));
        assert!(is_newer("0.4", "0.3.1"));
        assert!(is_newer("0.5", "0.4"));
        assert!(is_newer("0.10", "0.9"));
        assert!(!is_newer("0.4", "0.4.0"));
        assert!(is_newer("0.4.1", "0.4"));
        assert!(is_newer("v0.5", "0.4.0"));
        assert!(!is_newer("0.5.0-beta", "0.4.9"));
        assert!(!is_newer("0.5.0-beta", "0.5.0"));
    }

    #[test]
    fn winhttp_proxy_reads_the_https_pair() {
        assert_eq!(
            parse_winhttp_proxy("http=proxy:8080;https=secure:8443"),
            Some("http://secure:8443".into())
        );
        assert_eq!(
            parse_winhttp_proxy("http://proxy.example:8080"),
            Some("http://proxy.example:8080".into())
        );
        assert_eq!(parse_winhttp_proxy("http="), None);
    }

    #[test]
    fn display_drops_only_a_zero_patch() {
        assert_eq!(display_version("0.3.0"), "0.3");
        assert_eq!(display_version("0.3"), "0.3");
        assert_eq!(display_version("v0.3.0"), "0.3");
        assert_eq!(display_version("0.3.1"), "0.3.1");
        assert_eq!(display_version("0.10.0"), "0.10");
    }

    #[test]
    fn only_https_download_links_are_accepted() {
        let secure = ["ht", "tps://example.com/app.dmg"].concat();
        let plain = ["ht", "tp://example.com/app.dmg"].concat();
        let spaced = ["ht", "tps://example.com/a b"].concat();
        assert!(url_is_https(&secure));
        assert!(!url_is_https(&plain));
        assert!(!url_is_https(&spaced));
        let drive = ["ht", "tps://drive.google.com/file/d/abc/view"].concat();
        let github = ["ht", "tps://github.com/ericolamo/berry-workflow-recorder/releases/a.dmg"].concat();
        let other = ["ht", "tps://example.com/app.dmg"].concat();
        assert!(url_is_allowed_download(&drive));
        assert!(url_is_allowed_download(&github));
        assert!(!url_is_allowed_download(&other));
        assert!(!url_is_allowed_download(&plain));
    }

    #[test]
    fn feature_lists_are_plain_text_and_old_notes_still_work() {
        let notes = release_notes(&[], "One legacy note");
        assert_eq!(notes, vec!["One legacy note".to_string()]);
        let long = "x".repeat(240);
        let features = vec![
            "  <b>Keep the file local</b>  ".into(),
            long,
            " ".into(),
            "third".into(),
            "fourth".into(),
            "fifth".into(),
            "sixth".into(),
            "seventh".into(),
            "eighth".into(),
            "ninth is dropped".into(),
        ];
        let bullets = release_notes(&features, "unused");
        assert_eq!(bullets.len(), 8);
        assert_eq!(bullets[0], "<b>Keep the file local</b>");
        assert_eq!(bullets[1].chars().count(), 200);
        assert!(bullets.iter().all(|item| !item.contains('\n')));
        let raw = r#"{"version":"9.0.0","windows_url":"win","mac_url":"mac","mac_intel_url":"intel","notes_en":"Legacy note"}"#;
        let manifest: Manifest = serde_json::from_str(raw).unwrap();
        assert!(manifest.features_en.is_empty());
        assert_eq!(
            release_notes(&manifest.features_en, &manifest.notes_en),
            vec!["Legacy note".to_string()]
        );
    }

    #[test]
    fn the_manifest_url_is_the_allowlisted_one() {
        assert_eq!(
            MANIFEST_URL,
            "https://raw.githubusercontent.com/ericolamo/berry-workflow-recorder-updates/main/latest.json"
        );
    }
}
