// After installing or adding a server, confirm the setup actually works: the installed program is in
// place, the config this machine's Claude reads holds the entry, and each remote URL either connects
// or clearly needs a sign-in. Results are shown in the manager page so people know it took effect.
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
    // What the page shows: "ok", "needs_signin" or "error".
    pub state: &'static str,
}

pub(crate) fn state_of(ok: bool, status: &str) -> &'static str {
    if !ok {
        "error"
    } else if status.starts_with("needs sign-in") {
        "needs_signin"
    } else {
        "ok"
    }
}

fn probe(url: &str, profile: Option<&str>, install_dir: &Path) -> (bool, String) {
    let token = OAuth::new(url, profile, install_dir).access_token();
    let agent = crate::util::http_agent(Duration::from_secs(15));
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
    let mut req = agent
        .post(url)
        .timeout(Duration::from_secs(15))
        .set("content-type", "application/json")
        .set("accept", "application/json, text/event-stream");
    if let Some(tok) = token {
        req = req.set("authorization", &format!("Bearer {tok}"));
    }
    match req.send_string(&body) {
        Ok(resp) => {
            let code = resp.status();
            if (200..300).contains(&code) {
                (true, "connected".into())
            } else {
                (false, format!("server returned HTTP {code}"))
            }
        }
        Err(ureq::Error::Status(401, _)) => (true, "needs sign-in (will prompt in Claude)".into()),
        Err(ureq::Error::Status(code, _)) => (false, format!("server returned HTTP {code}")),
        Err(ureq::Error::Transport(t)) => (false, format!("cannot reach server: {t}")),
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
                    let (ok, status) = probe(url, e.profile.as_deref(), install_dir);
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
        assert_eq!(state_of(true, "needs sign-in (will prompt in Claude)"), "needs_signin");
        assert_eq!(state_of(false, "server returned HTTP 404"), "error");
    }
}
