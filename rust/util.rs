// Small helpers shared by every mode.
use std::io::Write;
use std::path::Path;
use std::process::Command;

// Logs go to stderr: in bridge mode stdout carries JSON-RPC only.
pub fn log(scope: &str, msg: &str) {
    let _ = writeln!(std::io::stderr(), "[claude-mcp-manager {scope}] {msg}");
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

// An HTTP agent wired to the OS TLS stack (schannel on Windows, Security.framework on macOS,
// OpenSSL on Linux). ureq's native-tls backend must be attached explicitly.
// `connect` bounds how long we wait to establish the connection; reads are left unbounded so the
// bridge can hold a long-lived Server-Sent-Events stream open. Short calls set their own per-request
// timeout on top of this.
pub fn http_agent(connect: std::time::Duration) -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new().timeout_connect(connect);
    if let Ok(connector) = native_tls::TlsConnector::new() {
        b = b.tls_connector(std::sync::Arc::new(connector));
    }
    b.build()
}
