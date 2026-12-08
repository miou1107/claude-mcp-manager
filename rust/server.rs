// HTTP server behind the manager page. Binds to 127.0.0.1 only; every /api call needs the session
// token and a local Host header, so other sites in the browser cannot reach it.
use crate::{account, claude_app, config, platform};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response};

const UI_HTML: &str = include_str!("../src/ui/index.html");
const LOGO_SVG: &str = include_str!("../assets/logo.svg");
const MAX_BODY: usize = 64 * 1024;
// A problem report can carry 3 screenshots of up to 4 MB each, sent as base64.
const MAX_REPORT_BODY: usize = 18 * 1024 * 1024;

pub struct Ctx {
    pub token: String,
    pub exe: PathBuf,
    pub port: u16,
    pub last_beat: Arc<AtomicU64>,
    pub update: Arc<Mutex<UpdateState>>,
    pub catalog: Arc<Mutex<CatalogState>>,
    pub checks: Arc<Mutex<HashMap<String, CheckJob>>>,
    // Sign-ins started from the page and still open in the browser, as "profile\nentry name".
    pub signing: Arc<Mutex<HashSet<String>>>,
}

// A self-check per profile. It probes every installed server (up to 15 seconds each), so it runs on a
// worker thread and the page asks for the result; the server keeps answering meanwhile.
#[derive(Default)]
pub struct CheckJob {
    pub running: bool,
    pub checks: Option<Value>,
}

fn check_json(job: Option<&CheckJob>) -> Value {
    match job {
        Some(j) => json!({ "running": j.running, "checks": j.checks }),
        None => json!({ "running": false, "checks": null }),
    }
}

fn start_check(ctx: &Ctx, profile: &str) -> Result<Value, Resp> {
    let Ok(dir) = find_dir(profile) else {
        return Err(json_resp(400, &json!({ "error": "unknown_profile" })));
    };
    let mut jobs = ctx.checks.lock().unwrap();
    let job = jobs.entry(profile.to_string()).or_default();
    if !job.running {
        job.running = true;
        let shared = ctx.checks.clone();
        let exe = ctx.exe.clone();
        let name = profile.to_string();
        std::thread::spawn(move || {
            let checks = crate::selfcheck::self_check(&dir, &exe, &platform::install_dir());
            let mut jobs = shared.lock().unwrap();
            let job = jobs.entry(name).or_default();
            job.checks = serde_json::to_value(checks).ok();
            job.running = false;
        });
    }
    Ok(check_json(Some(job)))
}

// The page's self-check answer, plus which of this profile's entries are signing in right now.
fn check_with_signing(ctx: &Ctx, profile: &str, mut v: Value) -> Value {
    let prefix = format!("{profile}\n");
    let names: Vec<String> = ctx
        .signing
        .lock()
        .unwrap()
        .iter()
        .filter_map(|k| k.strip_prefix(&prefix).map(String::from))
        .collect();
    if let Some(o) = v.as_object_mut() {
        o.insert("signingIn".into(), json!(names));
    }
    v
}

// A server entry this page manages: its profile folder and the entry itself.
fn find_entry(profile: &str, name: &str, exe: &std::path::Path) -> Option<(PathBuf, config::Entry)> {
    let dir = find_dir(profile).ok()?;
    let data = config::read_profile(&dir, exe).ok()?;
    let entry = data.entries.into_iter().find(|e| e.name == name && e.kind == "url" && e.source.is_some())?;
    Some((dir, entry))
}

// A sign-in started from the page that is not finished in this time ends, and the tag goes back to
// "Sign in". The person can cancel sooner by clicking "Signing in".
const PAGE_SIGN_IN_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

// Ends a sign-in the page started (or one a bridge has open for the same server).
fn cancel_sign_in(ctx: &Ctx, profile: &str, name: &str) -> Resp {
    let Some((_, entry)) = find_entry(profile, name, &ctx.exe) else {
        return json_resp(400, &json!({ "error": "unknown_entry" }));
    };
    let url = entry.source.clone().unwrap_or_default();
    let oauth = crate::oauth::OAuth::new(&url, entry.profile.as_deref(), &platform::install_dir());
    let reached = oauth.cancel_sign_in();
    crate::util::log("manager", &format!("cancel sign-in to {} from the page (profile {profile:?}): {}", host_of(&url), if reached { "sent" } else { "no sign-in was waiting" }));
    json_resp(200, &json!({ "cancelled": reached }))
}

