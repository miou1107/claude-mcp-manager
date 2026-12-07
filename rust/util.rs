// Small helpers shared by every mode.
use std::io::Write;
use std::path::Path;
use std::process::Command;

// Logs go to stderr (in bridge mode stdout carries JSON-RPC only) and to a log file in the install
// folder, so a problem report can attach what happened even when nobody saw the terminal (on Windows
// the program has no terminal at all).
pub fn log(scope: &str, msg: &str) {
    let _ = writeln!(std::io::stderr(), "[claude-mcp-manager {scope}] {msg}");
    append_log(&format!("{} [{scope}] {msg}", utc_now()));
}

const LOG_MAX_BYTES: u64 = 512 * 1024;

pub fn log_path() -> std::path::PathBuf {
    crate::platform::install_dir().join("logs").join("claude-mcp-manager.log")
}

fn append_log(line: &str) {
    // Unit tests must not write into the real install folder.
    if cfg!(test) {
        return;
    }
    let path = log_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Keep one older file so the log never grows without bound.
    if std::fs::metadata(&path).map(|m| m.len() > LOG_MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&path, path.with_extension("1.log"));
    }
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    // The log can hold sign-in addresses; only the owner may read it.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    if let Ok(mut f) = options.open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

// The last `max_lines` lines of the log (older file first), for a problem report.
pub fn log_tail(max_lines: usize) -> String {
    let path = log_path();
    let mut text = std::fs::read_to_string(path.with_extension("1.log")).unwrap_or_default();
    text.push_str(&std::fs::read_to_string(&path).unwrap_or_default());
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(max_lines)..].join("\n")
}

// Current time as 2026-12-02T08:30:00Z, without a date crate.
pub fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc(secs)
}

pub fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

// Writes a file readable only by the owner where the OS supports it.
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

// Opens a URL in the default browser. Returns false if it could not be launched.
pub fn open_browser(url: &str) -> bool {
    if let Ok(cmd) = std::env::var("CMM_TEST_BROWSER") {
        // Tests point this at a fake browser; the address is passed as its own argument.
        let child = if cfg!(target_os = "windows") {
            crate::platform::hide_window(&mut Command::new("cmd")).args(["/C", &cmd, url]).spawn()
        } else {
            Command::new("sh").args(["-c", &format!("{cmd} \"$1\""), "sh", url]).spawn()
        };
        return child.is_ok();
    }
    let result = if cfg!(target_os = "macos") {
        Command::new("open").arg(url).spawn()
    } else if cfg!(target_os = "windows") {
        Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
    } else {
        Command::new("xdg-open").arg(url).spawn()
    };
    result.is_ok()
}

pub fn sleep_ms(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}

// The form of a server address that sign-ins and Keys are filed under. The bridge connects to the
// parsed address (a bare host gains a "/", the host is lower-cased, ":443" is dropped), so the page
// must file and look them up under that same form.
pub fn canonical_url(url: &str) -> String {
    url::Url::parse(url).map(|u| u.to_string()).unwrap_or_else(|_| url.to_string())
}

// An HTTP agent wired to the OS TLS stack (schannel on Windows, Security.framework on macOS,
// OpenSSL on Linux). ureq's native-tls backend must be attached explicitly.
// `connect` bounds how long we wait to establish the connection; reads are left unbounded so the
// bridge can hold a long-lived Server-Sent-Events stream open. Short calls set their own per-request
// timeout on top of this.
// Every agent connects through route::resolve, which moves to port 8443 when a network blocks 443.
pub fn http_agent(connect: std::time::Duration) -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new().timeout_connect(connect).resolver(crate::route::resolve);
    if let Ok(connector) = native_tls::TlsConnector::new() {
        b = b.tls_connector(std::sync::Arc::new(connector));
    }
    b.build()
}

// The same, but never following a redirect: a Key sent in a header or the address must not reach
// another host that the server redirects to.
pub fn http_agent_no_redirects(connect: std::time::Duration) -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new().timeout_connect(connect).redirects(0).resolver(crate::route::resolve);
    if let Ok(connector) = native_tls::TlsConnector::new() {
        b = b.tls_connector(std::sync::Arc::new(connector));
    }
    b.build()
}

#[cfg(test)]
mod tests {
    use super::format_utc;

    #[test]
    fn server_addresses_are_filed_in_one_form() {
        assert_eq!(super::canonical_url("https://H.example"), "https://h.example/");
        assert_eq!(super::canonical_url("https://h.example:443/mcp"), "https://h.example/mcp");
        assert_eq!(super::canonical_url("https://h.example/mcp"), "https://h.example/mcp");
    }

    #[test]
    fn utc_dates_are_formatted() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_utc(1_796_197_722), "2026-12-02T07:48:42Z");
    }
}
