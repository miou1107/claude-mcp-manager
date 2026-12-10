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

#[derive(Clone)]
pub struct OAuth {
    file: PathBuf,
    port: u16,
    server_url: String,
    wait: Duration, // how long a sign-in may take, in this bridge or in another one
}

impl OAuth {
    // `profile` is the Claude profile the entry belongs to, so two profiles that use the same server
    // keep separate sign-ins. Entries written before profile ids existed pass None and keep the file
    // and port they always had.
    pub fn new(server_url: &str, profile: Option<&str>, install_dir: &Path) -> Self {
        let canonical = crate::util::canonical_url(server_url);
        let server_url = canonical.as_str();
        let hash = {
            let mut h = Sha256::new();
            if let Some(p) = profile {
                h.update(p.as_bytes());
                h.update(b"\n");
            }
            h.update(server_url.as_bytes());
            h.finalize()
        };
        let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        let file = install_dir.join("auth").join(format!("{}.json", &hex[..16]));
        // The callback port comes from the server address alone, never the profile: servers that only
        // accept redirect addresses they already know refuse a new port, so every profile signing in
        // to one server must use the same redirect address. Profiles still keep separate sign-in files,
        // and the port wait in `authorize` makes two profiles sign in one after the other.
        let url_hex: String = Sha256::digest(server_url.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let port = 33400 + (u32::from_str_radix(&url_hex[..6], 16).unwrap_or(0) % 1000) as u16;
        OAuth {
            file,
            port,
            server_url: server_url.to_string(),
            wait: Duration::from_secs(WAIT_SECS),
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

    fn forget_client(&self) {
        let mut data = self.read();
        if let Some(obj) = data.as_object_mut() {
            obj.remove("client");
        }
        let _ = std::fs::create_dir_all(self.file.parent().unwrap());
        let _ = write_private(&self.file, &data.to_string());
    }

    // Lets tests in other modules shorten the sign-in wait and seed the saved sign-in.
    #[cfg(test)]
    pub(crate) fn set_wait_for_tests(&mut self, wait: Duration) {
        self.wait = wait;
    }

    #[cfg(test)]
    pub(crate) fn set_port_for_tests(&mut self, port: u16) {
        self.port = port;
    }

    #[cfg(test)]
    pub(crate) fn save_for_tests(&self, patch: Value) {
        self.write(patch);
    }

    // How long a sign-in may take. The manager page waits less than a bridge: the person is looking
    // at the page and can start again.
    pub fn set_wait(&mut self, wait: Duration) {
        self.wait = wait;
    }

    // Ends a browser sign-in that is waiting for this server, here or in a bridge: the waiting
    // listener takes this as a failed sign-in and stops.
    pub fn cancel_sign_in(&self) -> bool {
        let url = format!("{}?error=cancelled", self.redirect_url());
        crate::util::http_agent(Duration::from_secs(3)).get(&url).call().is_ok()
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

    // Asks the server itself where its sign-in settings are: a request without a token is answered
    // 401 with a WWW-Authenticate header naming them (MCP authorization, RFC 9728 5.1). Needed when the
    // sign-in starts from the manager page, which has not talked to the server yet.
    fn ask_server_for_resource_metadata(&self) -> Option<String> {
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "claude-mcp-manager", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        let resp = Self::agent()
            .post(&self.server_url)
            .set("content-type", "application/json")
            .set("accept", "application/json, text/event-stream")
            .send_string(&body.to_string());
        match resp {
            Err(ureq::Error::Status(401, r)) => resource_from_header(r.header("www-authenticate")?),
            _ => None,
        }
    }

    // Finds the token and authorization endpoints, discovering from the server when needed.
    fn discover(&self, resource_metadata: Option<&str>) -> Option<Endpoints> {
        // 1) Protected-resource metadata → authorization server. Where the server says it is comes
        //    first; the well-known guesses are only the fallback (a server may keep it elsewhere,
        //    e.g. under a parent path: https://h/app/.well-known/oauth-protected-resource for https://h/app/mcp).
        let named = match resource_metadata {
            Some(u) => Some(u.to_string()),
            None => self.ask_server_for_resource_metadata(),
        };
        let auth_server = named
            .and_then(|u| Self::get_json(&u))
            .or_else(|| {
                well_known_urls(&self.server_url, "oauth-protected-resource")
                    .iter()
                    .find_map(|u| Self::get_json(u))
            })
            .and_then(|m| m.get("authorization_servers")?.get(0)?.as_str().map(String::from));
        let as_base = auth_server.unwrap_or_else(|| origin_of(&self.server_url).unwrap_or_default());
        // 2) Authorization-server metadata.
        for url in as_metadata_urls(&as_base) {
            if let Some(m) = Self::get_json(&url) {
                let field = |k: &str| m.get(k).and_then(|v| v.as_str()).map(String::from);
                // RFC 8414 3.3: the document must be for this authorization server.
                if let Some(issuer) = field("issuer") {
                    if issuer.trim_end_matches('/') != as_base.trim_end_matches('/') {
                        continue;
                    }
                }
                if let (Some(auth), Some(token)) = (field("authorization_endpoint"), field("token_endpoint")) {
                    let methods = m
                        .get("token_endpoint_auth_methods_supported")
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    return Some(Endpoints { auth, token, register: field("registration_endpoint"), methods });
                }
            }
        }
        None
    }

    fn client(&self, ep: &Endpoints) -> Option<Value> {
        if let Some(c) = self.read().get("client").filter(|c| c.get("client_id").is_some()) {
            if client_still_usable(c, &ep.methods, now_secs()) {
                return Some(c.clone());
            }
            log("bridge", "the stored client registration no longer fits the server; registering again");
        }
        let reg = ep.register.as_deref()?;
        let body = json!({
            "client_name": "Claude MCP Manager",
            "redirect_uris": [self.redirect_url()],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": choose_auth_method(&ep.methods),
        });
        let requested = choose_auth_method(&ep.methods);
        let resp = match Self::agent()
            .post(reg)
            .set("content-type", "application/json")
            .send_string(&body.to_string())
        {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                log("bridge", &format!("client registration refused: HTTP {code} {}", error_summary(r)));
                return None;
            }
            Err(e) => {
                log("bridge", &format!("client registration failed: {e}"));
                return None;
            }
        };
        let mut client: Value = serde_json::from_str(&resp.into_string().ok()?).ok()?;
        client.get("client_id")?.as_str()?;
        // A server that leaves the method out keeps the one asked for (RFC 7591 says it should echo it).
        if client.get("token_endpoint_auth_method").is_none() {
            client["token_endpoint_auth_method"] = json!(requested);
        }
        self.write(json!({ "client": client }));
        Some(client)
    }

    // A stored access token other than the one the server just refused.
    fn token_other_than(&self, rejected: Option<&str>) -> Option<String> {
        self.access_token().filter(|t| Some(t.as_str()) != rejected)
    }

    // Runs the whole interactive flow and returns a fresh access token. `rejected` is the token the
    // server just refused, so a token another bridge saved since then is used instead.
    //
    // Claude starts several bridges for one server at the same time (the chat, Cowork and Code
    // sessions). Only one can hold the callback port: that one signs in, and the others wait for the
    // token it saves instead of failing at once with "needs you to sign in". A waiting bridge keeps
    // trying the port, so when the signing-in bridge stops (Claude closed it, or its sign-in failed)
    // the next one takes over rather than waiting out the full time.
    pub fn authorize(&self, resource_metadata: Option<&str>, rejected: Option<&str>) -> Option<String> {
        self.obtain(resource_metadata, rejected, true)
    }

    // Like `authorize`, but never opens the browser: a token another bridge saved, or a renewal with
    // the saved refresh token. None means the person has to sign in again, which only happens after
    // Claude asked them (the bridge's sign_in tool) or they clicked the manager page's tag.
    pub fn renew(&self, resource_metadata: Option<&str>, rejected: Option<&str>) -> Option<String> {
        self.obtain(resource_metadata, rejected, false)
    }

    // True when the saved access token runs out within `margin`, so it can be renewed before a
    // request fails with it. Tokens saved without an expiry are never due.
    pub fn due(&self, margin: Duration) -> bool {
        let Some(at) = self.read().get("tokens").and_then(|t| t.get("expires_at")).and_then(|v| v.as_u64()) else {
            return false;
        };
        now_secs() + margin.as_secs() >= at
    }

    fn obtain(&self, resource_metadata: Option<&str>, rejected: Option<&str>, browser: bool) -> Option<String> {
        // A renewal only waits for another bridge's renewal, not for a whole browser sign-in.
        let wait = if browser { self.wait } else { self.wait.min(Duration::from_secs(10)) };
        let until = std::time::Instant::now() + wait;
        let mut waiting = false;
        loop {
            if let Some(tok) = self.token_other_than(rejected) {
                if waiting {
                    log("bridge", "signed in from another Claude window");
                }
                return Some(tok);
            }
            // The callback port is the lock that makes bridges sign in and renew one at a time. It is
            // held with a plain listener, and turned into a web server only for a browser sign-in:
            // tiny_http's Server connects to itself when dropped, and on Windows that could stall a
            // renewal (and Claude's "sign in again" answer) for about 2 seconds.
            if let Ok(lock) = std::net::TcpListener::bind(("127.0.0.1", self.port)) {
                // A sign-in may have finished between the check above and taking the port.
                if let Some(tok) = self.token_other_than(rejected) {
                    return Some(tok);
                }
                // Renew with the saved refresh token first; the browser opens only when that fails.
                // Holding the port here means bridges renew one at a time, so a server that issues
                // a new refresh token with each renewal does not see the old one used twice.
                if let Some(tok) = self.refresh(resource_metadata) {
                    return Some(tok);
                }
                if !browser {
                    return None;
                }
                let server = match tiny_http::Server::from_listener(lock, None) {
                    Ok(server) => server,
                    Err(e) => {
                        log("bridge", &format!("could not start the sign-in page's callback: {e}"));
                        return None;
                    }
                };
                return self.sign_in(server, resource_metadata);
            }
            if !waiting {
                log("bridge", "the sign-in port is in use, most likely by another Claude window signing in to this server; waiting for it");
                waiting = true;
            }
            if std::time::Instant::now() >= until {
                log("bridge", "the sign-in in the other window was not completed");
                return None;
            }
            sleep_ms(500);
        }
    }

    // Signs in through the browser on the callback port `server` already holds. The port stays held
    // until this returns, so no other bridge opens a second sign-in page while the code is exchanged.
    fn sign_in(&self, server: tiny_http::Server, resource_metadata: Option<&str>) -> Option<String> {
        let server = std::sync::Arc::new(server);
        let Some(ep) = self.discover(resource_metadata) else {
            log("bridge", "could not find the server's sign-in settings");
            return None;
        };
        let client = self.client(&ep)?;
        let client_id = client.get("client_id")?.as_str()?.to_string();
        let auth_ep = ep.auth.clone();
        let token_ep = ep.token.clone();

        let verifier = rand_hex(48);
        let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
        let state = rand_hex(16);
        self.write(json!({ "verifier": verifier }));

        // Start the loopback callback listener before opening the browser.
        let (tx, rx) = mpsc::channel::<Option<String>>();
        let expected_state = state.clone();
        let deadline = std::time::Instant::now() + self.wait;
        let listener = server.clone();
        std::thread::spawn(move || {
            // A fixed deadline: stray requests (a favicon, an old page) must not keep the port longer.
            while let Ok(Some(req)) =
                listener.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            {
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
                // The server said the sign-in failed (RFC 6749 4.1.2.1), or the person cancelled it on
                // the manager page: stop now instead of waiting out the full time.
                if let Some(err) = q.get("error") {
                    let err: String = err.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
                    log("bridge", &if err == "cancelled" { "sign-in cancelled".to_string() } else { format!("sign-in refused by the server: {err}") });
                    let _ = tx.send(None);
                    return;
                }
            }
            if std::time::Instant::now() >= deadline {
                log("bridge", "the sign-in page was not completed in time");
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

        let code = rx.recv_timeout(self.wait + Duration::from_secs(5)).ok()??;

        // Exchange the code for tokens. A client registered with a secret sends it the way it registered.
        let form = format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}&resource={}",
            urlencode(&code),
            urlencode(&self.redirect_url()),
            urlencode(&client_id),
            urlencode(&verifier),
            urlencode(&self.server_url),
        );
        let mut tokens = match Self::post_token(&token_ep, &client, &client_id, form) {
            Ok(t) => t,
            Err((0, e)) => {
                log("bridge", &format!("token exchange failed: {e}"));
                return None;
            }
            Err((code, summary)) => {
                log("bridge", &format!("token exchange refused: HTTP {code} {summary}"));
                // A client the server no longer knows is dropped, so the next start registers again.
                if summary.contains("invalid_client") {
                    self.forget_client();
                }
                return None;
            }
        };
        let access = tokens.get("access_token")?.as_str()?.to_string();
        stamp_expiry(&mut tokens);
        self.write(json!({ "tokens": tokens }));
        log("bridge", &format!("signed in (renewable: {})", tokens.get("refresh_token").is_some()));
        Some(access)
    }

    // Gets a new access token with the saved refresh token, without the browser. Returns None when
    // there is no refresh token or the renewal fails. A refresh token the server refuses is dropped
    // so it is not tried again; a network failure keeps it for the next time.
    fn refresh(&self, resource_metadata: Option<&str>) -> Option<String> {
        let data = self.read();
        let old = data.get("tokens")?.clone();
        let refresh = old.get("refresh_token")?.as_str()?.to_string();
        let client = data.get("client")?.clone();
        let client_id = client.get("client_id")?.as_str()?.to_string();
        let Some(ep) = self.discover(resource_metadata) else {
            log("bridge", "token renewal skipped: could not find the server's sign-in settings");
            return None;
        };
        let form = format!(
            "grant_type=refresh_token&refresh_token={}&client_id={}&resource={}",
            urlencode(&refresh),
            urlencode(&client_id),
            urlencode(&self.server_url),
        );
        let mut tokens = match Self::post_token(&ep.token, &client, &client_id, form) {
            Ok(t) => t,
            Err((code, summary)) => {
                log("bridge", &format!("token renewal failed: HTTP {code} {summary}; signing in with the browser"));
                if code == 400 || code == 401 {
                    let mut dropped = old;
                    if let Some(o) = dropped.as_object_mut() {
                        o.remove("refresh_token");
                    }
                    self.write(json!({ "tokens": dropped }));
                }
                return None;
            }
        };
        let access = tokens.get("access_token")?.as_str()?.to_string();
        // A server that keeps the same refresh token leaves it out of the reply; keep the old one.
        if tokens.get("refresh_token").is_none() {
            if let Some(o) = tokens.as_object_mut() {
                o.insert("refresh_token".into(), json!(refresh));
            }
        }
        stamp_expiry(&mut tokens);
        self.write(json!({ "tokens": tokens }));
        log("bridge", "renewed the sign-in without the browser");
        Some(access)
    }

    // Posts a form to the token endpoint, authenticating the way the client registered. Err carries
    // the HTTP status (0 when no answer came back) and a short reason.
    fn post_token(token_ep: &str, client: &Value, client_id: &str, mut form: String) -> Result<Value, (u16, String)> {
        let secret = client.get("client_secret").and_then(|v| v.as_str()).map(String::from);
        let method = client.get("token_endpoint_auth_method").and_then(|v| v.as_str()).unwrap_or("");
        let mut req = Self::agent().post(token_ep).set("content-type", "application/x-www-form-urlencoded");
        if let Some(secret) = &secret {
            if method == "client_secret_basic" {
                let pair = format!("{}:{}", urlencode(client_id), urlencode(secret));
                let basic = base64::engine::general_purpose::STANDARD.encode(pair);
                req = req.set("authorization", &format!("Basic {basic}"));
            } else {
                form.push_str(&format!("&client_secret={}", urlencode(secret)));
            }
        }
        match req.send_string(&form) {
            Ok(r) => r
                .into_string()
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .ok_or((0, "unreadable reply".into())),
            Err(ureq::Error::Status(code, r)) => Err((code, error_summary(r))),
            Err(e) => Err((0, e.to_string())),
        }
    }
}

// Pulls the resource_metadata URL out of a WWW-Authenticate header, if present.
pub(crate) fn resource_from_header(h: &str) -> Option<String> {
    let idx = h.find("resource_metadata")?;
    let rest = &h[idx..];
    let eq = rest.find('=')?;
    let val = rest[eq + 1..].trim_start().trim_start_matches('"');
    let end = val.find('"').unwrap_or(val.len());
    Some(val[..end].to_string())
}

pub(crate) struct Endpoints {
    auth: String,
    token: String,
    register: Option<String>,
    methods: Vec<String>,
}

fn origin_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    Some(format!("{}://{}", u.scheme(), u.host_str()?) + &u.port().map(|p| format!(":{p}")).unwrap_or_default())
}

// RFC 8414 / RFC 9728 put the well-known segment between the host and the path
// (https://h/.well-known/x/path); some servers serve it under the path instead (https://h/path/.well-known/x).
fn well_known_urls(base: &str, name: &str) -> Vec<String> {
    let Some(origin) = origin_of(base) else { return Vec::new() };
    let path = url::Url::parse(base).map(|u| u.path().trim_end_matches('/').to_string()).unwrap_or_default();
    let mut out = Vec::new();
    if !path.is_empty() {
        out.push(format!("{origin}/.well-known/{name}{path}"));
        out.push(format!("{origin}{path}/.well-known/{name}"));
    }
    out.push(format!("{origin}/.well-known/{name}"));
    out
}

// Path-specific locations first; the host-root ones last, since they may belong to another server.
fn as_metadata_urls(as_base: &str) -> Vec<String> {
    let a = well_known_urls(as_base, "oauth-authorization-server");
    let o = well_known_urls(as_base, "openid-configuration");
    let (a_root, a_path) = a.split_last().map(|(r, p)| (vec![r.clone()], p.to_vec())).unwrap_or_default();
    let (o_root, o_path) = o.split_last().map(|(r, p)| (vec![r.clone()], p.to_vec())).unwrap_or_default();
    [a_path, o_path, a_root, o_root].concat()
}

// Records when the access token runs out, from the server's expires_in, so it can be renewed early.
fn stamp_expiry(tokens: &mut Value) {
    if let Some(secs) = tokens.get("expires_in").and_then(|v| v.as_u64()) {
        if let Some(o) = tokens.as_object_mut() {
            o.insert("expires_at".into(), json!(now_secs() + secs));
        }
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// A stored registration is reused only while the server still accepts its sign-in method and its
// secret has not expired (client_secret_expires_at 0 means it never expires).
fn client_still_usable(client: &Value, methods: &[String], now: u64) -> bool {
    let method = client.get("token_endpoint_auth_method").and_then(|v| v.as_str()).unwrap_or("none");
    if !methods.is_empty() && !methods.iter().any(|m| m == method) {
        return false;
    }
    match client.get("client_secret_expires_at").and_then(|v| v.as_u64()) {
        Some(0) | None => true,
        Some(t) => t > now + 60,
    }
}

// Only the error code and description of a refusal go to the log, cut short.
fn error_summary(resp: ureq::Response) -> String {
    let body = resp.into_string().unwrap_or_default();
    let text = match serde_json::from_str::<Value>(&body) {
        Ok(v) => format!(
            "{} {}",
            v.get("error").and_then(|x| x.as_str()).unwrap_or(""),
            v.get("error_description").and_then(|x| x.as_str()).unwrap_or("")
        ),
        Err(_) => body,
    };
    text.trim().chars().take(300).collect()
}

// A public client (no secret) when the server allows it, otherwise the secret method it supports.
fn choose_auth_method(methods: &[String]) -> &'static str {
    let has = |m: &str| methods.iter().any(|x| x == m);
    if methods.is_empty() || has("none") {
        "none"
    } else if has("client_secret_post") {
        "client_secret_post"
    } else if has("client_secret_basic") {
        "client_secret_basic"
    } else {
        "none"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_looked_up_where_the_standards_and_older_servers_put_it() {
        assert_eq!(
            as_metadata_urls("https://h.example/mcp-oauth"),
            vec![
                "https://h.example/.well-known/oauth-authorization-server/mcp-oauth",
                "https://h.example/mcp-oauth/.well-known/oauth-authorization-server",
                "https://h.example/.well-known/openid-configuration/mcp-oauth",
                "https://h.example/mcp-oauth/.well-known/openid-configuration",
                "https://h.example/.well-known/oauth-authorization-server",
                "https://h.example/.well-known/openid-configuration",
            ]
        );
        assert_eq!(
            well_known_urls("https://h.example:8443/", "oauth-protected-resource"),
            vec!["https://h.example:8443/.well-known/oauth-protected-resource"]
        );
    }

    #[test]
    fn a_stored_client_is_replaced_when_the_server_no_longer_accepts_it() {
        let secret_only = vec!["client_secret_post".to_string()];
        let public = json!({ "client_id": "a", "token_endpoint_auth_method": "none" });
        let posted = json!({ "client_id": "b", "token_endpoint_auth_method": "client_secret_post", "client_secret_expires_at": 0 });
        let expired = json!({ "client_id": "c", "token_endpoint_auth_method": "client_secret_post", "client_secret_expires_at": 1000 });
        assert!(!client_still_usable(&public, &secret_only, 2000));
        assert!(client_still_usable(&posted, &secret_only, 2000));
        assert!(!client_still_usable(&expired, &secret_only, 2000));
        assert!(client_still_usable(&public, &[], 2000), "a server that lists no methods keeps the stored client");
    }

    // An OAuth for a fake server in a fresh temp folder. The server URL is unreachable on purpose:
    // these tests must finish without any network call.
    fn temp_oauth(tag: &str) -> (OAuth, PathBuf) {
        let dir = std::env::temp_dir().join(format!("cmm-oauth-{tag}-{}-{}", std::process::id(), rand_hex(4)));
        let _ = std::fs::remove_dir_all(&dir);
        let mut o = OAuth::new(&format!("http://127.0.0.1:9/{tag}/{}", rand_hex(4)), None, &dir);
        o.wait = Duration::from_secs(5);
        (o, dir)
    }

    // Plays the other bridge: holds a port the system picked, and points `o` at it.
    fn hold_callback_port(o: &mut OAuth) -> std::net::TcpListener {
        let held = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        o.port = held.local_addr().unwrap().port();
        held
    }

    #[test]
    fn a_second_bridge_waits_for_the_sign_in_another_bridge_has_open() {
        // Claude starts several bridges for one server at once. The first holds the callback port while
        // the browser is open; another one must wait for that sign-in, not fail on the spot.
        let (mut o, dir) = temp_oauth("wait");
        let _held = hold_callback_port(&mut o);
        let file = o.file.clone();
        let server_url = o.server_url.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            let _ = std::fs::create_dir_all(file.parent().unwrap());
            let data = json!({ "serverUrl": server_url, "tokens": { "access_token": "from-the-other-bridge" } });
            std::fs::write(&file, data.to_string()).unwrap();
        });
        let started = std::time::Instant::now();
        assert_eq!(o.authorize(None, None).as_deref(), Some("from-the-other-bridge"));
        assert!(started.elapsed() < Duration::from_secs(4));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sign_in_that_just_finished_elsewhere_is_used_without_opening_the_browser() {
        let (o, dir) = temp_oauth("fresh");
        o.write(json!({ "tokens": { "access_token": "new" } }));
        assert_eq!(o.authorize(None, Some("old")).as_deref(), Some("new"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_wait_ends_when_the_other_sign_in_never_finishes() {
        let (mut o, dir) = temp_oauth("timeout");
        o.wait = Duration::from_millis(1500);
        o.write(json!({ "tokens": { "access_token": "rejected" } }));
        let _held = hold_callback_port(&mut o);
        let started = std::time::Instant::now();
        assert_eq!(o.authorize(None, Some("rejected")), None, "the rejected token is not handed back");
        assert!(started.elapsed() < Duration::from_secs(4));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_wait_ends_when_the_bridge_that_was_signing_in_goes_away() {
        // Claude closes a bridge it gave up on while its sign-in page is open. The bridges waiting
        // for it must notice the free port and run the sign-in themselves, not wait the full time.
        // A local server that answers 404 to everything ends that sign-in at once, on every OS
        // (an unreachable address takes seconds to fail on Windows).
        let fake = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let fake_port = fake.server_addr().to_ip().unwrap().port();
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = asked.clone();
        std::thread::spawn(move || {
            for req in fake.incoming_requests() {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = req.respond(tiny_http::Response::from_string("").with_status_code(404));
            }
        });
        let (mut o, dir) = temp_oauth("gone");
        o.server_url = format!("http://127.0.0.1:{fake_port}/mcp");
        let held = hold_callback_port(&mut o);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            drop(held);
        });
        let started = std::time::Instant::now();
        assert_eq!(o.authorize(None, None), None);
        assert!(started.elapsed() < Duration::from_secs(3), "took {:?}", started.elapsed());
        assert!(asked.load(std::sync::atomic::Ordering::SeqCst) > 0, "the waiting bridge ran the sign-in itself");
        let _ = std::fs::remove_dir_all(dir);
    }

    // A sign-in server for renewal tests: publishes its settings and answers the token endpoint.
    // `accept` is the refresh token it takes; every token request body is kept in `bodies`.
    fn fake_token_server(accept: &'static str) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let fake = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://127.0.0.1:{}", fake.server_addr().to_ip().unwrap().port());
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = bodies.clone();
        let base = origin.clone();
        std::thread::spawn(move || {
            for mut req in fake.incoming_requests() {
                let url = req.url().to_string();
                let (status, body) = if url == "/.well-known/oauth-authorization-server" {
                    let meta = json!({
                        "issuer": base,
                        "authorization_endpoint": format!("{base}/authorize"),
                        "token_endpoint": format!("{base}/token"),
                    });
                    (200, meta.to_string())
                } else if url == "/token" {
                    let mut form = String::new();
                    let _ = std::io::Read::read_to_string(req.as_reader(), &mut form);
                    seen.lock().unwrap().push(form.clone());
                    if form.contains("grant_type=refresh_token") && form.contains(&format!("refresh_token={accept}")) {
                        (200, json!({ "access_token": "fresh-access", "token_type": "Bearer" }).to_string())
                    } else {
                        (400, json!({ "error": "invalid_grant" }).to_string())
                    }
                } else {
                    (404, String::new())
                };
                let _ = req.respond(tiny_http::Response::from_string(body).with_status_code(status));
            }
        });
        (origin, bodies)
    }

    #[test]
    fn sign_in_settings_kept_under_a_parent_path_are_found_by_asking_the_server() {
        // Laid out like a server at https://h/app/mcp that keeps its settings under /app/.well-known/,
        // where none of the well-known guesses look. A sign-in started from the manager page has no
        // address from the server yet, so it must ask the server: a request without a token gets 401
        // with WWW-Authenticate naming the settings.
        let fake = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://127.0.0.1:{}", fake.server_addr().to_ip().unwrap().port());
        let base = origin.clone();
        std::thread::spawn(move || {
            for req in fake.incoming_requests() {
                let url = req.url().to_string();
                let get = *req.method() == tiny_http::Method::Get;
                let resp = if url == "/app/mcp" && !get {
                    let h = format!("Bearer resource_metadata=\"{base}/app/.well-known/oauth-protected-resource\"");
                    tiny_http::Response::from_string("").with_status_code(401).with_header(header("www-authenticate", &h))
                } else if url == "/app/.well-known/oauth-protected-resource" && get {
                    let m = json!({ "resource": format!("{base}/app/mcp"), "authorization_servers": [format!("{base}/app")] });
                    tiny_http::Response::from_string(m.to_string())
                } else if url == "/app/.well-known/oauth-authorization-server" && get {
                    let m = json!({
                        "issuer": format!("{base}/app"),
                        "authorization_endpoint": format!("{base}/app/api/oauth/authorize"),
                        "token_endpoint": format!("{base}/app/api/oauth/token"),
                        "registration_endpoint": format!("{base}/app/api/oauth/register"),
                    });
                    tiny_http::Response::from_string(m.to_string())
                } else {
                    tiny_http::Response::from_string("").with_status_code(404)
                };
                let _ = req.respond(resp);
            }
        });
        let (mut o, dir) = temp_oauth("parent-path");
        o.server_url = format!("{origin}/app/mcp");
        let ep = o.discover(None).expect("the sign-in settings are found");
        assert_eq!(ep.token, format!("{origin}/app/api/oauth/token"));
        assert_eq!(ep.register.as_deref(), Some(format!("{origin}/app/api/oauth/register").as_str()));
        let _ = std::fs::remove_dir_all(dir);
    }

    // A sign-in server that publishes its settings and registers any client, for tests where the
    // browser page is never finished.
    fn fake_sign_in_server() -> String {
        let fake = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://127.0.0.1:{}", fake.server_addr().to_ip().unwrap().port());
        let base = origin.clone();
        std::thread::spawn(move || {
            for req in fake.incoming_requests() {
                let url = req.url().to_string();
                let resp = if url == "/.well-known/oauth-authorization-server" {
                    let m = json!({
                        "issuer": base,
                        "authorization_endpoint": format!("{base}/authorize"),
                        "token_endpoint": format!("{base}/token"),
                        "registration_endpoint": format!("{base}/register"),
                    });
                    tiny_http::Response::from_string(m.to_string())
                } else if url == "/register" {
                    tiny_http::Response::from_string(json!({ "client_id": "c1" }).to_string())
                } else {
                    tiny_http::Response::from_string("").with_status_code(404)
                };
                let _ = req.respond(resp);
            }
        });
        origin
    }

    // The sign-in page is open and waits up to 30 s; `end` finishes it from outside after a moment.
    fn sign_in_ended_by(tag: &str, end: impl FnOnce(&OAuth) + Send + 'static) -> Duration {
        std::env::set_var("CMM_TEST_BROWSER", if cfg!(windows) { "rem" } else { "true" });
        let origin = fake_sign_in_server();
        let (mut o, dir) = temp_oauth(tag);
        o.server_url = format!("{origin}/mcp");
        o.wait = Duration::from_secs(30);
        let free = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        o.port = free.local_addr().unwrap().port();
        drop(free);
        let other = o.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(800));
            end(&other);
        });
        let started = std::time::Instant::now();
        assert_eq!(o.authorize(None, None), None);
        let _ = std::fs::remove_dir_all(dir);
        started.elapsed()
    }

    #[test]
    fn a_sign_in_the_server_refuses_ends_at_once() {
        // The server sends the browser back with ?error=access_denied (the person declined, or the
        // account may not use it). The sign-in must end then, not wait out its full time.
        let took = sign_in_ended_by("refused", |o| {
            let url = format!("{}?error=access_denied&state=x", o.redirect_url());
            let _ = crate::util::http_agent(Duration::from_secs(3)).get(&url).call();
        });
        assert!(took < Duration::from_secs(5), "took {took:?}");
    }

    #[test]
    fn a_sign_in_cancelled_from_the_page_ends_at_once() {
        let took = sign_in_ended_by("cancel", |o| assert!(o.cancel_sign_in(), "a sign-in was waiting"));
        assert!(took < Duration::from_secs(5), "took {took:?}");
    }

    fn signed_in_with_refresh_token(o: &OAuth, refresh: &str) {
        o.write(json!({
            "client": {
                "client_id": "client-1",
                "client_secret": "secret-1",
                "token_endpoint_auth_method": "client_secret_post",
            },
            "tokens": { "access_token": "expired-access", "refresh_token": refresh },
        }));
    }

    #[test]
    fn an_expired_sign_in_is_renewed_without_the_browser() {
        // The server refused "expired-access"; with a refresh token saved, the bridge renews it and
        // never opens a sign-in page (a no-op test browser would leave authorize waiting, then None).
        std::env::set_var("CMM_TEST_BROWSER", if cfg!(windows) { "rem" } else { "true" });
        let (origin, bodies) = fake_token_server("refresh-1");
        let (mut o, dir) = temp_oauth("renew");
        o.server_url = format!("{origin}/mcp");
        o.wait = Duration::from_secs(2);
        signed_in_with_refresh_token(&o, "refresh-1");

        assert_eq!(o.authorize(None, Some("expired-access")).as_deref(), Some("fresh-access"));
        let saved = o.read();
        assert_eq!(saved["tokens"]["access_token"], "fresh-access");
        // The server sent no new refresh token, so the old one is kept for the next renewal.
        assert_eq!(saved["tokens"]["refresh_token"], "refresh-1");
        let sent = bodies.lock().unwrap().join("\n");
        assert!(sent.contains("grant_type=refresh_token"), "{sent}");
        assert!(sent.contains("client_secret=secret-1"), "the secret goes with the renewal: {sent}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_renewal_with_nothing_to_renew_ends_at_once() {
        // No refresh token: the renewal gives up without holding the callback port, so Claude can
        // ask the person to sign in right away. The port is left free for the sign-in that follows.
        let (mut o, dir) = temp_oauth("nothing-to-renew");
        let free = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        o.port = free.local_addr().unwrap().port();
        drop(free);
        o.write(json!({ "tokens": { "access_token": "expired-access" } }));
        let started = std::time::Instant::now();
        assert_eq!(o.renew(None, Some("expired-access")), None);
        assert!(started.elapsed() < Duration::from_millis(500), "took {:?}", started.elapsed());
        assert!(std::net::TcpListener::bind(("127.0.0.1", o.port)).is_ok(), "the port is free again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_renewal_with_nothing_to_renew_still_waits_for_another_bridges_sign_in() {
        // Another bridge holds the port while its sign-in page is open: the renewal waits for the
        // token it saves, as before, instead of asking the person to sign in a second time.
        let (mut o, dir) = temp_oauth("nothing-to-renew-wait");
        o.write(json!({ "tokens": { "access_token": "expired-access" } }));
        let _held = hold_callback_port(&mut o);
        let file = o.file.clone();
        let server_url = o.server_url.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            let data = json!({ "serverUrl": server_url, "tokens": { "access_token": "from-the-other-bridge" } });
            std::fs::write(&file, data.to_string()).unwrap();
        });
        assert_eq!(o.renew(None, Some("expired-access")).as_deref(), Some("from-the-other-bridge"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_refused_refresh_token_is_dropped() {
        let (origin, _) = fake_token_server("some-other-token");
        let (mut o, dir) = temp_oauth("renew-refused");
        o.server_url = format!("{origin}/mcp");
        signed_in_with_refresh_token(&o, "refresh-old");

        assert_eq!(o.refresh(None), None);
        assert!(o.read()["tokens"].get("refresh_token").is_none(), "not tried again next time");
        // Nothing left to renew with: the next attempt goes straight to the browser.
        assert_eq!(o.refresh(None), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn two_claude_profiles_keep_separate_sign_ins_for_one_server() {
        let dir = std::env::temp_dir().join("cmm-oauth-profiles");
        let url = "https://ops.example/mcp";
        let work = OAuth::new(url, Some("aaaaaaaaaaaa"), &dir);
        let home = OAuth::new(url, Some("bbbbbbbbbbbb"), &dir);
        assert_ne!(work.file, home.file);
        // An entry written before profile ids keeps the file it always used: <sha256(url)[..16]>.json.
        let old = OAuth::new(url, None, &dir);
        let hex: String = Sha256::digest(url.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(old.file, dir.join("auth").join(format!("{}.json", &hex[..16])));
        assert_ne!(old.file, work.file);
    }

    #[test]
    fn every_profile_uses_the_same_callback_port_for_one_server() {
        // A server that only accepts redirect addresses it already knows refuses a new port, so the
        // port must not change with the profile, and must stay the one entries without a profile had.
        let dir = std::env::temp_dir().join("cmm-oauth-port");
        let url = "https://ops.example/mcp";
        let old = OAuth::new(url, None, &dir);
        let work = OAuth::new(url, Some("aaaaaaaaaaaa"), &dir);
        let home = OAuth::new(url, Some("bbbbbbbbbbbb"), &dir);
        let hex: String = Sha256::digest(url.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(old.port, 33400 + (u32::from_str_radix(&hex[..6], 16).unwrap() % 1000) as u16);
        assert_eq!(work.port, old.port);
        assert_eq!(home.port, old.port);
        assert_ne!(work.file, home.file);
        assert_ne!(OAuth::new("https://other.example/mcp", None, &dir).port, 0);
    }

    #[test]
    fn registers_without_a_secret_only_when_the_server_allows_it() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(choose_auth_method(&v(&[])), "none");
        assert_eq!(choose_auth_method(&v(&["none", "client_secret_post"])), "none");
        assert_eq!(choose_auth_method(&v(&["client_secret_post", "client_secret_basic"])), "client_secret_post");
        assert_eq!(choose_auth_method(&v(&["client_secret_basic"])), "client_secret_basic");
    }
}