// Opens the sign-in page for one entry: after it is installed, or when its tag says to sign in. The
// browser sign-in can take minutes, so it runs on its own thread; the page sees it in signingIn.
fn start_sign_in(ctx: &Ctx, profile: &str, name: &str) -> Resp {
    let Some((_, entry)) = find_entry(profile, name, &ctx.exe) else {
        return json_resp(400, &json!({ "error": "unknown_entry" }));
    };
    let url = entry.source.clone().unwrap_or_default();
    let key = format!("{profile}\n{name}");
    if !ctx.signing.lock().unwrap().insert(key.clone()) {
        return json_resp(200, &json!({ "signingIn": true }));
    }
    crate::util::log("manager", &format!("sign in to {} from the page (profile {profile:?})", host_of(&url)));
    let signing = ctx.signing.clone();
    std::thread::spawn(move || {
        let mut oauth = crate::oauth::OAuth::new(&url, entry.profile.as_deref(), &platform::install_dir());
        oauth.set_wait(PAGE_SIGN_IN_WAIT);
        let old = oauth.access_token();
        let done = oauth.authorize(None, old.as_deref()).is_some();
        crate::util::log("manager", &format!("sign in to {}: {}", host_of(&url), if done { "done" } else { "not completed" }));
        signing.lock().unwrap().remove(&key);
    });
    json_resp(200, &json!({ "signingIn": true }))
}

// Saves an API key the person pasted, after trying it on the server: a key the server refuses is
// not saved, so the dialog can say so at once.
fn save_key(exe: &std::path::Path, profile: &str, name: &str, key: &str) -> Resp {
    let Some((_, entry)) = find_entry(profile, name, exe) else {
        return json_resp(400, &json!({ "error": "unknown_entry" }));
    };
    let Some(spec) = entry.key.as_deref().and_then(crate::apikey::KeySpec::parse) else {
        return json_resp(400, &json!({ "error": "no_key_needed" }));
    };
    let key = key.trim();
    if !crate::apikey::valid_key(key) {
        return json_resp(400, &json!({ "error": "key_invalid" }));
    }
    let url = entry.source.clone().unwrap_or_default();
    let answer = crate::selfcheck::try_key(&url, &spec, key);
    let outcome = match &answer {
        crate::selfcheck::KeyAnswer::Works => "works".to_string(),
        crate::selfcheck::KeyAnswer::Refused => "refused".to_string(),
        crate::selfcheck::KeyAnswer::Unreachable(r, _) => format!("not checked ({r})"),
    };
    crate::util::log("manager", &format!("Key for {} (profile {profile:?}): {outcome}", host_of(&url)));
    match answer {
        crate::selfcheck::KeyAnswer::Works => match crate::apikey::set(entry.profile.as_deref(), &url, key) {
            Ok(()) => json_resp(200, &json!({ "ok": true })),
            Err(e) => {
                crate::util::log("manager", &format!("could not save the Key: {e}"));
                json_resp(500, &json!({ "error": "key_not_saved" }))
            }
        },
        crate::selfcheck::KeyAnswer::Refused => json_resp(400, &json!({ "error": "key_invalid" })),
        crate::selfcheck::KeyAnswer::Unreachable(..) => json_resp(502, &json!({ "error": "cannot_verify" })),
    }
}

fn query_param(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    url::form_urlencoded::parse(q.as_bytes()).find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

// The recommended servers and the third-party list, fetched once on worker threads when the page
// starts.
#[derive(Default)]
pub struct CatalogState {
    pub checked: bool,
    pub items: Vec<Value>,
    pub public_checked: bool,
    pub public: Vec<Value>,
}

// What the page knows about releases. The lookup and the install run on worker threads, so the
// page keeps answering while GitHub is slow.
#[derive(Default)]
pub struct UpdateState {
    pub latest: Option<String>,
    pub checked: bool,
    pub updating: bool,
    pub result: Option<String>,
}

fn version_json(state: &UpdateState) -> Value {
    version_json_in(&platform::install_dir(), state)
}

fn version_json_in(install_dir: &std::path::Path, state: &UpdateState) -> Value {
    let current = crate::updater::current_version(install_dir, crate::version::VERSION);
    let available = crate::updater::update_available(
        &current,
        state.latest.as_deref(),
        crate::updater::asset_name().is_some(),
    );
    // The installed copy is newer than this running one (updated from the page, or by a bridge in
    // the background): the page offers to reopen the manager.
    let relaunch = crate::install::newer(&current, crate::version::VERSION);
    json!({
        "current": current,
        "running": crate::version::VERSION,
        "relaunch": relaunch,
        "latest": state.latest,
        "checked": state.checked,
        "updating": state.updating,
        "updateAvailable": available && !state.updating,
        "result": state.result,
    })
}

// Starts an install of the latest release unless one is already running.
fn start_update(update: &Arc<Mutex<UpdateState>>) -> Value {
    {
        let mut st = update.lock().unwrap();
        if st.updating {
            return version_json(&st);
        }
        st.updating = true;
        st.result = None;
    }
    let shared = update.clone();
    std::thread::spawn(move || {
        let r = crate::updater::check_for_update(crate::version::VERSION);
        crate::util::log("manager", &format!("update from page: {r}"));
        let mut st = shared.lock().unwrap();
        st.updating = false;
        st.result = Some(r);
    });
    let st = update.lock().unwrap();
    version_json(&st)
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
    json!({ "profiles": list, "report": crate::report::enabled() })
}

// Sends a problem report with the self-check results the page already ran.
fn send_report(
    exe: &std::path::Path,
    checks: &Mutex<HashMap<String, CheckJob>>,
    message: &str,
    email: Option<String>,
    shots: Vec<Value>,
) -> Resp {
    if !crate::report::enabled() {
        return json_resp(503, &json!({ "error": "not_configured" }));
    }
    let checks: serde_json::Map<String, Value> = checks
        .lock()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.checks.clone().unwrap_or(Value::Null)))
        .collect();
    let mut payload = crate::report::build(message, exe, Value::Object(checks));
    // Added after the report is redacted: the address is what the person typed, and the images are not text to clean.
    if let Some(email) = email {
        payload["reporterEmail"] = json!(email);
    }
    if !shots.is_empty() {
        payload["screenshots"] = Value::Array(shots);
    }
    match crate::report::send(&payload) {
        Ok(()) => {
            crate::util::log("manager", "problem report sent");
            json_resp(200, &json!({ "ok": true }))
        }
        Err(e) => {
            crate::util::log("manager", &format!("problem report not sent: {e}"));
            json_resp(502, &json!({ "error": "send_failed" }))
        }
    }
}

