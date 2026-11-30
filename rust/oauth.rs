// OAuth for remote MCP servers that require sign-in. Implements the MCP authorization flow:
// discover the authorization server, register a client (dynamic client registration), PKCE, open the
// browser, receive the code on a 127.0.0.1 callback, exchange it for tokens. Client registration,
// tokens and the PKCE verifier are kept per server URL in <install dir>/auth/<hash>.json (mode 600).
use crate::util::{log, open_browser, sleep_ms, write_private};
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const CALLBACK_PATH: &str = "/oauth/callback";
const WAIT_SECS: u64 = 5 * 60;

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn rand_hex(n: usize) -> String {
    let mut v = vec![0u8; n];
    let _ = getrandom::getrandom(&mut v);
    v.iter().map(|b| format!("{b:02x}")).collect()
}

pub struct OAuth {
    file: PathBuf,
    port: u16,
    server_url: String,
}

impl OAuth {
    pub fn new(server_url: &str, install_dir: &Path) -> Self {
        let hash = {
            let mut h = Sha256::new();
            h.update(server_url.as_bytes());
            h.finalize()
        };
        let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        let file = install_dir.join("auth").join(format!("{}.json", &hex[..16]));
        // A fixed port per server keeps the registered redirect URI valid on later starts.
        let port = 33400 + (u32::from_str_radix(&hex[..6], 16).unwrap_or(0) % 1000) as u16;
        OAuth {
            file,
            port,
            server_url: server_url.to_string(),
        }
    }

