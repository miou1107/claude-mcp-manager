// Problem reports from the manager page. The page sends what the person typed; the program adds what
// a maintainer needs to find the cause (versions, operating system, the installed servers and their
// self-check results, the end of the log) and posts it to a relay run by the maintainer, which files
// it as an issue. The relay's address is given at build time (CMM_REPORT_URL) or, for tests, at run
// time; a build without it hides the report button. No account email or sign-in token is sent; the
// address the person types in the form, if any, is the only email that goes with a report.
use crate::{account, config, platform, util};
use serde_json::{json, Value};
use std::time::Duration;

const MAX_MESSAGE: usize = 4000;
const LOG_LINES: usize = 300;
const MAX_LOG_CHARS: usize = 30_000;
// Claude's own log for each installed server: lines kept per server, and characters kept per line.
const CLAUDE_LOG_LINES: usize = 80;
const CLAUDE_LOG_LINE_CHARS: usize = 400;
const MAX_CLAUDE_LOGS_CHARS: usize = 30_000;
// Screenshots the person attached: how many, and the largest one after decoding.
pub const MAX_SHOTS: usize = 3;
const MAX_SHOT_BYTES: usize = 4 * 1024 * 1024;

pub fn report_url() -> Option<String> {
    std::env::var("CMM_REPORT_URL")
        .ok()
        .or_else(|| option_env!("CMM_REPORT_URL").map(String::from))
        .map(|s| s.trim().to_string())
        .filter(|s| {
            s.starts_with("https://")
                || s.starts_with("http://127.0.0.1:")
                || s.starts_with("http://127.0.0.1/")
        })
}

pub fn enabled() -> bool {
    report_url().is_some()
}

// The optional address the person typed in the form, kept as typed (the owner asked for no format
// check on 2026-12-07). Empty means none; anything longer than 254 characters is cut.
pub fn reporter_email(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(254).collect())
}

fn keep_end(s: &str, max: usize) -> String {
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(max)).collect()
}

// A server address can carry a key in its query string or even in its path, and the log and
// self-check text carry folder paths with the user's name. Every string in the report is reduced
// before it leaves: each web address to its scheme and host, the home folder to "~".
fn redact_text(text: &str, homes: &[String]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = ["https://", "http://"]
        .iter()
        .filter_map(|p| rest.find(p))
        .min()
    {
        out.push_str(&rest[..at]);
        let url = &rest[at..];
        let end = url
            .find(|c: char| c.is_whitespace() || "\"'<>()[]{},`".contains(c))
            .unwrap_or(url.len());
        let (whole, after) = url.split_at(end);
        let scheme_len = whole.find("://").map(|i| i + 3).unwrap_or(0);
        let host_end = whole[scheme_len..]
            .find(['/', '?', '#'])
            .map(|i| i + scheme_len)
            .unwrap_or(whole.len());
        out.push_str(&whole[..host_end]);
        if host_end < whole.len() {
            out.push_str("/…");
        }
        rest = after;
    }
    out.push_str(rest);
    for home in homes {
        if !home.is_empty() {
            out = out.replace(home.as_str(), "~");
        }
    }
    out
}

fn redact(v: &mut Value, homes: &[String]) {
    match v {
        Value::String(s) => *s = redact_text(s, homes),
        Value::Array(list) => list.iter_mut().for_each(|x| redact(x, homes)),
        Value::Object(map) => map.values_mut().for_each(|x| redact(x, homes)),
        _ => {}
    }
}

fn home_forms() -> Vec<String> {
    let home = platform::home().to_string_lossy().to_string();
    let mut forms = vec![
        home.clone(),
        home.replace('\\', "/"),
        home.replace('\\', "\\\\"),
    ];
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    forms
}

fn profiles(exe: &std::path::Path) -> Vec<Value> {
    platform::claude_profiles()
        .into_iter()
        .map(|p| {
            // Only the domain of the signed-in account, never the address itself.
            let domain = account::read_account(&p.dir)
                .and_then(|a| a.email.split('@').nth(1).map(String::from))
                .unwrap_or_default();
            match config::read_profile(&p.dir, exe) {
                Ok(d) => json!({ "name": p.name, "accountDomain": domain, "entries": d.entries }),
                Err(e) => json!({ "name": p.name, "accountDomain": domain, "error": e.code }),
            }
        })
        .collect()
}