fn find_dir(name: &str) -> Result<PathBuf, ()> {
    platform::claude_profiles().into_iter().find(|p| p.name == name).map(|p| p.dir).ok_or(())
}

// Maps a config result into an HTTP response.
// Every change made from the page goes into the log, so "what happened to this entry" can be read
// later instead of guessed. Only the server's host name is logged, never the full address.
fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| "-".into())
}

fn log_change(what: &str, profile: &str, detail: &str, r: &Result<String, config::ConfigError>) {
    let outcome = match r {
        Ok(_) => "done".to_string(),
        Err(e) => format!("refused: {}", e.code),
    };
    crate::util::log("manager", &format!("{what} {detail} (profile {profile:?}): {outcome}"));
}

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
                "default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data: blob:",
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
    let limit = if path == "/api/report" { MAX_REPORT_BODY } else { MAX_BODY };
    let mut body = String::new();
    {
        let mut reader = req.as_reader().take(limit as u64 + 1);
        let _ = reader.read_to_string(&mut body);
    }
    if body.len() > limit {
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

    // Sending a report can take up to 30 seconds, or 2 minutes with screenshots; it answers from its own thread so the page and its
    // heartbeat keep working meanwhile.
    // Checking a Key can take two requests of up to 15 seconds each; the page keeps working meanwhile.
    if path == "/api/key" && method == Method::Post {
        let exe = ctx.exe.clone();
        let (profile, name, key) = (s(&parsed, "profile"), s(&parsed, "name"), s(&parsed, "key"));
        std::thread::spawn(move || {
            let _ = req.respond(save_key(&exe, &profile, &name, &key));
        });
        return;
    }
    if path == "/api/report" && method == Method::Post {
        let (exe, checks, message) = (ctx.exe.clone(), ctx.checks.clone(), s(&parsed, "message"));
        let email = crate::report::reporter_email(parsed.get("email").and_then(Value::as_str));
        let shots = match crate::report::screenshots(parsed.get("screenshots")) {
            Ok(list) => list,
            Err(code) => {
                let _ = req.respond(json_resp(400, &json!({ "error": code })));
                return;
            }
        };
        std::thread::spawn(move || {
            let _ = req.respond(send_report(&exe, &checks, &message, email, shots));
        });
        return;
    }

    let resp = match (path.as_str(), &method) {
        ("/api/heartbeat", Method::Post) => json_resp(200, &json!({ "ok": true })),
        // The program opened again: bring the window to the front instead of opening a browser tab.
        ("/api/focus", Method::Post) => json_resp(200, &json!({ "window": crate::window::focus() })),
        ("/api/state", Method::Get) => json_resp(200, &build_state(&ctx.exe)),
        ("/api/entries", Method::Post) => match find_dir(&s(&parsed, "profile")) {
            Ok(dir) => {
                let (name, url, key) = (s(&parsed, "name"), s(&parsed, "url"), s(&parsed, "key"));
                let key = Some(key).filter(|k| !k.is_empty());
                let r = config::add_entry_with_key(&dir, &name, &url, &ctx.exe, key.as_deref());
                let shown = r.as_deref().unwrap_or(&name).to_string();
                log_change("install", &s(&parsed, "profile"), &format!("{shown:?} ({})", host_of(&url)), &r);
                config_result(r)
            }
            Err(_) => json_resp(400, &json!({ "error": "unknown_profile" })),
        },
        ("/api/entries", Method::Put) => match find_dir(&s(&parsed, "profile")) {
            Ok(dir) => {
                let (old, name, url) = (s(&parsed, "oldName"), s(&parsed, "name"), s(&parsed, "url"));
                let r = config::edit_entry(&dir, &old, &name, &url, &ctx.exe);
                let detail = format!("{old:?} -> {name:?} ({})", host_of(&url));
                log_change("edit", &s(&parsed, "profile"), &detail, &r);
                config_result(r)
            }
            Err(_) => json_resp(400, &json!({ "error": "unknown_profile" })),
        },
        ("/api/entries", Method::Delete) => match find_dir(&s(&parsed, "profile")) {
            Ok(dir) => {
                let name = s(&parsed, "name");
                // A removed server's API key goes too, so it is not left behind in the keychain.
                let key_of = find_entry(&s(&parsed, "profile"), &name, &ctx.exe).filter(|(_, e)| e.key.is_some());
                let r = config::delete_entry(&dir, &name);
                if let (Ok(_), Some((_, e))) = (&r, key_of) {
                    crate::apikey::delete(e.profile.as_deref(), e.source.as_deref().unwrap_or(""));
                }
                log_change("remove", &s(&parsed, "profile"), &format!("{name:?}"), &r);
                config_result(r)
            }
            Err(_) => json_resp(400, &json!({ "error": "unknown_profile" })),
        },
        ("/api/selfcheck", Method::Get) => {
            let profile = query_param(&url, "profile").unwrap_or_default();
            let job = if query_param(&url, "start").is_some() {
                start_check(ctx, &profile)
            } else {
                Ok(check_json(ctx.checks.lock().unwrap().get(&profile)))
            };
            match job {
                Ok(v) => json_resp(200, &check_with_signing(ctx, &profile, v)),
                Err(resp) => resp,
            }
        }
        ("/api/signin", Method::Post) => start_sign_in(ctx, &s(&parsed, "profile"), &s(&parsed, "name")),
        ("/api/signin/cancel", Method::Post) => cancel_sign_in(ctx, &s(&parsed, "profile"), &s(&parsed, "name")),
        ("/api/restart", Method::Post) => {
            let r = claude_app::restart_with_newest();
            crate::util::log("manager", &format!("restart Claude from page: {r}"));
            json_resp(200, &r)
        }
        ("/api/relaunch", Method::Post) => {
            let updating = ctx.update.lock().map(|st| st.updating).unwrap_or(false);
            let ok = !updating && crate::manager::relaunch();
            json_resp(200, &json!({ "ok": ok }))
        }
        ("/api/version", Method::Get) => {
            let st = ctx.update.lock().unwrap();
            json_resp(200, &version_json(&st))
        }
        ("/api/update", Method::Post) => json_resp(200, &start_update(&ctx.update)),
        ("/api/catalog", Method::Get) => {
            let st = ctx.catalog.lock().unwrap();
            json_resp(
                200,
                &json!({ "checked": st.checked, "items": st.items, "publicChecked": st.public_checked, "public": st.public }),
            )
        }
        _ => json_resp(404, &json!({ "error": "not_found" })),
    };
    let _ = req.respond(resp);
}