    fn read(&self) -> Value {
        std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!({}))
    }

    fn write(&self, patch: Value) {
        let mut data = self.read();
        if let (Some(obj), Some(p)) = (data.as_object_mut(), patch.as_object()) {
            for (k, v) in p {
                obj.insert(k.clone(), v.clone());
            }
            obj.insert("serverUrl".into(), json!(self.server_url));
        }
        let _ = std::fs::create_dir_all(self.file.parent().unwrap());
        let tmp = self.file.with_extension(format!("json.tmp-{}", std::process::id()));
        if write_private(&tmp, &data.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &self.file);
        }
    }

    pub fn access_token(&self) -> Option<String> {
        self.read().get("tokens")?.get("access_token")?.as_str().map(String::from)
    }

    fn redirect_url(&self) -> String {
        format!("http://127.0.0.1:{}{}", self.port, CALLBACK_PATH)
    }

    fn agent() -> ureq::Agent {
        crate::util::http_agent(Duration::from_secs(20))
    }

    fn get_json(url: &str) -> Option<Value> {
        let resp = Self::agent().get(url).set("accept", "application/json").call().ok()?;
        serde_json::from_str(&resp.into_string().ok()?).ok()
    }

    // Finds the token and authorization endpoints, discovering from the server when needed.
    fn discover(&self, resource_metadata: Option<&str>) -> Option<(String, String, Option<String>)> {
        let origin = {
            let u = url::Url::parse(&self.server_url).ok()?;
            format!("{}://{}", u.scheme(), u.host_str()?)
                + &u.port().map(|p| format!(":{p}")).unwrap_or_default()
        };
        // 1) Protected-resource metadata → authorization server.
        let as_base = {
            let prm_url = resource_metadata
                .map(String::from)
                .unwrap_or_else(|| format!("{origin}/.well-known/oauth-protected-resource"));
            let auth_server = Self::get_json(&prm_url)
                .and_then(|m| m.get("authorization_servers")?.get(0)?.as_str().map(String::from));
            auth_server.unwrap_or_else(|| origin.clone())
        };
        // 2) Authorization-server metadata.
        for suffix in [
            "/.well-known/oauth-authorization-server",
            "/.well-known/openid-configuration",
        ] {
            let base = as_base.trim_end_matches('/');
            if let Some(m) = Self::get_json(&format!("{base}{suffix}")) {
                let auth = m.get("authorization_endpoint").and_then(|v| v.as_str()).map(String::from);
                let token = m.get("token_endpoint").and_then(|v| v.as_str()).map(String::from);
                let reg = m.get("registration_endpoint").and_then(|v| v.as_str()).map(String::from);
                if let (Some(auth), Some(token)) = (auth, token) {
                    return Some((auth, token, reg));
                }
            }
        }
        None
    }

    fn client_id(&self, registration_endpoint: Option<&str>) -> Option<String> {
        if let Some(id) = self.read().get("client").and_then(|c| c.get("client_id")).and_then(|v| v.as_str()) {
            return Some(id.to_string());
        }
        let reg = registration_endpoint?;
        let body = json!({
            "client_name": "Claude MCP Manager",
            "redirect_uris": [self.redirect_url()],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        });
        let resp = Self::agent()
            .post(reg)
            .set("content-type", "application/json")
            .send_string(&body.to_string())
            .ok()?;
        let client: Value = serde_json::from_str(&resp.into_string().ok()?).ok()?;
        let id = client.get("client_id")?.as_str()?.to_string();
        self.write(json!({ "client": client }));
        Some(id)
    }

    // Runs the whole interactive flow and returns a fresh access token.
    pub fn authorize(&self, resource_metadata: Option<&str>) -> Option<String> {
        let (auth_ep, token_ep, reg_ep) = self.discover(resource_metadata)?;
        let client_id = self.client_id(reg_ep.as_deref())?;

        let verifier = rand_hex(48);
        let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
        let state = rand_hex(16);
        self.write(json!({ "verifier": verifier }));

        // Start the loopback callback listener before opening the browser.
        let (tx, rx) = mpsc::channel::<Option<String>>();
        let port = self.port;
        let expected_state = state.clone();
        std::thread::spawn(move || {
            let server = match tiny_http::Server::http(("127.0.0.1", port)) {
                Ok(s) => s,
                Err(_) => {
                    let _ = tx.send(None);
                    return;
                }
            };
            while let Ok(Some(req)) = server.recv_timeout(Duration::from_secs(WAIT_SECS)) {
                let url = req.url().to_string();
                if !url.starts_with(CALLBACK_PATH) {
                    let _ = req.respond(tiny_http::Response::from_string("").with_status_code(404));
                    continue;
                }
                let q: std::collections::HashMap<_, _> = url
                    .split_once('?')
                    .map(|(_, qs)| {
                        qs.split('&')
                            .filter_map(|kv| kv.split_once('='))
                            .map(|(k, v)| (k.to_string(), urldecode(v)))
                            .collect()
                    })
                    .unwrap_or_default();
                let code = q.get("code").cloned();
                let state_ok = q.get("state").map(|s| s == &expected_state).unwrap_or(false);
                let ok = code.is_some() && state_ok;
                let page = callback_page(ok);
                let _ = req.respond(
                    tiny_http::Response::from_string(page)
                        .with_header(header("content-type", "text/html; charset=utf-8")),
                );
                if ok {
                    let _ = tx.send(code);
                    return;
                }
            }
            let _ = tx.send(None);
        });

        let mut auth_url = url::Url::parse(&auth_ep).ok()?;
        auth_url
            .query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", &self.redirect_url())
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .append_pair("resource", &self.server_url);

        log("bridge", "opening the browser to sign in");
        if !open_browser(auth_url.as_str()) {
            log("bridge", &format!("open this address to sign in: {auth_url}"));
        }

        let code = rx.recv_timeout(Duration::from_secs(WAIT_SECS + 5)).ok()??;

        // Exchange the code for tokens.
        let form = format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}&resource={}",
            urlencode(&code),
            urlencode(&self.redirect_url()),
            urlencode(&client_id),
            urlencode(&verifier),
            urlencode(&self.server_url),
        );
        let resp = Self::agent()
            .post(&token_ep)
            .set("content-type", "application/x-www-form-urlencoded")
            .send_string(&form)
            .ok()?;
        let tokens: Value = serde_json::from_str(&resp.into_string().ok()?).ok()?;
        let access = tokens.get("access_token")?.as_str()?.to_string();
        self.write(json!({ "tokens": tokens }));
        Some(access)
    }
}

fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

fn urldecode(s: &str) -> String {
    let b = s.replace('+', " ");
    let bytes = b.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(n) = u8::from_str_radix(&b[i + 1..i + 3], 16) {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn callback_page(ok: bool) -> String {
    let (title, body) = if ok {
        ("Signed in", "You can close this page and go back to Claude.")
    } else {
        ("Sign-in not completed", "Close this page and try again in Claude.")
    };
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{title}</title>\
<div style=\"font-family:system-ui;text-align:center;margin-top:20vh\">\
<h1>{title}</h1><p>{body}</p></div>"
    )
}

// Keep sleep/import used even if the compiler cannot see a direct call in some cfg.
#[allow(dead_code)]
fn _keep() {
    let _ = sleep_ms;
}
