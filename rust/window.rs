// The manager page in its own window, with the program's icon on the taskbar / Dock. Windows uses
// WebView2 (built into Windows 11 and kept up to date by Windows Update on 10), macOS uses WKWebView;
// both come with the OS, so the program stays one file. Builds without a window (Linux, and Windows
// builds made with the GNU toolchain, which cannot link WebView2's loader into the program) open the
// page in the browser as before. If the window cannot start, the caller opens the browser instead.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

// Brings the window back to the front; set once the window is open.
static FOCUS: OnceLock<Mutex<Box<dyn Fn() + Send>>> = OnceLock::new();
static OPEN: AtomicBool = AtomicBool::new(false);
static CLOSED: AtomicBool = AtomicBool::new(false);

// Brings the open window to the front. False when this copy shows its page in the browser.
pub fn focus() -> bool {
    match FOCUS.get() {
        Some(f) => {
            (f.lock().unwrap())();
            true
        }
        None => false,
    }
}

// True once the page is showing in a window. The window then decides when the program ends,
// instead of the page going quiet.
pub fn is_open() -> bool {
    OPEN.load(Ordering::SeqCst)
}

// True after the person closed the window while an update was still running: the window is hidden
// and the program ends once the update has finished.
pub fn closed() -> bool {
    CLOSED.load(Ordering::SeqCst)
}

// Addresses that stay in the window: the manager page itself. Everything else (documentation links,
// sign-in pages) opens in the person's browser.
#[cfg_attr(not(cmm_window), allow(dead_code))]
pub fn stays_in_window(url: &str, port: u16) -> bool {
    url == "about:blank" || url.starts_with(&format!("http://127.0.0.1:{port}/"))
}

#[cfg(cmm_window)]
fn open_outside(url: &str) {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    let ok = crate::util::open_browser(url);
    crate::util::log("manager", &format!("opened {host} in the browser (ok: {ok})"));
}

#[cfg(not(cmm_window))]
pub fn run(_url: &str, _port: u16, _may_exit: impl Fn() -> bool + 'static) -> Result<(), String> {
    Err("this build shows the page in the browser".into())
}

#[cfg(cmm_window)]
#[derive(Debug)]
enum UserEvent {
    Focus,
    #[cfg(target_os = "macos")]
    Quit,
}

// Shows the page and runs the window until the program ends; it returns only if the window could
// not be opened. `may_exit` is asked when the person closes the window: true ends the program now,
// false hides the window until the running update has finished.
#[cfg(cmm_window)]
pub fn run(url: &str, port: u16, may_exit: impl Fn() -> bool + 'static) -> Result<(), String> {
    use tao::dpi::LogicalSize;
    use tao::event::{Event, StartCause, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::window::WindowBuilder;
    use wry::{NewWindowResponse, WebContext, WebViewBuilder};

    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    // The app bundle is marked as a background app (LSUIElement) so bridges started by Claude never
    // show in the Dock; the window asks for a Dock icon and the menu bar for itself.
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Regular);
        event_loop.set_activate_ignoring_other_apps(true);
    }
    let builder = WindowBuilder::new()
        .with_title(crate::platform::MAC_APP_NAME)
        .with_inner_size(LogicalSize::new(1100.0, 780.0))
        .with_min_inner_size(LogicalSize::new(720.0, 520.0));
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::IconExtWindows;
        // Icon group 1 is the program icon that build.rs puts into the program.
        builder.with_window_icon(tao::window::Icon::from_resource(1, None).ok())
    };
    let window = builder.build(&event_loop).map_err(|e| format!("window: {e}"))?;

    // Keep the page's storage with the program instead of next to wherever it was started from.
    let mut context = WebContext::new(Some(crate::platform::install_dir().join("webview")));
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_devtools(false)
        .with_navigation_handler(move |to| {
            if stays_in_window(&to, port) {
                return true;
            }
            open_outside(&to);
            false
        })
        .with_new_window_req_handler(|to, _| {
            open_outside(&to);
            NewWindowResponse::Deny
        })
        .build(&window)
        .map_err(|e| format!("web view: {e}"))?;

    let proxy = Mutex::new(event_loop.create_proxy());
    let _ = FOCUS.set(Mutex::new(Box::new(move || {
        let _ = proxy.lock().unwrap().send_event(UserEvent::Focus);
    })));
    OPEN.store(true, Ordering::SeqCst);

    #[cfg(target_os = "macos")]
    let menu = mac_menu(event_loop.create_proxy());

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        // Owned by the loop so they live as long as the window.
        let _ = (&webview, &context);
        #[cfg(target_os = "macos")]
        let _ = &menu;
        let mut close = false;
        match event {
            Event::NewEvents(StartCause::Init) => {
                #[cfg(target_os = "macos")]
                menu.init_for_nsapp();
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => close = true,
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::Quit) => close = true,
            // Opened again (or the Dock icon clicked) while the window is open or hidden.
            Event::UserEvent(UserEvent::Focus) | Event::Reopen { .. } => {
                CLOSED.store(false, Ordering::SeqCst);
                window.set_visible(true);
                window.set_minimized(false);
                window.set_focus();
            }
            _ => {}
        }
        if close {
            if may_exit() {
                *control_flow = ControlFlow::Exit;
            } else {
                CLOSED.store(true, Ordering::SeqCst);
                window.set_visible(false);
            }
        }
    });
}

// macOS sends copy, paste and quit through the menu bar, so the window needs one for those keys to
// work in the page. Quit goes through the same check as closing the window.
#[cfg(all(cmm_window, target_os = "macos"))]
fn mac_menu(proxy: tao::event_loop::EventLoopProxy<UserEvent>) -> muda::Menu {
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

    let quit = MenuItem::new(
        format!("Quit {}", crate::platform::MAC_APP_NAME),
        true,
        Some(Accelerator::new(Modifiers::META, Code::KeyQ)),
    );
    let quit_id = quit.id().clone();
    let proxy = Mutex::new(proxy);
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        if e.id == quit_id {
            let _ = proxy.lock().unwrap().send_event(UserEvent::Quit);
        }
    })));

    let menu = Menu::new();
    let app = Submenu::with_items(
        crate::platform::MAC_APP_NAME,
        true,
        &[
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::separator(),
            &quit,
        ],
    );
    let edit = Submenu::with_items(
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ],
    );
    let window = Submenu::with_items(
        "Window",
        true,
        &[&PredefinedMenuItem::minimize(None), &PredefinedMenuItem::close_window(None)],
    );
    if let (Ok(a), Ok(e), Ok(w)) = (app, edit, window) {
        let _ = menu.append_items(&[&a, &e, &w]);
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::stays_in_window;

    #[test]
    fn only_the_manager_page_stays_in_the_window() {
        assert!(stays_in_window("http://127.0.0.1:47821/?t=abc", 47821));
        assert!(stays_in_window("about:blank", 47821));
        assert!(!stays_in_window("http://127.0.0.1:47822/", 47821));
        assert!(!stays_in_window("http://127.0.0.1:4782/", 47821));
        assert!(!stays_in_window("https://github.com/x", 47821));
        assert!(!stays_in_window("http://127.0.0.1:47821.evil.example/", 47821));
    }
}
