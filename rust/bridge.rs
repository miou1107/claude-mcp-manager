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

enum Auth {
    Token(String),
    Failed,
    Waiting, // the sign-in page is open; the background sign-in finishes the connection
}

struct Remote {
    me: Weak<Remote>,
    sign_in_grace: Duration,
    signing_in: AtomicBool, // a sign-in started by this bridge is still open in the browser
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
    // Tool name -> parameters the bridge fills with a local file (see localfile.rs). Learned from
    // the server's own tools/list responses.
    local_files: Mutex<HashMap<String, Vec<FileParam>>>,
    // tools/list requests sent and not yet answered: request id -> whether it asked for a later page.
    tool_lists: Mutex<HashMap<String, bool>>,
    home: PathBuf,
    roots: Vec<PathBuf>,
}

impl Remote {
    fn new(url: &str, profile: Option<&str>, install_dir: &Path, out: Sender<String>) -> Arc<Remote> {
        Self::with_oauth(url, OAuth::new(url, profile, install_dir), install_dir, out, SIGN_IN_GRACE)
    }

    fn with_oauth(url: &str, oauth: OAuth, install_dir: &Path, out: Sender<String>, sign_in_grace: Duration) -> Arc<Remote> {
        let token = oauth.access_token();
        Arc::new_cyclic(|me| Remote {
            me: me.clone(),
            sign_in_grace,
            signing_in: AtomicBool::new(false),
            url: url.to_string(),
            agent: crate::util::http_agent(Duration::from_secs(20)),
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
        let mut req = self
            .agent
            .post(&self.url)
            .set("content-type", "application/json")
            .set("accept", "application/json, text/event-stream");
        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            req = req.set("mcp-session-id", &sid);
        }
        if let Some(pv) = self.protocol.lock().unwrap().clone() {
            req = req.set("mcp-protocol-version", &pv);
        }
        if let Some(tok) = self.token.lock().unwrap().clone() {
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
        match self.post(init_body) {
            Ok(resp) => {
                self.consume(resp, emit);
                Ok(())
            }
            Err(ureq::Error::Status(401, resp)) => {
                let rm = www_authenticate_resource(&resp);
                let rejected = self.token.lock().unwrap().clone();
                match self.authorize_briefly(rm, rejected, Some(init_body)) {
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
                    Auth::Waiting => Err(WAITING_FOR_SIGN_IN.into()),
                    Auth::Failed => Err(
                        "this server needs you to sign in; if a sign-in page opened and failed, the server may not allow this app's redirect address"
                            .into(),
                    ),
                }
            }
            Err(e) => Err(reason(&e)),
        }
    }

    // Signs in, but gives up waiting after `sign_in_grace` so Claude gets its answer in time. When the
    // sign-in page is still open then, a background thread keeps waiting for it; with `init` (the
    // connection is not up yet) it then connects and tells Claude the tools changed.
    fn authorize_briefly(&self, rm: Option<String>, rejected: Option<String>, init: Option<&str>) -> Auth {
        if self.signing_in.load(Ordering::SeqCst) {
            return Auth::Waiting;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let oauth = self.oauth.clone();
        std::thread::spawn(move || {
            let _ = tx.send(oauth.authorize(rm.as_deref(), rejected.as_deref()));
        });
        match rx.recv_timeout(self.sign_in_grace) {
            Ok(Some(tok)) => Auth::Token(tok),
            Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Auth::Failed,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                log("bridge", "answered Claude while the sign-in page is open; the tools appear once you sign in");
                self.signing_in.store(true, Ordering::SeqCst);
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
        self.signing_in.store(false, Ordering::SeqCst);
    }

    fn settle_sign_in(&self, token: Option<String>, init: Option<String>) {
        let Some(tok) = token else {
            let r = "the sign-in was not completed; call this tool to open the sign-in page again".to_string();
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
                self.send(json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "tools": [ self.status_tool(&reason) ] }
                }));
            }
            "tools/call" => {
                let name = msg.get("params").and_then(|p| p.get("name")).and_then(|v| v.as_str()).unwrap_or("");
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
        match self.post(&msg.to_string()) {
            Ok(resp) => self.consume(resp, true),
            // A stateful server that restarted or expired its session answers 404 to every later
            // request. Reconnect with a fresh session, replay init, and retry once (issue #1).
            Err(ureq::Error::Status(404, _)) if self.session_id.lock().unwrap().is_some() => {
                self.reconnect_and_retry(msg)
            }
            Err(ureq::Error::Status(401, resp)) => {
                let rm = www_authenticate_resource(&resp);
                let rejected = self.token.lock().unwrap().clone();
                match self.authorize_briefly(rm, rejected, None) {
                    Auth::Token(tok) => {
                        *self.token.lock().unwrap() = Some(tok);
                        match self.post(&msg.to_string()) {
                            Ok(resp) => self.consume(resp, true),
                            Err(e) => self.reply_error(msg, &format!("Sign-in to {} failed: {}", host(&self.url), reason(&e))),
                        }
                    }
                    Auth::Waiting => self.reply_error(
                        msg,
                        &format!("Sign in to {} on the page that opened in your browser, then try again", host(&self.url)),
                    ),
                    Auth::Failed => self.reply_error(msg, &format!("Sign-in to {} was not completed", host(&self.url))),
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
        assert!(matches!(&*remote.state.lock().unwrap(), Conn::Down(r) if r.contains("not completed")));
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

pub fn run_bridge(url: &str, profile: Option<&str>, install_dir: &Path) {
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

    let remote = Remote::new(target.as_str(), profile, install_dir, tx);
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
