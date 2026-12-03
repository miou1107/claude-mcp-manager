// `bridge <url>`: Claude starts this as a stdio MCP server; every JSON-RPC message from Claude is
// forwarded to the remote server over Streamable HTTP and every reply written back on stdout.
//
// If the remote cannot be reached (server down, network error, sign-in rejected or needed) the
// bridge does NOT exit. It answers `initialize` and `tools/list` itself with one tool,
// `connection_status`, whose description says why. Calling that tool retries; once it connects the
// bridge switches to forwarding and tells Claude the tool list changed. This way Claude shows the
// server with a clear reason instead of marking it "not installed" (issue #5).
use crate::localfile::{self, FileParam};
use crate::oauth::OAuth;
use crate::util::log;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

enum Conn {
    Pending,
    Live,
    Down(String), // the reason, shown to the user through the status tool
}

// How long the bridge waits for a sign-in before it answers Claude anyway. Claude gives up on a
// server that has not answered `initialize` after about a minute and starts it again a few minutes
// later, which opened a new sign-in page every time (people saw the OPS sign-in page come back every
// two minutes, and a page finished late reached a bridge that was already gone). Renewing a saved
// sign-in takes a second or two, so that still finishes inside this time; a sign-in in the browser
// carries on in the background and the server's tools appear once it is done.
const SIGN_IN_GRACE: Duration = Duration::from_secs(15);

const WAITING_FOR_SIGN_IN: &str =
    "waiting for you to sign in on the page that opened in your browser; the server's tools appear once you do";

const RENEWING: &str = "renewing the sign-in; the server's tools appear once it is done";

// The saved sign-in has run out and cannot be renewed without the browser. The bridge never opens
// the sign-in page on its own (people saw it pop up uninvited): it offers the sign_in tool, and the
// tool's description tells Claude to ask first.
const NEEDS_SIGN_IN: &str = "the sign-in has expired";

// A server that takes an API key, without one saved yet. Claude passes the message on as it is.
const NO_KEY: &str = "no Key has been entered for this server yet. Tell the user, in their language, \
     「此服務尚未填入 Key，請到 MCP 管理工具填寫」 (this server has no Key yet; enter it in Claude MCP Manager). \
     Once they have entered it, call this tool to connect";

const KEY_REFUSED: &str = "the server refused the saved Key. Tell the user to enter a new Key for this server in Claude MCP Manager; \
     once they have, call this tool to connect";

// Renew a token this long before it runs out, so a request never fails with an old one.
const RENEW_MARGIN: Duration = Duration::from_secs(120);

enum Auth {
    Token(String),
    Failed,
    Waiting, // the sign-in page is open; the background sign-in finishes the connection
}

struct Remote {
    me: Weak<Remote>,
    sign_in_grace: Duration,
    signing_in: AtomicBool, // a sign-in started by this bridge is still open in the browser
    resource_metadata: Mutex<Option<String>>, // from the server's last 401, for a later sign-in
    browser_open: AtomicBool, // the open sign-in (signing_in) is a page in the browser, not a renewal
    url: String,
    agent: ureq::Agent,
    oauth: OAuth,
    session_id: Mutex<Option<String>>,
    token: Mutex<Option<String>>,
    protocol: Mutex<Option<String>>,
    out: Sender<String>,
    state: Mutex<Conn>,
    init_request: Mutex<Option<Value>>, // the first initialize, replayed when reconnecting
    initialized: Mutex<Option<Value>>,  // the initialized notification, replayed after reconnecting
    update_checked: AtomicBool,
    install_dir: PathBuf,
    // Where the server takes an API key, and the key read from the keychain (re-read when refused).
    key: Option<crate::apikey::KeySpec>,
    key_value: Mutex<Option<String>>,
    profile: Option<String>,
    // Tool name -> parameters the bridge fills with a local file (see localfile.rs). Learned from
    // the server's own tools/list responses.
    local_files: Mutex<HashMap<String, Vec<FileParam>>>,
    // tools/list requests sent and not yet answered: request id -> whether it asked for a later page.
    tool_lists: Mutex<HashMap<String, bool>>,
    home: PathBuf,
    roots: Vec<PathBuf>,
}

impl Remote {
    fn new(url: &str, profile: Option<&str>, key: Option<crate::apikey::KeySpec>, install_dir: &Path, out: Sender<String>) -> Arc<Remote> {
        Self::build(url, OAuth::new(url, profile, install_dir), install_dir, out, SIGN_IN_GRACE, profile, key)
    }

    // Reads the API key again (the person may have entered a new one). True when it changed.
    fn reload_key(&self) -> bool {
        let fresh = crate::apikey::get(self.profile.as_deref(), &self.url);
        let mut cur = self.key_value.lock().unwrap();
        let changed = fresh.is_some() && *cur != fresh;
        *cur = fresh;
        changed
    }

    #[cfg(test)]
    fn with_oauth(url: &str, oauth: OAuth, install_dir: &Path, out: Sender<String>, sign_in_grace: Duration) -> Arc<Remote> {
        Self::build(url, oauth, install_dir, out, sign_in_grace, None, None)
    }

    fn build(
        url: &str,
        oauth: OAuth,
        install_dir: &Path,
        out: Sender<String>,
        sign_in_grace: Duration,
        profile: Option<&str>,
        key: Option<crate::apikey::KeySpec>,
    ) -> Arc<Remote> {
        // A Key must not follow a redirect to another host.
        let agent = if key.is_some() {
            crate::util::http_agent_no_redirects(Duration::from_secs(20))
        } else {
            crate::util::http_agent(Duration::from_secs(20))
        };
        // A server that takes an API key gets the key, never a sign-in token.
        let key_value = key.as_ref().and_then(|_| crate::apikey::get(profile, url));
        let token = if key.is_some() { None } else { oauth.access_token() };
        Arc::new_cyclic(|me| Remote {
            me: me.clone(),
            sign_in_grace,
            signing_in: AtomicBool::new(false),
            resource_metadata: Mutex::new(None),
            browser_open: AtomicBool::new(false),
            url: url.to_string(),
            agent,
            oauth,
            session_id: Mutex::new(None),
            token: Mutex::new(token),
            protocol: Mutex::new(None),
            out,
            state: Mutex::new(Conn::Pending),
            init_request: Mutex::new(None),
            initialized: Mutex::new(None),
            update_checked: AtomicBool::new(false),
            install_dir: install_dir.to_path_buf(),
            key,
            key_value: Mutex::new(key_value),
            profile: profile.map(String::from),
            local_files: Mutex::new(HashMap::new()),
            tool_lists: Mutex::new(HashMap::new()),
            home: crate::platform::home(),
            roots: localfile::roots(&crate::platform::home()),
        })
    }

