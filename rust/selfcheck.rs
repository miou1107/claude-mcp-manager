// After installing or adding a server, confirm the setup actually works: the installed program is in
// place, the config this machine's Claude reads holds the entry, and each remote URL either connects
// or clearly needs a sign-in. Results are shown in the manager page so people know it took effect.
use crate::apikey::KeySpec;
use crate::oauth::OAuth;
use crate::version::VERSION;
use serde::Serialize;
use serde_json::json;
use std::path::Path;
use std::time::Duration;

#[derive(Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub status: String,
    // What the page shows: "ok", "signed_in", "needs_signin", "needs_key", "key_invalid" or "error".
    pub state: &'static str,
}

pub(crate) fn state_of(ok: bool, status: &str) -> &'static str {
    if !ok {
        "error"
    } else if status.starts_with("needs sign-in") {
        "needs_signin"
    } else if status.starts_with("signed in") {
        "signed_in"
    } else if status.starts_with("needs a Key") {
        "needs_key"
    } else if status.starts_with("Key refused") {
        "key_invalid"
    } else {
        "ok"
    }
}

// Renew a sign-in this long before it runs out when the page checks it, so the next time Claude uses
// the server it is still signed in.
const RENEW_MARGIN: Duration = Duration::from_secs(30 * 60);

fn send_initialize(url: &str, token: Option<&str>) -> Result<ureq::Response, ureq::Error> {
    send_initialize_with(url, |req| match token {
        Some(tok) => req.set("authorization", &format!("Bearer {tok}")),
        None => req,
    })
}

// What a server says to an API key: it works, it was refused, or the server could not be asked.
pub enum KeyAnswer {
    Works,
    Refused,
    Unreachable(String),
}

pub fn try_key(url: &str, spec: &KeySpec, key: &str) -> KeyAnswer {
    let target = spec.url(url, key);
    match send_initialize_request(&target, false, |req| spec.apply(req, key)) {
        Ok(resp) if (200..300).contains(&resp.status()) => KeyAnswer::Works,
        Ok(resp) => KeyAnswer::Unreachable(format!("server returned HTTP {}", resp.status())),
        Err(ureq::Error::Status(401 | 403, _)) => KeyAnswer::Refused,
        // Some servers (GitHub among them) answer a Key that is not even shaped like one with 400.
        // If the same request without the Key is turned away for lack of one, the Key was the problem.
        Err(ureq::Error::Status(400, _)) => match send_initialize_with(url, |req| req) {
            Err(ureq::Error::Status(401 | 403, _)) => KeyAnswer::Refused,
            _ => KeyAnswer::Unreachable("server returned HTTP 400".into()),
        },
        Err(ureq::Error::Status(code, _)) => KeyAnswer::Unreachable(format!("server returned HTTP {code}")),
        Err(ureq::Error::Transport(t)) => KeyAnswer::Unreachable(format!("cannot reach server: {}", t.kind())),
    }
}

fn probe_key(url: &str, spec: &KeySpec, profile: Option<&str>) -> (bool, String) {
    let Some(key) = crate::apikey::get(profile, url) else {
        return (true, "needs a Key".into());
    };
    match try_key(url, spec, &key) {
        KeyAnswer::Works => (true, "connected".into()),
        KeyAnswer::Refused => (true, "Key refused by the server".into()),
        KeyAnswer::Unreachable(r) => (false, r),
    }
}

fn send_initialize_with(url: &str, auth: impl FnOnce(ureq::Request) -> ureq::Request) -> Result<ureq::Response, ureq::Error> {
    send_initialize_request(url, true, auth)
}

// A request that carries a Key never follows a redirect, so the Key cannot reach another host.
fn send_initialize_request(url: &str, follow: bool, auth: impl FnOnce(ureq::Request) -> ureq::Request) -> Result<ureq::Response, ureq::Error> {
    let agent = if follow {
        crate::util::http_agent(Duration::from_secs(15))
    } else {
        crate::util::http_agent_no_redirects(Duration::from_secs(15))
    };
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "claude-mcp-manager-selfcheck", "version": VERSION }
        }
    })
    .to_string();
    let req = agent
        .post(url)
        .timeout(Duration::from_secs(15))
        .set("content-type", "application/json")
        .set("accept", "application/json, text/event-stream");
    auth(req).send_string(&body)
}

