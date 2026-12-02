// The "installed" notice shown once, right after the program copies itself into the install folder:
// it tells the person that the browser will open next and that MCP servers are installed from that
// page. Text approved by the owner in the 2026-12-02 prototype.
use std::process::Command;

struct Text {
    title: &'static str,
    heading: &'static str,
    body: &'static str,
    button: &'static str,
}

const ZH: Text = Text {
    title: "MCP 管理",
    heading: "安裝完成",
    body: "按「開啟網頁」後，會在瀏覽器開啟管理網頁，可在網頁上安裝需要的 MCP。",
    button: "開啟網頁",
};

const EN: Text = Text {
    title: "MCP Manager",
    heading: "Installed",
    body: "Click Open page to open the manager in your browser, where you can install the MCP servers you need.",
    button: "Open page",
};

// Tests and scripted runs start the program without anyone to click the notice.
fn suppressed() -> bool {
    ["CMM_NO_BROWSER", "CMM_TEST_BROWSER", "CMM_NO_NOTICE"]
        .iter()
        .any(|k| std::env::var(k).is_ok())
}

// Shows the notice and waits until it is closed (or two minutes pass on macOS).
pub fn install_complete() {
    if suppressed() {
        return;
    }
    let t = if prefers_chinese() { &ZH } else { &EN };
    show(t);
}

#[cfg(target_os = "macos")]
fn prefers_chinese() -> bool {
    Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .and_then(|s| {
            s.split('"')
                .nth(1)
                .map(|first| first.to_ascii_lowercase().starts_with("zh"))
        })
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn prefers_chinese() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    const LANG_CHINESE: u16 = 0x04;
    unsafe { GetUserDefaultUILanguage() & 0x3ff == LANG_CHINESE }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn prefers_chinese() -> bool {
    std::env::var("LANG")
        .map(|l| l.starts_with("zh"))
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn show(t: &Text) {
    let icon = crate::platform::installed_bundle().join("Contents/Resources/AppIcon.icns");
    let icon_clause = if icon.exists() {
        "with icon POSIX file (item 5 of argv)"
    } else {
        "with icon note"
    };
    let script = format!(
        "on run argv\nactivate\ndisplay dialog ((item 1 of argv) & return & return & (item 2 of argv)) \
         with title (item 3 of argv) buttons {{item 4 of argv}} default button 1 {icon_clause} giving up after 120\nend run"
    );
    let _ = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .args([t.heading, t.body, t.title, t.button])
        .arg(icon)
        .status();
}

#[cfg(target_os = "windows")]
fn show(t: &Text) {
    use std::sync::OnceLock;
    type Hwnd = isize;
    type Hook = isize;
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, kind: u32) -> i32;
        fn SetWindowsHookExW(
            id: i32,
            proc_: extern "system" fn(i32, usize, isize) -> isize,
            hmod: isize,
            thread: u32,
        ) -> Hook;
        fn UnhookWindowsHookEx(hook: Hook) -> i32;
        fn CallNextHookEx(hook: Hook, code: i32, wparam: usize, lparam: isize) -> isize;
        fn SetDlgItemTextW(hwnd: Hwnd, id: i32, text: *const u16) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    const WH_CBT: i32 = 5;
    const HCBT_ACTIVATE: i32 = 5;
    const IDOK: i32 = 1;
    const MB_OK: u32 = 0x0;
    const MB_ICONINFORMATION: u32 = 0x40;
    const MB_SETFOREGROUND: u32 = 0x1_0000;
    const MB_TOPMOST: u32 = 0x4_0000;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // A plain message box only offers "OK"; a CBT hook renames that button to the approved text
    // the moment the box appears.
    static HOOK: OnceLock<std::sync::Mutex<Hook>> = OnceLock::new();
    static BUTTON: OnceLock<Vec<u16>> = OnceLock::new();
    extern "system" fn on_cbt(code: i32, wparam: usize, lparam: isize) -> isize {
        let hook = *HOOK.get().unwrap().lock().unwrap();
        if code == HCBT_ACTIVATE {
            if let Some(text) = BUTTON.get() {
                unsafe { SetDlgItemTextW(wparam as Hwnd, IDOK, text.as_ptr()) };
            }
            unsafe { UnhookWindowsHookEx(hook) };
            return 0;
        }
        unsafe { CallNextHookEx(hook, code, wparam, lparam) }
    }

    let _ = BUTTON.set(wide(t.button));
    let text = wide(&format!("{}\n\n{}", t.heading, t.body));
    let caption = wide(t.title);
    unsafe {
        let hook = SetWindowsHookExW(WH_CBT, on_cbt, 0, GetCurrentThreadId());
        let _ = HOOK.set(std::sync::Mutex::new(hook));
        MessageBoxW(
            0,
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn show(t: &Text) {
    crate::util::log("manager", &format!("{}: {}", t.heading, t.body));
}

#[cfg(test)]
mod tests {
    #[test]
    fn notice_text_names_the_button_it_shows() {
        assert!(super::ZH.body.contains(super::ZH.button));
        assert!(super::EN.body.contains(super::EN.button));
    }
}