// Where Claude keeps the logs of a profile: ~/Library/Logs/<profile folder> on macOS, a logs folder
// inside the profile on Windows.
fn claude_log_dir(profile_dir: &std::path::Path) -> std::path::PathBuf {
    if cfg!(target_os = "macos") {
        let name = profile_dir.file_name().map(|n| n.to_os_string()).unwrap_or_else(|| "Claude".into());
        platform::home().join("Library").join("Logs").join(name)
    } else {
        profile_dir.join("logs")
    }
}

// The end of Claude's log for one server: when Claude started it, gave up waiting, or saw it close,
// and what the bridge wrote. Lines that carry the messages themselves ("Message from client/server")
// hold the user's own data, such as tool results, and are left out.
fn claude_server_log(text: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .filter(|l| !l.contains("Message from client") && !l.contains("Message from server"))
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let short: String = l.chars().take(CLAUDE_LOG_LINE_CHARS).collect();
            if short.len() < l.len() { short + "…" } else { short }
        })
        .collect();
    lines[lines.len().saturating_sub(CLAUDE_LOG_LINES)..].join("\n")
}

fn claude_logs(exe: &std::path::Path) -> Vec<Value> {
    let mut out = Vec::new();
    let mut total = 0;
    for p in platform::claude_profiles() {
        let Ok(d) = config::read_profile(&p.dir, exe) else { continue };
        let dir = claude_log_dir(&p.dir);
        for e in d.entries.iter().filter(|e| e.kind == "url") {
            let path = dir.join(format!("mcp-server-{}.log", e.name));
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let log = claude_server_log(&text);
            if log.is_empty() || total + log.len() > MAX_CLAUDE_LOGS_CHARS {
                continue;
            }
            total += log.len();
            out.push(json!({ "profile": p.name, "server": e.name, "log": log }));
        }
    }
    out
}

// The image type, read from the file's first bytes rather than from what the page claims.
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

// Checks the screenshots the page sent (data URLs or plain base64) and returns them as
// `{ "type": "png", "data": "<base64>" }`. Anything that is not a small enough image is refused.
pub fn screenshots(list: Option<&Value>) -> Result<Vec<Value>, &'static str> {
    use base64::Engine;
    let Some(list) = list.filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let items = list.as_array().ok_or("bad_screenshot")?;
    if items.len() > MAX_SHOTS {
        return Err("too_many_screenshots");
    }
    items
        .iter()
        .map(|item| {
            let text = item.as_str().ok_or("bad_screenshot")?;
            let b64 = match text.split_once(";base64,") {
                Some((head, rest)) if head.starts_with("data:") => rest,
                _ => text,
            };
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|_| "bad_screenshot")?;
            if bytes.len() > MAX_SHOT_BYTES {
                return Err("screenshot_too_large");
            }
            let kind = image_type(&bytes).ok_or("bad_screenshot")?;
            Ok(json!({ "type": kind, "data": base64::engine::general_purpose::STANDARD.encode(&bytes) }))
        })
        .collect()
}

pub fn build(message: &str, exe: &std::path::Path, checks: Value) -> Value {
    let message: String = message.trim().chars().take(MAX_MESSAGE).collect();
    let mut report = json!({
        "message": message,
        "app": {
            "version": crate::updater::current_version(&platform::install_dir(), crate::version::VERSION),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "osVersion": platform::os_version(),
        },
        "reportedAt": util::utc_now(),
        "profiles": profiles(exe),
        "checks": checks,
        "log": keep_end(&util::log_tail(LOG_LINES), MAX_LOG_CHARS),
        "claudeLogs": claude_logs(exe),
    });
    redact(&mut report, &home_forms());
    report
}

