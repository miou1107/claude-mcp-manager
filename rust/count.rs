// Anonymous install count. On the first open of each day the manager tells the maintainer's relay
// that this computer uses it, sending only a random install ID made on the first open, the version
// and the operating system. The relay keeps a hash of the ID and no IP address. Setting CMM_NO_COUNT,
// or putting a file named `no-count` in the install folder, turns it off. A build without a relay
// address sends nothing.
use crate::{platform, report, util};
use serde_json::json;
use std::path::Path;
use std::time::Duration;

const ID_FILE: &str = "install-id";
const MARK_FILE: &str = "last-count";
const OFF_FILE: &str = "no-count";

// The relay's ping address sits next to its report address.
pub fn ping_url(report: &str) -> Option<String> {
    let base = report.trim_end_matches('/').strip_suffix("/report")?;
    Some(format!("{base}/ping"))
}

fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// The ID stored in the install folder, made on first use. None when it cannot be stored, so a
// computer that cannot keep its ID is not counted again as a new one every day.
pub fn install_id(dir: &Path) -> Option<String> {
    let path = dir.join(ID_FILE);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let id = text.trim();
        if valid_id(id) {
            return Some(id.to_string());
        }
    }
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).ok()?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::create_dir_all(dir).ok()?;
    // Two managers opened at once must end up with one ID: only the first may create the file.
    if path.exists() {
        // A damaged file: replace it.
        let _ = std::fs::remove_file(&path);
    }
    use std::io::Write;
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut f) => {
            f.write_all(id.as_bytes()).ok()?;
            Some(id)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let other = std::fs::read_to_string(&path).ok()?;
            let other = other.trim();
            valid_id(other).then(|| other.to_string())
        }
        Err(_) => None,
    }
}

pub fn turned_off(dir: &Path) -> bool {
    std::env::var_os("CMM_NO_COUNT").is_some() || dir.join(OFF_FILE).exists()
}

// True when this computer has not been counted yet on `today` (YYYY-MM-DD, UTC).
pub fn due(dir: &Path, today: &str) -> bool {
    std::fs::read_to_string(dir.join(MARK_FILE))
        .map(|t| t.trim() != today)
        .unwrap_or(true)
}

fn os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

// Runs once when the manager page starts; meant for a background thread.
pub fn run_daily() {
    let dir = platform::install_dir();
    // Test installs are counted only when a test hands over a relay address of its own.
    if std::env::var_os("CMM_TEST_INSTALL_DIR").is_some() && std::env::var_os("CMM_REPORT_URL").is_none() {
        return;
    }
    if turned_off(&dir) {
        return;
    }
    let Some(url) = report::report_url().and_then(|r| ping_url(&r)) else { return };
    let today = util::utc_now()[..10].to_string();
    if !due(&dir, &today) {
        return;
    }
    let Some(id) = install_id(&dir) else { return };
    let body = json!({ "id": id, "version": crate::version::VERSION, "os": os_name() });
    let resp = util::http_agent(Duration::from_secs(10))
        .post(&url)
        .timeout(Duration::from_secs(15))
        .set("content-type", "application/json")
        .set("x-cmm-version", crate::version::VERSION)
        .send_string(&body.to_string());
    match resp {
        Ok(_) => {
            let _ = std::fs::write(dir.join(MARK_FILE), &today);
        }
        Err(ureq::Error::Status(code, _)) => util::log("manager", &format!("install count: relay answered HTTP {code}")),
        Err(e) => util::log("manager", &format!("install count: relay unreachable: {}", e.kind())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let mut b = [0u8; 6];
        getrandom::getrandom(&mut b).unwrap();
        let d = std::env::temp_dir().join(format!("cmm-count-{name}-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ping_address_sits_next_to_the_report_address() {
        assert_eq!(ping_url("https://relay.example.com/cmm-report/report").as_deref(), Some("https://relay.example.com/cmm-report/ping"));
        assert_eq!(ping_url("http://127.0.0.1:8787/report/").as_deref(), Some("http://127.0.0.1:8787/ping"));
        assert_eq!(ping_url("https://relay.example.com/other"), None);
    }

    #[test]
    fn the_install_id_is_made_once_and_kept() {
        let d = temp_dir("id");
        let a = install_id(&d).unwrap();
        assert!(valid_id(&a));
        assert_eq!(install_id(&d).unwrap(), a);
        std::fs::write(d.join(ID_FILE), "not an id").unwrap();
        let b = install_id(&d).unwrap();
        assert!(valid_id(&b) && b != a, "a damaged file gets a fresh ID");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_computer_is_counted_once_a_day() {
        let d = temp_dir("due");
        assert!(due(&d, "2026-12-06"));
        std::fs::write(d.join(MARK_FILE), "2026-12-06").unwrap();
        assert!(!due(&d, "2026-12-06"));
        assert!(due(&d, "2026-12-07"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_no_count_file_turns_it_off() {
        let d = temp_dir("off");
        let before = turned_off(&d);
        std::fs::write(d.join(OFF_FILE), "").unwrap();
        assert!(turned_off(&d));
        assert_eq!(before, std::env::var_os("CMM_NO_COUNT").is_some());
        std::fs::remove_dir_all(&d).ok();
    }
}
