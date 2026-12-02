// Problem reports from the manager page. The page sends what the person typed; the program adds what
// a maintainer needs to find the cause (versions, operating system, the installed servers and their
// self-check results, the end of the log) and posts it to a relay run by the maintainer, which files
// it as an issue. The relay's address is given at build time (CMM_REPORT_URL) or, for tests, at run
// time; a build without it hides the report button. No account email or sign-in token is sent.
use crate::{account, config, platform, util};
use serde_json::{json, Value};
use std::time::Duration;

const MAX_MESSAGE: usize = 4000;
const LOG_LINES: usize = 300;
const MAX_LOG_CHARS: usize = 30_000;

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
        "profiles": profiles(exe),
        "checks": checks,
        "log": keep_end(&util::log_tail(LOG_LINES), MAX_LOG_CHARS),
    });
    redact(&mut report, &home_forms());
    report
}

pub fn send(payload: &Value) -> Result<(), String> {
    let url = report_url().ok_or("not_configured")?;
    let resp = util::http_agent(Duration::from_secs(10))
        .post(&url)
        .timeout(Duration::from_secs(20))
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

    use super::keep_end;

    #[test]
    fn long_logs_keep_their_latest_lines() {
        assert_eq!(keep_end("abcdef", 3), "def");
        assert_eq!(keep_end("ab", 3), "ab");
        assert_eq!(keep_end("一二三四", 2), "三四");
    }
}