pub fn send(payload: &Value) -> Result<(), String> {
    let url = report_url().ok_or("not_configured")?;
    // Screenshots can make the report several megabytes; give a slow connection time to upload them.
    let has_shots = payload["screenshots"].as_array().is_some_and(|a| !a.is_empty());
    let resp = util::http_agent(Duration::from_secs(10))
        .post(&url)
        .timeout(Duration::from_secs(if has_shots { 120 } else { 20 }))
        .set("content-type", "application/json")
        .set("x-cmm-version", crate::version::VERSION)
        .send_string(&payload.to_string());
    match resp {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, _)) => Err(format!("relay answered HTTP {code}")),
        Err(e) => Err(format!("relay unreachable: {}", e.kind())),
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    #[test]
    fn reporter_email_is_optional_and_kept_as_typed() {
        assert_eq!(super::reporter_email(None), None);
        assert_eq!(super::reporter_email(Some("  ")), None);
        assert_eq!(super::reporter_email(Some(" a@b.co ")), Some("a@b.co".to_string()));
        assert_eq!(super::reporter_email(Some("o'brien@x")), Some("o'brien@x".to_string()));
        assert_eq!(super::reporter_email(Some(&"信".repeat(300))).map(|s| s.chars().count()), Some(254));
    }

    #[test]
    fn screenshots_are_checked_by_their_bytes() {
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let png = b"\x89PNG\r\n\x1a\nrest";
        let ok = serde_json::json!([format!("data:image/png;base64,{}", b64(png)), b64(b"GIF89a....")]);
        let shots = super::screenshots(Some(&ok)).unwrap();
        assert_eq!(shots.len(), 2);
        assert_eq!(shots[0]["type"], "png");
        assert_eq!(shots[0]["data"], b64(png));
        assert_eq!(shots[1]["type"], "gif");
        assert!(super::screenshots(None).unwrap().is_empty());

        // Text that claims to be a PNG is still text.
        let fake = serde_json::json!([format!("data:image/png;base64,{}", b64(b"hello world"))]);
        assert_eq!(super::screenshots(Some(&fake)), Err("bad_screenshot"));
        let four = serde_json::json!([b64(png), b64(png), b64(png), b64(png)]);
        assert_eq!(super::screenshots(Some(&four)), Err("too_many_screenshots"));
        let mut big = png.to_vec();
        big.resize(4 * 1024 * 1024 + 1, 0);
        assert_eq!(super::screenshots(Some(&serde_json::json!([b64(&big)]))), Err("screenshot_too_large"));
        assert_eq!(super::screenshots(Some(&serde_json::json!(["not base64!"]))), Err("bad_screenshot"));
    }

    #[test]
    fn report_keeps_only_the_host_of_web_addresses_and_hides_the_home_folder() {
        let homes = vec!["/Users/sample".to_string()];
        let mut v = serde_json::json!({
            "entries": [{ "name": "a", "type": "url", "source": "https://mcp.example.com/s/KEY/mcp?api_key=SECRET" }],
            "checks": ["cannot reach server: https://mcp.example.com/mcp?token=SECRET: Connection refused"],
            "log": "installed into /Users/sample/Library/x\nopen https://auth.example.com/authorize?state=abc&resource=https%3A%2F%2Fx"
        });
        super::redact(&mut v, &homes);
        let text = v.to_string();
        assert!(
            !text.contains("SECRET") && !text.contains("KEY") && !text.contains("state=abc"),
            "{text}"
        );
        assert!(!text.contains("/Users/sample"), "{text}");
        assert_eq!(v["entries"][0]["source"], "https://mcp.example.com/…");
        assert!(
            text.contains("https://mcp.example.com/… Connection refused"),
            "{text}"
        );
        assert!(text.contains("~/Library/x"), "{text}");
    }

    #[test]
    fn only_https_or_this_computer_is_accepted_as_the_report_address() {
        for (url, ok) in [
            ("https://relay.example.com/report", true),
            ("http://127.0.0.1:8787/report", true),
            ("http://127.0.0.1.evil.example/report", false),
            ("http://relay.example.com/report", false),
        ] {
            std::env::set_var("CMM_REPORT_URL", url);
            assert_eq!(super::report_url().is_some(), ok, "{url}");
        }
        std::env::remove_var("CMM_REPORT_URL");
    }

    #[test]
    fn claude_server_logs_leave_out_the_messages_themselves() {
        let text = "2026-12-03T08:07:23Z [Sample] [info] Message from client: {\"method\":\"tools/call\",\"params\":{\"q\":\"PRIVATE\"}}\n\
2026-12-03T08:07:24Z [Sample] [info] Message from server: {\"result\":\"PRIVATE\"}\n\
2026-12-03T08:07:25Z [Sample] [error] Couldn't start for Cowork and Code sessions. Error: Request timed out\n\
[claude-mcp-manager bridge] started for mcp.example.com\n";
        let log = super::claude_server_log(text);
        assert!(!log.contains("PRIVATE"), "{log}");
        assert!(log.contains("Request timed out") && log.contains("bridge] started"), "{log}");
        let long = "x".repeat(super::CLAUDE_LOG_LINE_CHARS + 50);
        assert_eq!(super::claude_server_log(&long).chars().count(), super::CLAUDE_LOG_LINE_CHARS + 1);
    }

    use super::keep_end;

    #[test]
    fn long_logs_keep_their_latest_lines() {
        assert_eq!(keep_end("abcdef", 3), "def");
        assert_eq!(keep_end("ab", 3), "ab");
        assert_eq!(keep_end("一二三四", 2), "三四");
    }
}
