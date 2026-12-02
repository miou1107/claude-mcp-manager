// Silent self-update from the repository's GitHub Releases. The download must match its SHA-256 in
// the release's SHA256SUMS, and that list must carry a valid Ed25519 signature from the release key,
// before anything is replaced. The install path never changes, so every mcpServers entry stays valid.
use crate::install::{installed_version, newer, record_installed_version, swap_file};
use crate::platform::{install_dir, installed_executable};
use crate::release_key::public_key_bytes;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const REPO: &str = "miou1107/claude-mcp-manager";
const API: &str = "https://api.github.com";
// How often this computer asks GitHub for a newer release. All bridges and the page share one
// record (last-update-check.json), so together they check at most this often.
pub const CHECK_EVERY_MS: u64 = 3600 * 1000;
const LOCK_STALE_MS: u64 = 10 * 60 * 1000;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn agent() -> ureq::Agent {
    crate::util::http_agent(Duration::from_secs(30))
}

pub fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("claude-mcp-manager-win-x64.exe"),
        ("macos", "aarch64") => Some("claude-mcp-manager-mac-arm64.zip"),
        _ => None,
    }
}

fn check_file(dir: &Path) -> PathBuf {
    dir.join("last-update-check.json")
}

pub fn should_check(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(check_file(dir)) else {
        return true;
    };
    let at = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("at").and_then(|x| x.as_u64()))
        .unwrap_or(0);
    now_ms().saturating_sub(at) >= CHECK_EVERY_MS
}

fn mark_checked(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(check_file(dir), serde_json::json!({ "at": now_ms() }).to_string());
}

// A simple cross-process lock: create a file exclusively; break it if it is stale.
fn acquire_lock(dir: &Path) -> Option<PathBuf> {
    let file = dir.join("update.lock");
    let _ = std::fs::create_dir_all(dir);
    if let Ok(meta) = std::fs::metadata(&file) {
        if let Ok(modified) = meta.modified() {
            let age = SystemTime::now().duration_since(modified).unwrap_or_default().as_millis() as u64;
            if age > LOCK_STALE_MS {
                let _ = std::fs::remove_file(&file);
            }
        }
    }
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&file) {
        Ok(_) => Some(file),
        Err(_) => None,
    }
}

// Whole-request limits: a stalled download must fail, not hang the update (and the page's button).
const JSON_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);

fn get_bytes(url: &str) -> Result<Vec<u8>, String> {
    let resp = agent()
        .get(url)
        .timeout(DOWNLOAD_TIMEOUT)
        .set("user-agent", "claude-mcp-manager")
        .set("accept", "*/*")
        .call()
        .map_err(|e| format!("http: {e}"))?;
    let mut buf = Vec::new();
    use std::io::Read;
    resp.into_reader()
        .take(200 * 1024 * 1024)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok(buf)
}

fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let resp = agent()
        .get(url)
        .timeout(JSON_TIMEOUT)
        .set("user-agent", "claude-mcp-manager")
        .set("accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("http: {e}"))?;
    let text = resp.into_string().map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn verify_signature(sums: &[u8], sig_b64: &str) -> bool {
    use base64::Engine;
    let Some(key) = public_key_bytes() else { return false };
    let Ok(vk) = VerifyingKey::from_bytes(&key) else { return false };
    let Ok(sig_bytes) = base64::engine::general_purpose::STANDARD.decode(sig_b64.trim()) else {
        return false;
    };
    let Ok(sig_arr): Result<[u8; 64], _> = sig_bytes.try_into() else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(sums, &sig).is_ok()
}

fn hex_sha256(data: &[u8]) -> String {
    let d = Sha256::digest(data);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

// The version this computer has: the running program's, or a newer one an update already installed
// (the running process keeps its old version until it restarts).
pub fn current_version(dir: &Path, running_version: &str) -> String {
    match installed_version(dir) {
        Some(inst) if newer(&inst, running_version) => inst,
        _ => running_version.to_string(),
    }
}

// Whether the page should offer the update button.
pub fn update_available(current: &str, latest_tag: Option<&str>, platform_supported: bool) -> bool {
    platform_supported && latest_tag.map(|t| newer(t, current)).unwrap_or(false)
}

fn latest_release() -> Result<serde_json::Value, String> {
    get_json(&format!("{API}/repos/{REPO}/releases/latest"))
}

// The tag of the latest published release (drafts are never "latest").
pub fn latest_tag() -> Result<String, String> {
    let release = latest_release()?;
    release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(String::from)
        .ok_or_else(|| "no_tag".to_string())
}

// Checks the latest release and installs it if it is newer and fully verified.
// Returns a short status string for the log ("updated: X.Y.Z" when it installed one).
pub fn check_for_update(running_version: &str) -> String {
    let dir = install_dir();
    let Some(name) = asset_name() else {
        return "unsupported_platform".into();
    };
    // Recorded before asking, so a failed or rate-limited request also waits CHECK_EVERY_MS, and
    // bridges starting together do not all ask at once.
    mark_checked(&dir);
    let release = match latest_release() {
        Ok(r) => r,
        Err(e) => return format!("release_check_failed: {e}"),
    };

    let tag = release.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
    let have = || current_version(&dir, running_version);
    if !newer(tag, &have()) {
        return "up_to_date".into();
    }

    let Some(_lock) = acquire_lock(&dir) else {
        return "locked".into();
    };
    // Release the lock file when done.
    let _guard = LockGuard(dir.join("update.lock"));

    if !newer(tag, &have()) {
        return "up_to_date".into();
    }

    let assets = release.get("assets").and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let find = |n: &str| -> Option<String> {
        assets.iter().find(|a| a.get("name").and_then(|x| x.as_str()) == Some(n)).and_then(|a| {
            a.get("browser_download_url").and_then(|x| x.as_str()).map(String::from)
        })
    };
    let (Some(asset_url), Some(sums_url), Some(sig_url)) =
        (find(name), find("SHA256SUMS"), find("SHA256SUMS.sig"))
    else {
        return "asset_or_signature_missing".into();
    };

    let sums = match get_bytes(&sums_url) {
        Ok(b) => b,
        Err(e) => return format!("sums_download_failed: {e}"),
    };
    let sig = match get_bytes(&sig_url) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => return format!("sig_download_failed: {e}"),
    };
    // Only a checksum list signed with the release key is trusted (a stolen GitHub token cannot sign).
    if !verify_signature(&sums, &sig) {
        return "signature_invalid".into();
    }
    let sum_text = String::from_utf8_lossy(&sums);
    // The signed list names its version, so an old signed release cannot be re-tagged as a new one.
    let signed_version = sum_text
        .lines()
        .find_map(|l| l.strip_prefix("version "))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if signed_version.is_empty() || signed_version != tag.trim_start_matches('v') {
        return "version_mismatch".into();
    }
    let want_hash = sum_text.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let h = it.next()?;
        let n = it.next()?.trim_start_matches('*');
        if n == name {
            Some(h.to_lowercase())
        } else {
            None
        }
    });
    let Some(want_hash) = want_hash else {
        return "checksum_missing".into();
    };

    let data = match get_bytes(&asset_url) {
        Ok(b) => b,
        Err(e) => return format!("download_failed: {e}"),
    };
    if hex_sha256(&data) != want_hash {
        return "checksum_mismatch".into();
    }

    let version = tag.trim_start_matches('v').to_string();
    let work = dir.join("update");
    let _ = std::fs::remove_dir_all(&work);
    if std::fs::create_dir_all(&work).is_err() {
        return "work_dir_failed".into();
    }
    let downloaded = work.join(name);
    if std::fs::write(&downloaded, &data).is_err() {
        return "write_failed".into();
    }

    #[cfg(target_os = "windows")]
    {
        if let Err(e) = swap_file(&downloaded, &installed_executable()) {
            return format!("swap_failed: {e}");
        }
    }
    #[cfg(target_os = "macos")]
    {
        // The macOS asset is a zip of the .app bundle; unpack with the system tool and swap it in.
        let out = work.join("unzipped");
        let status = std::process::Command::new("ditto")
            .args(["-x", "-k", &downloaded.to_string_lossy(), &out.to_string_lossy()])
            .status();
        if !status.map(|s| s.success()).unwrap_or(false) {
            return "unzip_failed".into();
        }
        let app = std::fs::read_dir(&out)
            .ok()
            .and_then(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().map(|x| x == "app").unwrap_or(false)));
        let Some(app) = app else { return "app_missing".into() };
        let bundle = crate::platform::installed_bundle();
        if crate::install::swap_file(&app, &bundle).is_err() {
            return "swap_failed".into();
        }
    }

    let _ = std::fs::remove_dir_all(&work);
    record_installed_version(&dir, &version);
    format!("updated: {version}")
}

struct LockGuard(PathBuf);
impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "cmm-upd-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn current_version_prefers_a_newer_recorded_install() {
        let d = tmp();
        record_installed_version(&d, "0.1.2");
        assert_eq!(current_version(&d, "0.1.1"), "0.1.2");
    }

    #[test]
    fn current_version_ignores_an_older_recorded_install() {
        let d = tmp();
        record_installed_version(&d, "0.1.0");
        assert_eq!(current_version(&d, "0.1.1"), "0.1.1");
    }

    #[test]
    fn current_version_without_a_record_is_the_running_version() {
        assert_eq!(current_version(&tmp(), "0.1.1"), "0.1.1");
    }

    #[test]
    fn checks_again_after_an_hour_not_a_day() {
        let d = tmp();
        assert!(should_check(&d), "no record yet");
        mark_checked(&d);
        assert!(!should_check(&d), "just checked");
        let at = |ago: u64| std::fs::write(check_file(&d), format!("{{\"at\":{}}}", now_ms() - ago)).unwrap();
        at(59 * 60 * 1000);
        assert!(!should_check(&d), "59 minutes ago");
        at(61 * 60 * 1000);
        assert!(should_check(&d), "61 minutes ago");
    }

    #[test]
    fn update_is_offered_only_for_a_newer_release_on_a_supported_platform() {
        assert!(update_available("0.1.1", Some("v0.1.2"), true));
        assert!(!update_available("0.1.2", Some("v0.1.2"), true));
        assert!(!update_available("0.1.3", Some("v0.1.2"), true));
        assert!(!update_available("0.1.1", None, true));
        assert!(!update_available("0.1.1", Some("v0.1.2"), false));
    }
}