    fn send(&self, v: Value) {
        let _ = self.out.send(v.to_string());
    }

    fn send_out(&self, v: &Value) {
        if let Some(pv) = v.get("result").and_then(|r| r.get("protocolVersion")).and_then(|p| p.as_str()) {
            *self.protocol.lock().unwrap() = Some(pv.to_string());
        }
        // Learn local-file parameters only from answers to our own tools/list requests. A first page
        // replaces what we knew; a later page (sent with a cursor) adds to it.
        let id = v.get("id").map(|i| i.to_string());
        let later_page = id.and_then(|id| self.tool_lists.lock().unwrap().remove(&id));
        if let (Some(later_page), Some(result)) = (later_page, v.get("result")) {
            let found = localfile::scan_tools(result);
            let mut known = self.local_files.lock().unwrap();
            if !later_page {
                known.clear();
            }
            known.extend(found);
        }
        let _ = self.out.send(v.to_string());
    }

    fn post(&self, body: &str) -> Result<ureq::Response, ureq::Error> {
        let key = self.key.as_ref().zip(self.key_value.lock().unwrap().clone());
        let url = match &key {
            Some((spec, k)) => spec.url(&self.url, k),
            None => self.url.clone(),
        };
        let mut req = self
            .agent
            .post(&url)
            .set("content-type", "application/json")
            .set("accept", "application/json, text/event-stream");
        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            req = req.set("mcp-session-id", &sid);
        }
        if let Some(pv) = self.protocol.lock().unwrap().clone() {
            req = req.set("mcp-protocol-version", &pv);
        }
        if let Some((spec, k)) = &key {
            req = spec.apply(req, k);
        } else if let Some(tok) = self.token.lock().unwrap().clone() {
            req = req.set("authorization", &format!("Bearer {tok}"));
        }
        req.send_string(body)
    }

    // Reads a Streamable-HTTP response: capture the session id, then (when `emit`) write the JSON or
    // SSE messages back to Claude. `emit` is false for a replayed initialize, whose response is dropped.
    fn consume(&self, resp: ureq::Response, emit: bool) {
        if let Some(sid) = resp.header("mcp-session-id") {
            *self.session_id.lock().unwrap() = Some(sid.to_string());
        }
        if resp.status() == 202 {
            return;
        }
        let ctype = resp.header("content-type").unwrap_or("").to_lowercase();
        if ctype.contains("text/event-stream") {
            let reader = std::io::BufReader::new(resp.into_reader());
            let mut data = String::new();
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if line.is_empty() {
                    self.emit_sse(&data, emit);
                    data.clear();
                } else if let Some(rest) = line.strip_prefix("data:") {
                    if !data.is_empty() {
                        data.push('\n');
                    }
                    data.push_str(rest.trim_start());
                }
            }
            self.emit_sse(&data, emit);
        } else {
            let mut body = String::new();
            let _ = resp.into_reader().take(16 * 1024 * 1024).read_to_string(&mut body);
            if emit {
                if let Ok(v) = serde_json::from_str::<Value>(&body) {
                    self.send_out(&v);
                }
            } else if let Ok(v) = serde_json::from_str::<Value>(&body) {
                // Still capture the negotiated protocol version from a dropped response.
                if let Some(pv) = v.get("result").and_then(|r| r.get("protocolVersion")).and_then(|p| p.as_str()) {
                    *self.protocol.lock().unwrap() = Some(pv.to_string());
                }
            }
        }
    }

    fn emit_sse(&self, data: &str, emit: bool) {
        let data = data.trim();
        if data.is_empty() {
            return;
        }
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            if emit {
                self.send_out(&v);
            } else if let Some(pv) = v.get("result").and_then(|r| r.get("protocolVersion")).and_then(|p| p.as_str()) {
                *self.protocol.lock().unwrap() = Some(pv.to_string());
            }
        }
    }

    // Posts the initialize message and reports success or a short, human reason for failure.
    // When `emit`, the server's initialize response is relayed to Claude.
    fn try_connect(&self, init_body: &str, emit: bool) -> Result<(), String> {
        if self.key.is_some() {
            return self.try_connect_with_key(init_body, emit);
        }
        match self.post(init_body) {
            Ok(resp) => {
                self.consume(resp, emit);
                Ok(())
            }
            Err(ureq::Error::Status(401, resp)) => {
                let rm = self.note_resource(&resp);
                let rejected = self.token.lock().unwrap().clone();
                match self.authorize_briefly(rm, rejected, Some(init_body), false) {
                    Auth::Token(tok) => {
                        *self.token.lock().unwrap() = Some(tok);
                        match self.post(init_body) {
                            Ok(resp) => {
                                self.consume(resp, emit);
                                Ok(())
                            }
                            Err(e) => Err(reason(&e)),
                        }
                    }
                    Auth::Waiting if self.browser_open.load(Ordering::SeqCst) => Err(WAITING_FOR_SIGN_IN.into()),
                    Auth::Waiting => Err(RENEWING.into()),
                    Auth::Failed => Err(NEEDS_SIGN_IN.into()),
                }
            }
            Err(e) => Err(reason(&e)),
        }
    }

    // A server that takes an API key: no key yet, or a key the server refuses, ends the attempt with a
    // reason Claude passes on. The key is read again first, in case the person just entered it.
    fn try_connect_with_key(&self, init_body: &str, emit: bool) -> Result<(), String> {
        if self.key_value.lock().unwrap().is_none() {
            self.reload_key();
        }
        if self.key_value.lock().unwrap().is_none() {
            return Err(NO_KEY.into());
        }
        let mut retried = false;
        loop {
            match self.post(init_body) {
                Ok(resp) => {
                    self.consume(resp, emit);
                    return Ok(());
                }
                Err(ureq::Error::Status(401 | 403, _)) => {
                    if !retried && self.reload_key() {
                        retried = true;
                        continue;
                    }
                    return Err(KEY_REFUSED.into());
                }
                Err(e) => return Err(reason(&e)),
            }
        }
    }

    // Signs in, but gives up waiting after `sign_in_grace` so Claude gets its answer in time. When the
    // sign-in page is still open then, a background thread keeps waiting for it; with `init` (the
    // connection is not up yet) it then connects and tells Claude the tools changed.
    //
    // `browser` is true only when the person agreed to sign in (the sign_in tool); otherwise this
    // only renews the saved sign-in and fails when that is not possible.
    fn authorize_briefly(&self, rm: Option<String>, rejected: Option<String>, init: Option<&str>, browser: bool) -> Auth {
        if self.signing_in.load(Ordering::SeqCst) {
            return Auth::Waiting;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let oauth = self.oauth.clone();
        std::thread::spawn(move || {
            let token = if browser {
                oauth.authorize(rm.as_deref(), rejected.as_deref())
            } else {
                oauth.renew(rm.as_deref(), rejected.as_deref())
            };
            let _ = tx.send(token);
        });
        match rx.recv_timeout(self.sign_in_grace) {
            Ok(Some(tok)) => Auth::Token(tok),
            Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Auth::Failed,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                log("bridge", "answered Claude while the sign-in is still open; the tools appear once it finishes");
                self.signing_in.store(true, Ordering::SeqCst);
                self.browser_open.store(browser, Ordering::SeqCst);
                let me = self.me.clone();
                let init = init.map(String::from);
                std::thread::spawn(move || {
                    let result = rx.recv().ok().flatten();
                    if let Some(remote) = me.upgrade() {
                        remote.finish_sign_in(result, init);
                    }
                });
                Auth::Waiting
            }
        }
    }

    // The end of a sign-in that outlasted `sign_in_grace`. `signing_in` stays set until the outcome
    // is recorded, so a retry from Claude in the meantime waits instead of connecting a second time.
    fn finish_sign_in(&self, token: Option<String>, init: Option<String>) {
        self.settle_sign_in(token, init);
        self.browser_open.store(false, Ordering::SeqCst);
        self.signing_in.store(false, Ordering::SeqCst);
    }

    // Remembers where the server publishes its sign-in settings, for a sign-in Claude asks for later.
    fn note_resource(&self, resp: &ureq::Response) -> Option<String> {
        let rm = www_authenticate_resource(resp);
        if rm.is_some() {
            *self.resource_metadata.lock().unwrap() = rm.clone();
        }
        rm.or_else(|| self.resource_metadata.lock().unwrap().clone())
    }

    // Renews the access token shortly before it runs out, so the next request does not fail with it.
    fn renew_if_due(&self) {
        if self.signing_in.load(Ordering::SeqCst) || !self.oauth.due(RENEW_MARGIN) {
            return;
        }
        let rejected = self.token.lock().unwrap().clone();
        let rm = self.resource_metadata.lock().unwrap().clone();
        if let Some(tok) = self.oauth.renew(rm.as_deref(), rejected.as_deref()) {
            *self.token.lock().unwrap() = Some(tok);
        }
    }

    // The sign-in has run out and cannot be renewed: offer the sign_in tool instead of the server's
    // tools, and have Claude list them again.
    fn mark_needs_sign_in(&self) {
        log("bridge", "the sign-in has expired; Claude will ask before opening the sign-in page");
        *self.session_id.lock().unwrap() = None;
        *self.state.lock().unwrap() = Conn::Down(NEEDS_SIGN_IN.into());
        self.send(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
    }

    fn sign_in_tool(&self) -> Value {
        json!({
            "name": "sign_in",
            "description": format!(
                "The sign-in to {} has expired, so its tools are unavailable. Before calling this tool, ask the user whether \
                 to sign in again (in their language, for example 「登入已過期，要重新登入嗎？」) and wait for their answer. \
                 Call it only if they agree: it opens the sign-in page in their browser. If they decline, do not call it.",
                host(&self.url)
            ),
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        })
    }

    // The person agreed to sign in again: open the sign-in page, and connect once it is done.
    fn sign_in_now(&self, id: Option<Value>) {
        let init = self.init_request.lock().unwrap().clone().map(|v| v.to_string());
        let rm = self.resource_metadata.lock().unwrap().clone();
        let rejected = self.token.lock().unwrap().clone();
        let reply = |text: String, error: bool| {
            self.send(json!({
                "jsonrpc": "2.0", "id": id,
                "result": { "isError": error, "content": [ { "type": "text", "text": text } ] }
            }));
        };
        match self.authorize_briefly(rm, rejected, init.as_deref(), true) {
            Auth::Token(tok) => {
                *self.token.lock().unwrap() = Some(tok);
                let connected = match &init {
                    Some(init) => self.try_connect(init, false),
                    None => Err("no initialize to replay".into()),
                };
                match connected {
                    Ok(()) => {
                        if let Some(note) = self.initialized.lock().unwrap().clone() {
                            let _ = self.post(&note.to_string());
                        }
                        self.mark_connected();
                        reply("Signed in. The server's tools are now available.".into(), false);
                    }
                    Err(r) => {
                        *self.state.lock().unwrap() = Conn::Down(r.clone());
                        reply(format!("Signed in, but could not connect: {r}"), true);
                    }
                }
                self.send(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
            }
            Auth::Waiting if !self.browser_open.load(Ordering::SeqCst) => reply(
                "The sign-in is being renewed in the background. Try the user's request again in a few seconds.".into(),
                true,
            ),
            Auth::Waiting => {
                {
                    let mut state = self.state.lock().unwrap();
                    if !matches!(*state, Conn::Live) {
                        *state = Conn::Down(WAITING_FOR_SIGN_IN.into());
                    }
                }
                reply(
                    "The sign-in page is now open in the user's browser. Tell the user it has opened; once they finish \
                     signing in, this server's tools become available and you can carry on with their request."
                        .into(),
                    false,
                );
            }
            Auth::Failed => reply(
                "The sign-in was not completed. If a sign-in page opened and failed, the server may not allow this app's redirect address."
                    .into(),
                true,
            ),
        }
    }

    fn settle_sign_in(&self, token: Option<String>, init: Option<String>) {
        let Some(tok) = token else {
            let r = NEEDS_SIGN_IN.to_string();
            log("bridge", &r);
            let mut state = self.state.lock().unwrap();
            if !matches!(*state, Conn::Live) {
                *state = Conn::Down(r);
                drop(state);
                // Claude still shows the "waiting for you to sign in" description; have it read the new one.
                self.send(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
            }
            return;
        };
        *self.token.lock().unwrap() = Some(tok);
        let Some(init) = init else { return };
        // Claude must have its answer to `initialize` first (see first_message).
        while matches!(*self.state.lock().unwrap(), Conn::Pending) {
            crate::util::sleep_ms(50);
        }
        // Still connected with a session: nothing to redo. A session that expired while this sign-in
        // was open (reconnect_and_retry) has no session id, and is connected again here.
        let was_live = matches!(*self.state.lock().unwrap(), Conn::Live);
        if was_live && self.session_id.lock().unwrap().is_some() {
            return;
        }
        match self.post(&init) {
            Ok(resp) => {
                self.consume(resp, false);
                if let Some(note) = self.initialized.lock().unwrap().clone() {
                    let _ = self.post(&note.to_string());
                }
                self.mark_connected();
                log("bridge", "connected after sign-in");
                if !was_live {
                    self.send(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
                }
            }
            Err(e) => {
                let r = reason(&e);
                log("bridge", &format!("cannot connect after sign-in: {r}"));
                *self.state.lock().unwrap() = Conn::Down(r);
                self.send(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
            }
        }
    }

    fn mark_connected(&self) {
        *self.state.lock().unwrap() = Conn::Live;
        self.update_check_once();
    }

    fn status_tool(&self, reason: &str) -> Value {
        json!({
            "name": "connection_status",
            "description": format!("This MCP server is not connected: {reason}. Call this tool to try again."),
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        })
    }

    // Handles a message while the connection is down: answer locally, and retry when the status tool
    // is called.
    fn handle_down(&self, msg: &Value, reason: String) {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        match method {
            "initialize" => {
                let pv = msg
                    .get("params")
                    .and_then(|p| p.get("protocolVersion"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("2025-06-18");
                self.send(json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "protocolVersion": pv,
                        "capabilities": { "tools": { "listChanged": true } },
                        "serverInfo": { "name": format!("{} (not connected)", host(&self.url)), "version": "" }
                    }
                }));
            }
            "tools/list" => {
                let tool = if reason == NEEDS_SIGN_IN { self.sign_in_tool() } else { self.status_tool(&reason) };
                self.send(json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "tools": [ tool ] }
                }));
            }
            "tools/call" => {
                let name = msg.get("params").and_then(|p| p.get("name")).and_then(|v| v.as_str()).unwrap_or("");
                if name == "sign_in" && reason == NEEDS_SIGN_IN && self.key.is_none() {
                    self.sign_in_now(id);
                    return;
                }
                if reason == NEEDS_SIGN_IN {
                    let text = format!(
                        "The sign-in to {} has expired. Ask the user whether to sign in again; if they agree, call the sign_in tool.",
                        host(&self.url)
                    );
                    self.send(json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": { "isError": true, "content": [ { "type": "text", "text": text } ] }
                    }));
                    return;
                }
                if name != "connection_status" {
                    self.send(json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": { "isError": true, "content": [ { "type": "text", "text": format!("Not connected: {reason}") } ] }
                    }));
                    return;
                }
                // Retry: replay the stored initialize (response dropped).
                let init = self.init_request.lock().unwrap().clone();
                let result = match init {
                    Some(init) => self.try_connect(&init.to_string(), false),
                    None => Err("no initialize to replay".into()),
                };
                match result {
                    Ok(()) => {
                        self.mark_connected();
                        self.send(json!({
                            "jsonrpc": "2.0", "id": id,
                            "result": { "content": [ { "type": "text", "text": "Connected. The server's tools are now available." } ] }
                        }));
                        // Tell Claude to list tools again (it will now reach the real server).
                        self.send(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
                    }
                    Err(new_reason) => {
                        // A background sign-in may have connected in the meantime; keep that.
                        let mut state = self.state.lock().unwrap();
                        if !matches!(*state, Conn::Live) {
                            *state = Conn::Down(new_reason.clone());
                        }
                        drop(state);
                        self.send(json!({
                            "jsonrpc": "2.0", "id": id,
                            "result": { "isError": true, "content": [ { "type": "text", "text": format!("Still not connected: {new_reason}") } ] }
                        }));
                    }
                }
            }
            "ping" => self.send(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            "server/discover" => self.send(json!({
                "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": "Method not found: server/discover" }
            })),
            _ => {
                if id.as_ref().map(|i| !i.is_null()).unwrap_or(false) {
                    self.send(json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": { "code": -32000, "message": format!("Server not connected: {reason}") }
                    }));
                }
                // notifications (no id) are dropped while down
            }
        }
    }

    // Routes one message from Claude depending on the connection state.
    fn forward(&self, msg: &Value) {
        if msg.get("method").and_then(|m| m.as_str()) == Some("tools/list") {
            if let Some(id) = msg.get("id") {
                let later_page = msg.get("params").and_then(|p| p.get("cursor")).map(|c| !c.is_null()).unwrap_or(false);
                self.tool_lists.lock().unwrap().insert(id.to_string(), later_page);
            }
        }
        // Remember the first initialize so a retry or a reconnect can replay it.
        if msg.get("method").and_then(|m| m.as_str()) == Some("initialize") {
            let mut init = self.init_request.lock().unwrap();
            if init.is_none() {
                *init = Some(msg.clone());
            }
        }
        // Remember the initialized notification so it can be replayed after a reconnect.
        if msg.get("method").and_then(|m| m.as_str()) == Some("notifications/initialized") {
            *self.initialized.lock().unwrap() = Some(msg.clone());
        }
        let phase = {
            let s = self.state.lock().unwrap();
            match &*s {
                Conn::Pending => 0,
                Conn::Live => 1,
                Conn::Down(r) => {
                    let _ = r;
                    2
                }
            }
        };
        match phase {
            0 => self.first_message(msg),
            1 => match self.with_local_files(msg) {
                Ok(Some(filled)) => self.relay(&filled),
                Ok(None) => self.relay(msg),
                Err(e) => {
                    log("bridge", &e);
                    self.send(json!({
                        "jsonrpc": "2.0", "id": msg.get("id").cloned(),
                        "result": { "isError": true, "content": [ { "type": "text", "text": e } ] }
                    }));
                }
            },
            _ => {
                let reason = if let Conn::Down(r) = &*self.state.lock().unwrap() {
                    r.clone()
                } else {
                    String::new()
                };
                self.handle_down(msg, reason);
            }
        }
    }

    // For a call to a tool with local-file parameters, returns a copy of the message with the files
    // read in. None when the message needs no change.
    fn with_local_files(&self, msg: &Value) -> Result<Option<Value>, String> {
        if msg.get("method").and_then(|m| m.as_str()) != Some("tools/call") {
            return Ok(None);
        }
        let Some(name) = msg.get("params").and_then(|p| p.get("name")).and_then(|n| n.as_str()) else {
            return Ok(None);
        };
        let Some(params) = self.local_files.lock().unwrap().get(name).cloned() else {
            return Ok(None);
        };
        let mut out = msg.clone();
        let Some(args) = out.get_mut("params").and_then(|p| p.get_mut("arguments")).and_then(|a| a.as_object_mut())
        else {
            return Ok(None);
        };
        localfile::attach(args, &params, &self.home, &self.roots)?;
        Ok(Some(out))
    }

    // The first message decides the connection. It is normally `initialize`.
    fn first_message(&self, msg: &Value) {
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        if method == "server/discover" {
            self.discover_probe(msg);
            return;
        }
        match self.try_connect(&msg.to_string(), true) {
            Ok(()) => self.mark_connected(),
            Err(r) => {
                log("bridge", &format!("cannot connect: {r}"));
                // Keep Claude's session alive by answering this first message locally. The answer goes
                // out before the state leaves Pending, so a background sign-in (which waits for that)
                // can never tell Claude the tools changed before Claude has its initialize answer.
                self.handle_down(msg, r.clone());
                *self.state.lock().unwrap() = Conn::Down(r);
            }
        }
    }

    // Newer Claude versions send `server/discover` before `initialize`. A session-based server (OPS)
    // refuses it with HTTP 400 because no session exists yet, and a server that does not know the
    // method answers with a JSON-RPC error. Neither says whether the server is reachable, so pass the
    // answer on (or "method not found") and let `initialize` decide the connection. Only a real
    // `result` means the server speaks the new protocol and is connected.
    fn discover_probe(&self, msg: &Value) {
        let not_found = || {
            if let Some(id) = msg.get("id").filter(|i| !i.is_null()) {
                self.send(json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32601, "message": "Method not found: server/discover" }
                }));
            }
        };
        let resp = match self.post(&msg.to_string()) {
            Ok(resp) => resp,
            Err(e) => {
                log("bridge", &format!("server/discover not supported ({}); waiting for initialize", reason(&e)));
                not_found();
                return;
            }
        };
        let replies = read_messages(resp);
        if let Some(ok) = replies.iter().find(|v| v.get("result").is_some()) {
            self.send_out(ok);
            self.mark_connected();
        } else if let Some(err) = replies.iter().find(|v| v.get("error").is_some()) {
            self.send_out(err);
        } else {
            not_found();
        }
    }

    // Normal operation: forward and relay. If the server errors now, tell Claude (do not exit).
    fn relay(&self, msg: &Value) {
        if self.key.is_none() {
            self.renew_if_due();
        }
        match self.post(&msg.to_string()) {
            Ok(resp) => self.consume(resp, true),
            Err(ureq::Error::Status(401 | 403, _)) if self.key.is_some() => {
                if self.reload_key() {
                    match self.post(&msg.to_string()) {
                        Ok(resp) => return self.consume(resp, true),
                        Err(e) if !matches!(e, ureq::Error::Status(401 | 403, _)) => {
                            return self.reply_error(msg, &format!("{}: {}", host(&self.url), reason(&e)))
                        }
                        Err(_) => {}
                    }
                }
                *self.session_id.lock().unwrap() = None;
                *self.state.lock().unwrap() = Conn::Down(KEY_REFUSED.into());
                self.send(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
                self.reply_error(msg, &format!("{}: {KEY_REFUSED}", host(&self.url)));
            }
            // A stateful server that restarted or expired its session answers 404 to every later
            // request. Reconnect with a fresh session, replay init, and retry once (issue #1).
            Err(ureq::Error::Status(404, _)) if self.session_id.lock().unwrap().is_some() => {
                self.reconnect_and_retry(msg)
            }
            Err(ureq::Error::Status(401, resp)) => {
                let rm = self.note_resource(&resp);
                let rejected = self.token.lock().unwrap().clone();
                match self.authorize_briefly(rm, rejected, None, false) {
                    Auth::Token(tok) => {
                        *self.token.lock().unwrap() = Some(tok);
                        match self.post(&msg.to_string()) {
                            Ok(resp) => self.consume(resp, true),
                            Err(e) => self.reply_error(msg, &format!("Sign-in to {} failed: {}", host(&self.url), reason(&e))),
                        }
                    }
                    Auth::Waiting => self.reply_error(
                        msg,
                        &format!("The sign-in to {} is being renewed; try again in a moment", host(&self.url)),
                    ),
                    Auth::Failed => {
                        self.mark_needs_sign_in();
                        let m = format!(
                            "The sign-in to {} has expired. Ask the user whether to sign in again; if they agree, call the sign_in tool.",
                            host(&self.url)
                        );
                        self.reply_error(msg, &m);
                    }
                }
            }
            Err(e) => self.reply_error(msg, &format!("{}: {}", host(&self.url), reason(&e))),
        }
    }

    // Reconnects after the remote forgot its session, then retries the original message once.
    fn reconnect_and_retry(&self, msg: &Value) {
        log("bridge", "remote session expired; reconnecting");
        *self.session_id.lock().unwrap() = None;
        let init = self.init_request.lock().unwrap().clone();
        let Some(init) = init else {
            self.reply_error(msg, &format!("{}: lost the connection", host(&self.url)));
            return;
        };
        if let Err(e) = self.try_connect(&init.to_string(), false) {
            self.reply_error(msg, &format!("{}: lost the connection and could not reconnect ({e})", host(&self.url)));
            return;
        }
        if let Some(note) = self.initialized.lock().unwrap().clone() {
            let _ = self.post(&note.to_string());
        }
        match self.post(&msg.to_string()) {
            Ok(resp) => self.consume(resp, true),
            Err(e) => self.reply_error(msg, &format!("{}: {}", host(&self.url), reason(&e))),
        }
    }

    fn reply_error(&self, msg: &Value, message: &str) {
        log("bridge", message);
        if let (Some(id), Some(_)) = (msg.get("id"), msg.get("method")) {
            if !id.is_null() {
                self.send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } }));
            }
        }
    }

    // Claude starts the bridge every time it opens, so this is how people who never reopen the
    // manager page get updates. Starts once the connection is up, then keeps looking for as long as
    // Claude keeps the bridge running, so a Claude left open all day still updates. The shared
    // last-update-check record limits the whole computer to one check per CHECK_EVERY_MS.
    fn update_check_once(&self) {
        if self.update_checked.swap(true, Ordering::SeqCst) {
            return;
        }
        if std::env::var("CMM_NO_UPDATE").is_ok() {
            return;
        }
        let dir = self.install_dir.clone();
        std::thread::spawn(move || loop {
            if crate::updater::should_check(&dir) {
                let r = crate::updater::check_for_update(crate::version::VERSION);
                log("bridge", &format!("update check: {r}"));
            }
            std::thread::sleep(Duration::from_secs(10 * 60));
        });
    }
}