#[cfg(test)]
mod tests {
    use super::{host_of, query_param, version_json_in, UpdateState};

    #[test]
    fn the_page_offers_to_reopen_only_when_a_newer_copy_is_installed() {
        let dir = std::env::temp_dir().join(format!("cmm-relaunch-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let st = UpdateState::default();

        crate::install::record_installed_version(&dir, crate::version::VERSION);
        assert_eq!(version_json_in(&dir, &st)["relaunch"], false);

        crate::install::record_installed_version(&dir, "999.0.0");
        let v = version_json_in(&dir, &st);
        assert_eq!(v["relaunch"], true);
        assert_eq!(v["current"], "999.0.0");
        assert_eq!(v["running"], crate::version::VERSION);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn change_log_keeps_only_the_host_of_a_server_address() {
        assert_eq!(host_of("https://ops.example/mcp?key=abc#x"), "ops.example");
        assert_eq!(host_of("not a url"), "-");
    }

    #[test]
    fn profile_names_with_any_characters_survive_the_query() {
        let url = "/api/selfcheck?profile=Claude%20%26%20Co%23%E5%B7%A5&start=1";
        assert_eq!(query_param(url, "profile").as_deref(), Some("Claude & Co#\u{5de5}"));
        assert_eq!(query_param(url, "start").as_deref(), Some("1"));
        assert_eq!(query_param("/api/selfcheck", "profile"), None);
    }
}
