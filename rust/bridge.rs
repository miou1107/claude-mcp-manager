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
use std::sync::Mutex;
use std::time::Duration;

enum Conn {
    Pending,
    Live,
    Down(String), // the reason, shown to the user through the status tool
}

struct Remote {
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
                match self.oauth.authorize(rm.as_deref(), rejected.as_deref()) {
                    Some(tok) => {
                        *self.token.lock().unwrap() = Some(tok);
                        match self.post(init_body) {
                            Ok(resp) => {
                                self.consume(resp, emit);
                                Ok(())
                            }
                            Err(e) => Err(reason(&e)),
                        }
                    }
                    None => Err(
                        "this server needs you to sign in; if a sign-in page opened and failed, the server may not allow this app's redirect address"
                            .into(),
                    ),
                }
            }
            Err(e) => Err(reason(&e)),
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
                        *self.state.lock().unwrap() = Conn::Down(new_reason.clone());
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
                *self.state.lock().unwrap() = Conn::Down(r.clone());
                // Keep Claude's session alive by answering this first message locally.
                self.handle_down(msg, r);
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
                match self.oauth.authorize(rm.as_deref(), rejected.as_deref()) {
                    Some(tok) => {
                        *self.token.lock().unwrap() = Some(tok);
                        match self.post(&msg.to_string()) {
                            Ok(resp) => self.consume(resp, true),
                            Err(e) => self.reply_error(msg, &format!("Sign-in to {} failed: {}", host(&self.url), reason(&e))),
                        }
                    }
                    None => self.reply_error(msg, &format!("Sign-in to {} was not completed", host(&self.url))),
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

    let oauth = OAuth::new(target.as_str(), profile, install_dir);
    let token = oauth.access_token();
    let remote = Remote {
        url: target.to_string(),
        agent: crate::util::http_agent(Duration::from_secs(20)),
        oauth,
        session_id: Mutex::new(None),
        token: Mutex::new(token),
        protocol: Mutex::new(None),
        out: tx,
        state: Mutex::new(Conn::Pending),
        init_request: Mutex::new(None),
        initialized: Mutex::new(None),
        update_checked: AtomicBool::new(false),
        install_dir: install_dir.to_path_buf(),
        local_files: Mutex::new(HashMap::new()),
        tool_lists: Mutex::new(HashMap::new()),
        home: crate::platform::home(),
        roots: localfile::roots(&crate::platform::home()),
    };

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