// Every JSON-RPC message in a Streamable-HTTP response, whether plain JSON or an SSE stream.
fn read_messages(resp: ureq::Response) -> Vec<Value> {
    if resp.status() == 202 {
        return Vec::new();
    }
    let sse = resp.header("content-type").unwrap_or("").to_lowercase().contains("text/event-stream");
    let mut body = String::new();
    let _ = resp.into_reader().take(16 * 1024 * 1024).read_to_string(&mut body);
    if !sse {
        return serde_json::from_str::<Value>(&body).into_iter().collect();
    }
    let mut out = Vec::new();
    for event in body.split("\n\n") {
        let data: Vec<&str> = event
            .lines()
            .filter_map(|l| l.strip_prefix("data:").map(|d| d.trim_start()))
            .collect();
        if let Ok(v) = serde_json::from_str::<Value>(&data.join("\n")) {
            out.push(v);
        }
    }
    out
}

fn host(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| url.to_string())
}

// A short, human reason for a request failure.
fn reason(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("the server returned HTTP {code}"),
        ureq::Error::Transport(t) => transport_reason(&t.to_string()),
    }
}

// Maps a low-level transport error message to a short, human reason.
fn transport_reason(msg: &str) -> String {
    let s = msg.to_lowercase();
    if s.contains("dns") || s.contains("resolve") {
        "the server address could not be found".into()
    } else if s.contains("timed out") || s.contains("timeout") {
        "the server did not respond in time".into()
    } else {
        "the server could not be reached".into()
    }
}

