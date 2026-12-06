// Manager mode: install self, start the local page (or reuse a running one) and show it in the
// program's own window. Without a window it opens the browser and exits once the page has been
// closed for a while.
use crate::platform::{install_dir, installed_executable};
use crate::{install, server, util, version};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tiny_http::Server;

const PREFERRED_PORT: u16 = 47821;
// Browsers slow timers in background tabs to about once a minute, so allow several missed beats.
const IDLE_MS: u64 = 3 * 60 * 1000;
const NO_PAGE_MS: u64 = 3 * 60 * 1000;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn session_file() -> PathBuf {
    install_dir().join("manager-session.json")
}

fn random_token() -> String {
    let mut bytes = [0u8; 24];
    let _ = getrandom::getrandom(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// A manager already running on the preferred port: reopen its page and leave.
fn existing() -> Option<(u16, String)> {
    let text = std::fs::read_to_string(session_file()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let port = v.get("port")?.as_u64()? as u16;
    let token = v.get("token")?.as_str()?.to_string();
    let resp = ureq::get(&format!("http://127.0.0.1:{port}/api/ping"))
        .timeout(Duration::from_millis(1500))
        .call()
        .ok()?;
    let text = resp.into_string().ok()?;
    let body: serde_json::Value = serde_json::from_str(&text).ok()?;
    if body.get("app").and_then(|x| x.as_str()) == Some(crate::platform::APP_ID) {
        Some((port, token))
    } else {
        None
    }
}

// Set on the installed copy started by an older one, so it never hands over again.
const HANDED_OFF: &str = "CMM_HANDED_OFF";
const HANDOFF_WAIT_MS: u64 = 10_000;

// Starts the installed copy in manager mode and waits for its page. True once that page answers;
// false if it cannot start, exits early or never opens a page, in which case this copy serves its
// own page as before.
fn open_installed(version: &str) -> bool {
    let exe = installed_executable();
    let mut child = match std::process::Command::new(&exe)
        .env(HANDED_OFF, "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            util::log("manager", &format!("could not open the installed v{version}: {e}"));
            return false;
        }
    };
    util::log("manager", &format!("opening the installed v{version}"));
    let deadline = now_ms() + HANDOFF_WAIT_MS;
    while now_ms() < deadline {
        if existing().is_some() {
            return true;
        }
        if let Ok(Some(status)) = child.try_wait() {
            util::log("manager", &format!("the installed v{version} stopped ({status}); opening this copy"));
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    util::log("manager", &format!("the installed v{version} opened no page; opening this copy"));
    let _ = child.kill();
    let _ = child.wait();
    false
}

// Set on the copy started by relaunch(), so it waits for the old copy's port.
const RELAUNCHED: &str = "CMM_RELAUNCHED";

// After an update the installed copy is newer than this one. Starts it in manager mode and leaves,
// so the person sees the new version. The session file goes first: otherwise the new copy would
// find this one still answering and only bring its window to the front.
pub fn relaunch() -> bool {
    let _ = std::fs::remove_file(session_file());
    let spawned = std::process::Command::new(installed_executable())
        .env(HANDED_OFF, "1")
        .env(RELAUNCHED, "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .spawn();
    match spawned {
        Ok(_) => {
            util::log("manager", "reopening with the installed copy");
            // Leave once the page has its answer.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                std::process::exit(0);
            });
            true
        }
        Err(e) => {
            util::log("manager", &format!("could not reopen with the installed copy: {e}"));
            false
        }
    }
}

// The preferred port, waiting up to 3 seconds for a copy that is closing to let go of it; any
// free port after that.
fn bind(wait_for_preferred: bool) -> Server {
    let deadline = now_ms() + if wait_for_preferred { 3000 } else { 0 };
    loop {
        if let Ok(s) = Server::http(("127.0.0.1", PREFERRED_PORT)) {
            return s;
        }
        if now_ms() >= deadline {
            return Server::http(("127.0.0.1", 0)).expect("bind local port");
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

// Asks the running manager to bring its window to the front. False when it shows its page in the
// browser (or is an older version without a window), so the caller opens the page there.
fn focus_existing(port: u16, token: &str) -> bool {
    let Ok(resp) = ureq::post(&format!("http://127.0.0.1:{port}/api/focus"))
        .set("x-cmm-token", token)
        .timeout(Duration::from_millis(1500))
        .call()
    else {
        return false;
    };
    let body: serde_json::Value =
        resp.into_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    body.get("window").and_then(|x| x.as_bool()) == Some(true)
}

#[derive(PartialEq)]
enum Show {
    Window,
    Browser,
    Nothing,
}

// Tests and CI start the manager without anything to look at (CMM_NO_BROWSER) or with a stand-in
// browser (CMM_TEST_BROWSER); everything else gets the window.
fn how_to_show(no_browser: bool, test_browser: bool) -> Show {
    if no_browser {
        Show::Nothing
    } else if test_browser {
        Show::Browser
    } else {
        Show::Window
    }
}

pub fn run_manager() {
    if let Some((port, token)) = existing() {
        if !focus_existing(port, &token) {
            util::open_browser(&format!("http://127.0.0.1:{port}/?t={token}"));
        }
        std::process::exit(0);
    }

    // Opening the downloaded copy again copies it over an installed copy of the same version; that
    // is not a new install, so it gets no Installed window and no first-run steps.
    let had = install::installed_version(&install_dir());
    let mut just_installed = false;
    match install::self_install(version::VERSION) {
        install::InstallResult::Error(e) => util::log("manager", &format!("install error: {e}")),
        install::InstallResult::Installed(p) => {
            util::log("manager", &format!("installed into {}", p.display()));
            just_installed = had.as_deref() != Some(version::VERSION);
        }
        // A copy kept in Applications or Downloads stays at the version it was downloaded as,
        // while the installed copy updates itself. Open the installed (newer) copy instead, so
        // the user always sees the latest page.
        install::InstallResult::KeptNewer(have) if std::env::var(HANDED_OFF).is_err() => {
            if open_installed(&have) {
                std::process::exit(0);
            }
        }
        _ => {}
    }

    // Say what happens next before the page opens. It waits for the person, so it comes before
    // the idle clock starts.
    if just_installed {
        crate::notice::install_complete();
    }

    let token = random_token();
    let last_beat = Arc::new(AtomicU64::new(0));
    let started = now_ms();

    let server = bind(std::env::var(RELAUNCHED).is_ok());
    let port = server
        .server_addr()
        .to_ip()
        .map(|a| a.port())
        .expect("server port");

    let _ = std::fs::create_dir_all(install_dir());
    let _ = util::write_private(
        &session_file(),
        &serde_json::json!({ "port": port, "token": token, "pid": std::process::id() }).to_string(),
    );

    // Right after installing, the page shows its first-run steps.
    let url = if just_installed {
        format!("http://127.0.0.1:{port}/?t={token}&welcome=1")
    } else {
        format!("http://127.0.0.1:{port}/?t={token}")
    };
    util::log("manager", &format!("page at http://127.0.0.1:{port}/"));
    let show = how_to_show(std::env::var("CMM_NO_BROWSER").is_ok(), std::env::var("CMM_TEST_BROWSER").is_ok());
    if show == Show::Browser {
        util::open_browser(&url);
    }

    // Look up the latest release for the page; installing it is the user's choice (the update
    // button). Bridges started by Claude still update by themselves (at most once an hour).
    let update = Arc::new(Mutex::new(server::UpdateState::default()));
    if std::env::var("CMM_NO_UPDATE").is_err() {
        let shared = update.clone();
        std::thread::spawn(move || {
            let r = crate::updater::latest_tag();
            util::log("manager", &format!("latest release: {r:?}"));
            let mut st = shared.lock().unwrap();
            st.latest = r.ok();
            st.checked = true;
        });
    } else {
        update.lock().unwrap().checked = true;
    }

    // Recommended servers for the page; without a list address there are simply none.
    let catalog = Arc::new(Mutex::new(server::CatalogState::default()));
    {
        let shared = catalog.clone();
        std::thread::spawn(move || {
            let r = crate::catalog::fetch();
            if let Err(e) = &r {
                util::log("manager", &format!("recommended list: {e}"));
            }
            let mut st = shared.lock().unwrap();
            st.items = r.unwrap_or_default();
            st.checked = true;
        });
        // The third-party list; without it the page shows its built-in one.
        let shared = catalog.clone();
        std::thread::spawn(move || {
            let r = crate::catalog::fetch_public();
            if let Err(e) = &r {
                util::log("manager", &format!("third-party list: {e}"));
            }
            let mut st = shared.lock().unwrap();
            st.public = r.unwrap_or_default();
            st.public_checked = true;
        });
    }

    // Anonymous install count, once a day; see count.rs for what is sent and how to turn it off.
    std::thread::spawn(crate::count::run_daily);

    let ctx_update = update.clone();
    let ctx = server::Ctx {
        token,
        exe: installed_executable(),
        port,
        last_beat: last_beat.clone(),
        update,
        catalog,
        checks: Arc::new(Mutex::new(std::collections::HashMap::new())),
        signing: Arc::new(Mutex::new(std::collections::HashSet::new())),
    };

    let serve = move || loop {
        match server.recv_timeout(Duration::from_secs(5)) {
            Ok(Some(req)) => server::handle(req, &ctx),
            Ok(None) => {
                // An update started from the page finishes even if the page was closed meanwhile.
                let updating = ctx.update.lock().map(|st| st.updating).unwrap_or(false);
                // With a window, the window decides when the program ends; a page in the browser
                // ends it by going quiet.
                let done = if crate::window::is_open() {
                    crate::window::closed()
                } else {
                    let now = now_ms();
                    let beat = last_beat.load(Ordering::SeqCst);
                    if beat > 0 {
                        now - beat > IDLE_MS
                    } else {
                        now - started > NO_PAGE_MS
                    }
                };
                if done && !updating {
                    let _ = std::fs::remove_file(session_file());
                    std::process::exit(0);
                }
            }
            Err(_) => break,
        }
    };

    if show != Show::Window {
        serve();
        return;
    }

    // The window runs on the main thread (macOS requires it); the page's server runs beside it.
    let update = ctx_update;
    let server_thread = std::thread::spawn(serve);
    let r = crate::window::run(&url, port, move || {
        let updating = update.lock().map(|st| st.updating).unwrap_or(false);
        if !updating {
            let _ = std::fs::remove_file(session_file());
        }
        !updating
    });
    // Only reached when the window could not open: show the page in the browser instead.
    if let Err(e) = r {
        util::log("manager", &format!("no window ({e}); opening the browser"));
    }
    util::open_browser(&url);
    let _ = server_thread.join();
}

#[cfg(test)]
mod tests {
    use super::{how_to_show, Show};

    #[test]
    fn tests_and_ci_never_get_a_window() {
        assert!(how_to_show(true, false) == Show::Nothing);
        assert!(how_to_show(true, true) == Show::Nothing);
        assert!(how_to_show(false, true) == Show::Browser);
        assert!(how_to_show(false, false) == Show::Window);
    }
}