fn probe(url: &str, profile: Option<&str>, install_dir: &Path) -> (bool, String) {
    let oauth = OAuth::new(url, profile, install_dir);
    // Renew a sign-in that is about to run out, without the browser.
    if oauth.due(RENEW_MARGIN) {
        let old = oauth.access_token();
        let _ = oauth.renew(None, old.as_deref());
    }
    let mut token = oauth.access_token();
    let mut result = send_initialize(url, token.as_deref());
    if matches!(result, Err(ureq::Error::Status(401, _))) && token.is_some() {
        // The saved sign-in was refused: renew it, still without the browser, and try once more.
        if let Some(fresh) = oauth.renew(None, token.as_deref()) {
            result = send_initialize(url, Some(&fresh));
            token = Some(fresh);
        }
    }
    match result {
        Ok(resp) => {
            let code = resp.status();
            if !(200..300).contains(&code) {
                (false, format!("server returned HTTP {code}"))
            } else if token.is_some() {
                (true, "signed in".into())
            } else {
                (true, "connected".into())
            }
        }
        Err(ureq::Error::Status(401, _)) => (true, "needs sign-in".into()),
        Err(ureq::Error::Status(code, _)) => (false, format!("server returned HTTP {code}")),
        Err(ureq::Error::Transport(t)) => (false, format!("cannot reach server: {}", t.kind())),
    }
}

pub fn self_check(profile_dir: &Path, exe: &Path, install_dir: &Path) -> Vec<Check> {
    let mut checks = Vec::new();

    checks.push(Check {
        name: "installed program".into(),
        ok: exe.exists(),
        state: state_of(exe.exists(), ""),
        status: if exe.exists() {
            format!("in place at {}", exe.display())
        } else {
            "not found — restart the manager once".into()
        },
    });

    match crate::config::read_profile(profile_dir, exe) {
        Ok(data) => {
            let url_entries: Vec<_> = data.entries.iter().filter(|e| e.kind == "url").collect();
            checks.push(Check {
                name: "config this Claude reads".into(),
                ok: true,
                state: "ok",
                status: format!("found, {} managed server(s)", url_entries.len()),
            });
            for e in url_entries {
                if let Some(url) = &e.source {
                    let spec = e.key.as_deref().and_then(KeySpec::parse);
                    let (ok, status) = match &spec {
                        Some(spec) => probe_key(url, spec, e.profile.as_deref()),
                        None => probe(url, e.profile.as_deref(), install_dir),
                    };
                    checks.push(Check {
                        name: e.name.clone(),
                        ok,
                        state: state_of(ok, &status),
                        status,
                    });
                }
            }
        }
        Err(err) => checks.push(Check {
            name: "config this Claude reads".into(),
            ok: false,
            state: "error",
            status: format!("cannot read config: {}", err.code),
        }),
    }

    checks
}

#[cfg(test)]
mod tests {
    use super::state_of;

    #[test]
    fn page_state_follows_the_probe_result() {
        assert_eq!(state_of(true, "connected"), "ok");
        assert_eq!(state_of(true, "needs sign-in"), "needs_signin");
        assert_eq!(state_of(true, "signed in"), "signed_in");
        assert_eq!(state_of(true, "needs a Key"), "needs_key");
        assert_eq!(state_of(true, "Key refused by the server"), "key_invalid");
        assert_eq!(state_of(false, "server returned HTTP 404"), "error");
    }

    // A server that answers by the Authorization header alone: none -> 401, "Bearer good" -> 200,
    // "Bearer malformed" -> 400 (as GitHub does for a value not shaped like a token), anything else -> 401.
    // With `always_400`, every request gets 400 whatever it carries.
    fn key_server(always_400: bool) -> String {
        use std::io::Read as _;
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", server.server_addr().to_ip().unwrap());
        std::thread::spawn(move || {
            for mut req in server.incoming_requests() {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                let auth = req
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("authorization"))
                    .map(|h| h.value.as_str().to_string());
                let code = if always_400 {
                    400
                } else {
                    match auth.as_deref() {
                        Some("Bearer good") => 200,
                        Some("Bearer malformed") => 400,
                        _ => 401,
                    }
                };
                let _ = req.respond(tiny_http::Response::from_string("{}").with_status_code(code));
            }
        });
        url
    }

    #[test]
    fn a_key_the_server_cannot_even_read_counts_as_refused() {
        use super::{try_key, KeyAnswer};
        use crate::apikey::KeySpec;
        let url = key_server(false);
        assert!(matches!(try_key(&url, &KeySpec::Bearer, "good"), KeyAnswer::Works));
        assert!(matches!(try_key(&url, &KeySpec::Bearer, "wrong"), KeyAnswer::Refused));
        assert!(matches!(try_key(&url, &KeySpec::Bearer, "malformed"), KeyAnswer::Refused));
    }

    #[test]
    fn a_server_that_rejects_every_request_is_not_blamed_on_the_key() {
        use super::{try_key, KeyAnswer};
        use crate::apikey::KeySpec;
        let url = key_server(true);
        assert!(matches!(try_key(&url, &KeySpec::Bearer, "anything"), KeyAnswer::Unreachable(_)));
    }
}
