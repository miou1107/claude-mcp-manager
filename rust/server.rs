// HTTP server behind the manager page. Binds to 127.0.0.1 only; every /api call needs the session
// token and a local Host header, so other sites in the browser cannot reach it.
use crate::{account, claude_app, config, platform};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response};

const UI_HTML: &str = include_str!("../src/ui/index.html");
const LOGO_SVG: &str = include_str!("../assets/logo.svg");
const MAX_BODY: usize = 64 * 1024;

pub struct Ctx {
    pub token: String,
    pub exe: PathBuf,
    pub port: u16,
    pub last_beat: Arc<AtomicU64>,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

type Resp = Response<std::io::Cursor<Vec<u8>>>;

fn json_resp(status: u16, v: &Value) -> Resp {
    Response::from_string(v.to_string())
        .with_status_code(status)
        .with_header(header("content-type", "application/json; charset=utf-8"))
        .with_header(header("cache-control", "no-store"))
}

fn header_value(req: &Request, name: &str) -> String {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default()
}

fn build_state(exe: &std::path::Path) -> Value {
    let list: Vec<Value> = platform::claude_profiles()
        .into_iter()
        .map(|p| {
            let account = account::read_account(&p.dir)
                .map(|a| json!({ "email": a.email }))
                .unwrap_or(Value::Null);
            match config::read_profile(&p.dir, exe) {
                Ok(data) => json!({
                    "name": p.name,
                    "account": account,
                    "entries": data.entries,
                    "extensions": data.extensions,
                }),
                Err(e) => json!({
                    "name": p.name,
                    "account": account,
                    "entries": [],
                    "extensions": [],
                    "error": e.code,
                }),
            }
        })
        .collect();
    json!({ "profiles": list })
}

fn find_dir(name: &str) -> Result<PathBuf, ()> {
    platform::claude_profiles().into_iter().find(|p| p.name == name).map(|p| p.dir).ok_or(())
}

// Maps a config result into an HTTP response.
fn config_result(r: Result<String, config::ConfigError>) -> Resp {
    match r {
        Ok(name) => json_resp(200, &json!({ "name": name })),
        Err(e) => json_resp(400, &json!({ "error": e.code })),
    }
}

pub fn handle(mut req: Request, ctx: &Ctx) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();
    let method = req.method().clone();
    let host = header_value(&req, "host");

    let host_ok = host == format!("127.0.0.1:{}", ctx.port) || host == format!("localhost:{}", ctx.port);
    if !host_ok {
        let _ = req.respond(json_resp(403, &json!({ "error": "forbidden" })));
        return;
    }

    if path == "/api/ping" {
        let _ = req.respond(json_resp(200, &json!({ "app": platform::APP_ID })));
        return;
    }

    if path == "/favicon.svg" && method == Method::Get {
        let resp = Response::from_string(LOGO_SVG)
            .with_header(header("content-type", "image/svg+xml"))
            .with_header(header("cache-control", "max-age=86400"));
        let _ = req.respond(resp);
        return;
    }

    if path == "/" && method == Method::Get {
        let resp = Response::from_string(UI_HTML)
            .with_header(header("content-type", "text/html; charset=utf-8"))
            .with_header(header("cache-control", "no-store"))
            .with_header(header(
                "content-security-policy",
                "default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'",
            ))
            .with_header(header("x-frame-options", "DENY"));
        let _ = req.respond(resp);
        return;
    }

    if !path.starts_with("/api/") {
        let _ = req.respond(json_resp(404, &json!({ "error": "not_found" })));
        return;
    }

    if header_value(&req, "x-cmm-token") != ctx.token {
        let _ = req.respond(json_resp(403, &json!({ "error": "forbidden" })));
        return;
    }
    ctx.last_beat.store(now_ms(), Ordering::SeqCst);

    // Read a bounded body for the routes that need it.
    let mut body = String::new();
    {
        let mut reader = req.as_reader().take(MAX_BODY as u64 + 1);
        let _ = reader.read_to_string(&mut body);
    }
    if body.len() > MAX_BODY {
        let _ = req.respond(json_resp(413, &json!({ "error": "too_large" })));
        return;
    }
    let parsed: Value = if body.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str(&body) {
            Ok(v) => v,
            Err(_) => {
                let _ = req.respond(json_resp(400, &json!({ "error": "bad_json" })));
                return;
            }
        }
    };

    let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();

    let resp = match (path.as_str(), &method) {
        ("/api/heartbeat", Method::Post) => json_resp(200, &json!({ "ok": true })),
        ("/api/state", Method::Get) => json_resp(200, &build_state(&ctx.exe)),
        ("/api/entries", Method::Post) => match find_dir(&s(&parsed, "profile")) {
            Ok(dir) => config_result(config::add_entry(&dir, &s(&parsed, "name"), &s(&parsed, "url"), &ctx.exe)),
            Err(_) => json_resp(400, &json!({ "error": "unknown_profile" })),
        },
        ("/api/entries", Method::Put) => match find_dir(&s(&parsed, "profile")) {
            Ok(dir) => config_result(config::edit_entry(
                &dir,
                &s(&parsed, "oldName"),
                &s(&parsed, "name"),
                &s(&parsed, "url"),
                &ctx.exe,
            )),
            Err(_) => json_resp(400, &json!({ "error": "unknown_profile" })),
        },
        ("/api/entries", Method::Delete) => match find_dir(&s(&parsed, "profile")) {
            Ok(dir) => config_result(config::delete_entry(&dir, &s(&parsed, "name"))),
            Err(_) => json_resp(400, &json!({ "error": "unknown_profile" })),
        },
        ("/api/selfcheck", Method::Get) => {
            let profile = url
                .split_once('?')
                .and_then(|(_, q)| {
                    q.split('&')
                        .filter_map(|kv| kv.split_once('='))
                        .find(|(k, _)| *k == "profile")
                        .map(|(_, v)| v.replace("%20", " ").replace('+', " "))
                })
                .unwrap_or_default();
            match find_dir(&profile) {
                Ok(dir) => json_resp(
                    200,
                    &json!({ "checks": crate::selfcheck::self_check(&dir, &ctx.exe, &crate::platform::install_dir()) }),
                ),
                Err(_) => json_resp(400, &json!({ "error": "unknown_profile" })),
            }
        }
        ("/api/restart", Method::Post) => json_resp(200, &claude_app::restart_claude()),
        _ => json_resp(404, &json!({ "error": "not_found" })),
    };
    let _ = req.respond(resp);
}