fn www_authenticate_resource(resp: &ureq::Response) -> Option<String> {
    resource_from_header(resp.header("www-authenticate")?)
}

// Pulls the resource_metadata URL out of a WWW-Authenticate header, if present.
fn resource_from_header(h: &str) -> Option<String> {
    let idx = h.find("resource_metadata")?;
    let rest = &h[idx..];
    let eq = rest.find('=')?;
    let val = rest[eq + 1..].trim_start().trim_start_matches('"');
    let end = val.find('"').unwrap_or(val.len());
    Some(val[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A server that needs sign-in, plus its sign-in server: renewing the saved sign-in takes
    // `renew_ms`, so the test can make it outlast the bridge's grace time. MCP requests with the
    // renewed token are answered; every other one gets 401.
    fn slow_sign_in_server(renew_ms: u64) -> String {
        let fake = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://127.0.0.1:{}", fake.server_addr().to_ip().unwrap().port());
        let base = origin.clone();
        std::thread::spawn(move || {
            for mut req in fake.incoming_requests() {
                let url = req.url().to_string();
                let authorized = req
                    .headers()
                    .iter()
                    .any(|h| h.field.equiv("authorization") && h.value.as_str() == "Bearer fresh-access");
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                let json_header = tiny_http::Header::from_bytes("content-type", "application/json").unwrap();
                let resp = if url == "/.well-known/oauth-authorization-server" {
                    let meta = json!({
                        "issuer": base,
                        "authorization_endpoint": format!("{base}/authorize"),
                        "token_endpoint": format!("{base}/token"),
                    });
                    tiny_http::Response::from_string(meta.to_string()).with_header(json_header)
                } else if url == "/token" {
                    std::thread::sleep(Duration::from_millis(renew_ms));
                    let t = json!({ "access_token": "fresh-access", "token_type": "Bearer" });
                    tiny_http::Response::from_string(t.to_string()).with_header(json_header)
                } else if url == "/mcp" && authorized {
                    let msg: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                    match msg.get("id") {
                        None => tiny_http::Response::from_string("").with_status_code(202),
                        Some(id) => {
                            let result = if msg["method"] == "initialize" {
                                json!({ "protocolVersion": "2025-06-18", "capabilities": { "tools": {} }, "serverInfo": { "name": "fake" } })
                            } else {
                                json!({ "tools": [ { "name": "real_tool", "inputSchema": { "type": "object" } } ] })
                            };
                            let reply = json!({ "jsonrpc": "2.0", "id": id, "result": result });
                            let session = tiny_http::Header::from_bytes("mcp-session-id", "session-1").unwrap();
                            tiny_http::Response::from_string(reply.to_string()).with_header(json_header).with_header(session)
                        }
                    }
                } else if url == "/mcp" {
                    tiny_http::Response::from_string("").with_status_code(401)
                } else {
                    tiny_http::Response::from_string("").with_status_code(404)
                };
                let _ = req.respond(resp);
            }
        });
        origin
    }

    fn test_remote(server: &str, grace: Duration) -> (Arc<Remote>, std::sync::mpsc::Receiver<String>, PathBuf) {
        std::env::set_var("CMM_NO_UPDATE", "1");
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("cmm-bridge-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        let url = format!("{server}/mcp");
        let mut oauth = OAuth::new(&url, None, &dir);
        oauth.set_wait_for_tests(Duration::from_secs(5));
        // A free port from the system: the usual callback port can be taken by another test's server.
        let free = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        oauth.set_port_for_tests(free.local_addr().unwrap().port());
        drop(free);
        oauth.save_for_tests(json!({
            "client": { "client_id": "client-1", "token_endpoint_auth_method": "none" },
            "tokens": { "access_token": "expired-access", "refresh_token": "refresh-1" },
        }));
        let remote = Remote::with_oauth(&url, oauth, &dir, tx, grace);
        (remote, rx, dir)
    }

    fn initialize() -> Value {
        json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } })
    }

    #[test]
    fn claude_gets_its_answer_while_the_sign_in_is_still_open() {
        // Claude gives up on a server that does not answer initialize within about a minute and
        // starts it again later, opening one more sign-in page each time. The bridge must answer in
        // time, then bring the tools in once the sign-in finishes.
        let server = slow_sign_in_server(1500);
        let (remote, rx, dir) = test_remote(&server, Duration::from_millis(300));

        let started = std::time::Instant::now();
        remote.forward(&initialize());
        assert!(started.elapsed() < Duration::from_millis(1200), "took {:?}", started.elapsed());
        let first: Value = serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(first["id"], 0);
        assert!(first["result"]["serverInfo"]["name"].as_str().unwrap().contains("not connected"));
        remote.forward(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

        // The sign-in finishes in the background: Claude is told to list the tools again.
        let note: Value = serde_json::from_str(&rx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
        assert_eq!(note["method"], "notifications/tools/list_changed");
        remote.forward(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        let list: Value = serde_json::from_str(&rx.recv_timeout(Duration::from_secs(2)).unwrap()).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], "real_tool");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_that_expired_during_the_sign_in_is_connected_again_afterwards() {
        // The server forgot the session and the sign-in then outlasted the grace time: once the
        // sign-in finishes, the bridge must open a new session, or every later message fails.
        let server = slow_sign_in_server(0);
        let (remote, rx, dir) = test_remote(&server, Duration::from_millis(300));
        *remote.state.lock().unwrap() = Conn::Live;
        *remote.session_id.lock().unwrap() = None;
        remote.signing_in.store(true, Ordering::SeqCst);
        remote.finish_sign_in(Some("fresh-access".into()), Some(initialize().to_string()));
        assert_eq!(remote.session_id.lock().unwrap().as_deref(), Some("session-1"));
        assert!(matches!(*remote.state.lock().unwrap(), Conn::Live));
        assert!(!remote.signing_in.load(Ordering::SeqCst));
        assert!(rx.try_recv().is_err(), "Claude already had the tools; nothing to tell it");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sign_in_that_was_not_completed_updates_what_claude_shows() {
        let server = slow_sign_in_server(0);
        let (remote, rx, dir) = test_remote(&server, Duration::from_millis(300));
        *remote.state.lock().unwrap() = Conn::Down(WAITING_FOR_SIGN_IN.into());
        remote.finish_sign_in(None, Some(initialize().to_string()));
        assert!(matches!(&*remote.state.lock().unwrap(), Conn::Down(r) if r == NEEDS_SIGN_IN));
        let note: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(note["method"], "notifications/tools/list_changed");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_quick_renewal_still_connects_on_the_first_answer() {
        let server = slow_sign_in_server(0);
        let (remote, rx, dir) = test_remote(&server, Duration::from_secs(5));
        remote.forward(&initialize());
        let first: Value = serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(first["result"]["serverInfo"]["name"], "fake");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn recv(rx: &std::sync::mpsc::Receiver<String>) -> Value {
        serde_json::from_str(&rx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap()
    }

    // A sign-in that cannot be renewed (no refresh token) leaves the bridge offering sign_in.
    fn expired_remote(server: &str) -> (Arc<Remote>, std::sync::mpsc::Receiver<String>, PathBuf) {
        let (remote, rx, dir) = test_remote(server, Duration::from_secs(5));
        remote.oauth.save_for_tests(json!({ "tokens": { "access_token": "expired-access" } }));
        (remote, rx, dir)
    }

    #[test]
    fn an_expired_sign_in_is_offered_as_a_tool_instead_of_opening_the_browser() {
        let server = slow_sign_in_server(0);
        let (remote, rx, dir) = expired_remote(&server);
        let started = std::time::Instant::now();
        remote.forward(&initialize());
        let first = recv(&rx);
        assert!(first["result"]["serverInfo"]["name"].as_str().unwrap().contains("not connected"));
        // A browser sign-in would wait for the callback; a renewal that cannot work gives up at once.
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
        assert!(matches!(&*remote.state.lock().unwrap(), Conn::Down(r) if r == NEEDS_SIGN_IN));
        remote.forward(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        let list = recv(&rx);
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "sign_in");
        assert!(tools[0]["description"].as_str().unwrap().contains("ask the user"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_call_that_finds_the_sign_in_expired_has_claude_ask_first() {
        let server = slow_sign_in_server(0);
        let (remote, rx, dir) = expired_remote(&server);
        *remote.state.lock().unwrap() = Conn::Live;
        *remote.init_request.lock().unwrap() = Some(initialize());
        remote.forward(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "real_tool" } }));
        let note = recv(&rx);
        assert_eq!(note["method"], "notifications/tools/list_changed");
        let reply = recv(&rx);
        assert_eq!(reply["id"], 7);
        assert!(reply["error"]["message"].as_str().unwrap().contains("Ask the user whether to sign in again"));
        assert!(matches!(&*remote.state.lock().unwrap(), Conn::Down(r) if r == NEEDS_SIGN_IN));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_sign_in_tool_connects_once_the_person_agrees() {
        let server = slow_sign_in_server(0);
        let (remote, rx, dir) = test_remote(&server, Duration::from_secs(5));
        *remote.state.lock().unwrap() = Conn::Down(NEEDS_SIGN_IN.into());
        *remote.init_request.lock().unwrap() = Some(initialize());
        remote.forward(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "sign_in" } }));
        let reply = recv(&rx);
        assert_eq!(reply["id"], 3);
        assert_eq!(reply["result"]["isError"], false);
        assert!(matches!(*remote.state.lock().unwrap(), Conn::Live));
        assert_eq!(recv(&rx)["method"], "notifications/tools/list_changed");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_token_about_to_run_out_is_renewed_before_the_request() {
        let server = slow_sign_in_server(0);
        let (remote, rx, dir) = test_remote(&server, Duration::from_secs(5));
        remote.oauth.save_for_tests(json!({
            "tokens": { "access_token": "expired-access", "refresh_token": "refresh-1", "expires_at": 1 }
        }));
        *remote.state.lock().unwrap() = Conn::Live;
        remote.renew_if_due();
        assert_eq!(remote.token.lock().unwrap().as_deref(), Some("fresh-access"));
        // A token that is not about to run out is left alone.
        remote.oauth.save_for_tests(json!({ "tokens": { "access_token": "still-good", "expires_at": u64::MAX / 2 } }));
        remote.renew_if_due();
        assert_eq!(remote.token.lock().unwrap().as_deref(), Some("fresh-access"));
        remote.forward(&json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }));
        assert_eq!(recv(&rx)["result"]["tools"][0]["name"], "real_tool");
        let _ = std::fs::remove_dir_all(dir);
    }

    // A server that takes the API key "good" in the X-Key header.
    fn key_server() -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.server_addr().to_ip().unwrap());
        std::thread::spawn(move || {
            for mut req in server.incoming_requests() {
                let ok = req.headers().iter().any(|h| h.field.equiv("x-key") && h.value.as_str() == "good");
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                let msg: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                let resp = match (ok, msg.get("id")) {
                    (false, _) => tiny_http::Response::from_string("").with_status_code(401),
                    (true, None) => tiny_http::Response::from_string("").with_status_code(202),
                    (true, Some(id)) => {
                        let result = if msg["method"] == "initialize" {
                            json!({ "protocolVersion": "2025-06-18", "capabilities": { "tools": {} }, "serverInfo": { "name": "keyed" } })
                        } else {
                            json!({ "tools": [ { "name": "keyed_tool", "inputSchema": { "type": "object" } } ] })
                        };
                        let json_header = tiny_http::Header::from_bytes("content-type", "application/json").unwrap();
                        tiny_http::Response::from_string(json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
                            .with_header(json_header)
                    }
                };
                let _ = req.respond(resp);
            }
        });
        origin
    }

    fn key_remote(server: &str, saved: Option<&str>) -> (Arc<Remote>, std::sync::mpsc::Receiver<String>, PathBuf) {
        std::env::set_var("CMM_NO_UPDATE", "1");
        std::env::set_var("CMM_TEST_SECRETS_DIR", std::env::temp_dir().join(format!("cmm-keys-{}", std::process::id())));
        let dir = std::env::temp_dir().join(format!("cmm-keyed-{}-{}", std::process::id(), server.len() + server.rfind(':').unwrap_or(0)));
        let url = format!("{server}/mcp");
        let profile = format!("p-{}", server.rsplit(':').next().unwrap());
        match saved {
            Some(k) => crate::apikey::set(Some(&profile), &url, k).unwrap(),
            None => crate::apikey::delete(Some(&profile), &url),
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let spec = crate::apikey::KeySpec::parse("header:X-Key");
        let remote = Remote::build(&url, OAuth::new(&url, Some(&profile), &dir), &dir, tx, Duration::from_secs(5), Some(&profile), spec);
        (remote, rx, dir)
    }

    #[test]
    fn a_server_without_its_key_tells_claude_where_to_enter_it() {
        let server = key_server();
        let (remote, rx, dir) = key_remote(&server, None);
        remote.forward(&initialize());
        assert!(recv(&rx)["result"]["serverInfo"]["name"].as_str().unwrap().contains("not connected"));
        remote.forward(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        let list = recv(&rx);
        let d = list["result"]["tools"][0]["description"].as_str().unwrap();
        assert!(d.contains("此服務尚未填入 Key，請到 MCP 管理工具填寫"), "{d}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_saved_key_is_sent_and_a_refused_one_is_reported_until_a_new_one_is_entered() {
        let server = key_server();
        let (remote, rx, dir) = key_remote(&server, Some("wrong"));
        remote.forward(&initialize());
        recv(&rx);
        assert!(matches!(&*remote.state.lock().unwrap(), Conn::Down(r) if r == KEY_REFUSED));
        // The person enters the right key in the manager; Claude retries with the status tool.
        let profile = remote.profile.clone();
        crate::apikey::set(profile.as_deref(), &remote.url, "good").unwrap();
        remote.forward(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "connection_status" } }));
        assert_eq!(recv(&rx)["result"]["content"][0]["text"], "Connected. The server's tools are now available.");
        remote.forward(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }));
        let list = loop {
            let v = recv(&rx);
            if v.get("id").is_some() {
                break v;
            }
        };
        assert_eq!(list["result"]["tools"][0]["name"], "keyed_tool");
        crate::apikey::delete(profile.as_deref(), &remote.url);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn transport_reasons_are_human() {
        assert_eq!(transport_reason("Dns Failed: resolve dns name"), "the server address could not be found");
        assert_eq!(transport_reason("connection timed out"), "the server did not respond in time");
        assert_eq!(transport_reason("connection refused"), "the server could not be reached");
    }

    #[test]
    fn resource_metadata_is_parsed() {
        let h = "Bearer resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\", error=\"x\"";
        assert_eq!(
            resource_from_header(h).as_deref(),
            Some("https://api.example.com/.well-known/oauth-protected-resource")
        );
        assert_eq!(resource_from_header("Bearer realm=\"x\""), None);
    }
}

pub fn run_bridge(url: &str, profile: Option<&str>, key: Option<&str>, install_dir: &Path) {
    let target = match url::Url::parse(url) {
        Ok(u) => u,
        Err(_) => {
            log("bridge", &format!("not a valid URL: {url}"));
            std::process::exit(2);
        }
    };

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let writer = std::thread::spawn(move || {
        let stdout = std::io::stdout();
        for msg in rx {
            let mut lock = stdout.lock();
            if writeln!(lock, "{msg}").is_err() {
                break;
            }
            let _ = lock.flush();
        }
    });

    let key = key.and_then(crate::apikey::KeySpec::parse);
    let remote = Remote::new(target.as_str(), profile, key, install_dir, tx);
    log("bridge", &format!("started for {}", host(url)));
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(&line) {
            Ok(msg) => remote.forward(&msg),
            Err(_) => log("bridge", "ignoring a line that is not JSON"),
        }
    }

    drop(remote);
    let _ = writer.join();
}
