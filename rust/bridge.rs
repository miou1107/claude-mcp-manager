// `bridge <url>`: Claude starts this as a stdio MCP server; every JSON-RPC message from Claude is
// forwarded to the remote server over Streamable HTTP and every reply written back to Claude on
// stdout. If the server answers 401 the OAuth sign-in runs once and the request is retried.
use crate::oauth::OAuth;
use crate::util::log;
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;
use std::time::Duration;

struct Remote {
    url: String,
    agent: ureq::Agent,
    oauth: OAuth,
    session_id: Mutex<Option<String>>,
    token: Mutex<Option<String>>,
    protocol: Mutex<Option<String>>,
    out: Sender<String>,
    connected: AtomicBool,
    install_dir: PathBuf,
}

impl Remote {
    fn send_out(&self, v: &Value) {
        self.on_connected();
        // A server message that carries the negotiated protocol version: remember it.
        if let Some(pv) = v.get("result").and_then(|r| r.get("protocolVersion")).and_then(|p| p.as_str()) {
            *self.protocol.lock().unwrap() = Some(pv.to_string());
        }
        let _ = self.out.send(v.to_string());
    }

    // Claude starts the bridge every time it opens, so this is how people who never reopen the
    // manager page get updates. Runs at most once a day, only after the connection is up.
    fn on_connected(&self) {
        if self.connected.swap(true, Ordering::SeqCst) {
            return;
        }
        if std::env::var("CMM_NO_UPDATE").is_ok() {
            return;
        }
        let dir = self.install_dir.clone();
        if !crate::updater::should_check(&dir) {
            return;
        }
        std::thread::spawn(move || {
            let r = crate::updater::check_for_update(crate::version::VERSION);
            log("bridge", &format!("update check: {r}"));
        });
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

    // Reads a Streamable-HTTP response: capture the session id, then emit the JSON or SSE messages.
    fn consume(&self, resp: ureq::Response) {
        if let Some(sid) = resp.header("mcp-session-id") {
            *self.session_id.lock().unwrap() = Some(sid.to_string());
        }
        if resp.status() == 202 {
            return; // notification / response accepted, no body
        }
        let ctype = resp.header("content-type").unwrap_or("").to_lowercase();
        if ctype.contains("text/event-stream") {
            let reader = std::io::BufReader::new(resp.into_reader());
            let mut data = String::new();
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if line.is_empty() {
                    self.emit_sse(&data);
                    data.clear();
                } else if let Some(rest) = line.strip_prefix("data:") {
                    if !data.is_empty() {
                        data.push('\n');
                    }
                    data.push_str(rest.trim_start());
                }
            }
            self.emit_sse(&data);
        } else {
            let mut body = String::new();
            let _ = resp.into_reader().take(16 * 1024 * 1024).read_to_string(&mut body);
            if let Ok(v) = serde_json::from_str::<Value>(&body) {
                self.send_out(&v);
            }
        }
    }

    fn emit_sse(&self, data: &str) {
        let data = data.trim();
        if data.is_empty() {
            return;
        }
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            self.send_out(&v);
        }
    }

    // Forwards one message, signing in once if the server asks for authorization.
    fn forward(&self, msg: &Value) {
        let body = msg.to_string();
        match self.post(&body) {
            Ok(resp) => self.consume(resp),
            Err(ureq::Error::Status(401, resp)) => {
                let resource_metadata = www_authenticate_resource(&resp);
                log("bridge", "server requires sign-in");
                match self.oauth.authorize(resource_metadata.as_deref()) {
                    Some(tok) => {
                        *self.token.lock().unwrap() = Some(tok);
                        match self.post(&body) {
                            Ok(resp) => self.consume(resp),
                            Err(e) => self.reply_error(msg, &format!("Sign-in to {} failed: {e}", host(&self.url))),
                        }
                    }
                    None => self.reply_error(msg, &format!("Sign-in to {} was not completed", host(&self.url))),
                }
            }
            Err(ureq::Error::Status(code, _)) => {
                self.reply_error(msg, &format!("{} returned HTTP {code}", host(&self.url)))
            }
            Err(ureq::Error::Transport(t)) => {
                self.reply_error(msg, &format!("Cannot reach {}: {t}", host(&self.url)))
            }
        }
    }

    fn reply_error(&self, msg: &Value, message: &str) {
        log("bridge", message);
        if let (Some(id), Some(_)) = (msg.get("id"), msg.get("method")) {
            if !id.is_null() {
                self.send_out(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } }));
            }
        }
    }
}

fn host(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| url.to_string())
}

fn www_authenticate_resource(resp: &ureq::Response) -> Option<String> {
    let h = resp.header("www-authenticate")?;
    // resource_metadata="https://..."
    let idx = h.find("resource_metadata")?;
    let rest = &h[idx..];
    let eq = rest.find('=')?;
    let val = rest[eq + 1..].trim_start();
    let val = val.trim_start_matches('"');
    let end = val.find('"').unwrap_or(val.len());
    Some(val[..end].to_string())
}

pub fn run_bridge(url: &str, install_dir: &Path) {
    let target = match url::Url::parse(url) {
        Ok(u) => u,
        Err(_) => {
            log("bridge", &format!("not a valid URL: {url}"));
            std::process::exit(2);
        }
    };

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    // One thread owns stdout: in bridge mode stdout carries JSON-RPC only.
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

    let oauth = OAuth::new(target.as_str(), install_dir);
    let token = oauth.access_token();
    let remote = Remote {
        url: target.to_string(),
        agent: crate::util::http_agent(Duration::from_secs(20)),
        oauth,
        session_id: Mutex::new(None),
        token: Mutex::new(token),
        protocol: Mutex::new(None),
        out: tx,
        connected: AtomicBool::new(false),
        install_dir: install_dir.to_path_buf(),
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

    drop(remote); // closes the channel so the writer thread ends
    let _ = writer.join();
}
