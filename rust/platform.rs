// Where things live on each OS: Claude's profile folders and this tool's install folder.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_ID: &str = "claude-mcp-manager";
pub const MAC_APP_NAME: &str = "Claude MCP Manager";

#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    pub dir: PathBuf,
}

pub fn home() -> PathBuf {
    if cfg!(target_os = "windows") {
        if let Ok(p) = std::env::var("USERPROFILE") {
            return PathBuf::from(p);
        }
    }
    if let Ok(p) = std::env::var("HOME") {
        return PathBuf::from(p);
    }
    PathBuf::from(".")
}

fn roaming() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home().join("AppData").join("Roaming"))
}

fn local() -> PathBuf {
    std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home().join("AppData").join("Local"))
}

fn list(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn config_name() -> &'static str {
    "claude_desktop_config.json"
}

// "Claude" itself plus the extra folders an account switcher creates (Claude_Profile2...). An extra
// folder counts only once Claude has run in it ("Local State" is written on first launch): a folder
// that holds nothing but a config file, such as "Claude-3p" left behind by Claude's third-party
// mode, is not an account the person signs in to.
fn claude_dirs_in(base: &Path) -> Vec<PathBuf> {
    let mut names: Vec<String> = list(base)
        .into_iter()
        .filter(|n| {
            n == "Claude"
                || ((n.starts_with("Claude_") || n.starts_with("Claude-"))
                    && base.join(n).join(config_name()).exists()
                    && base.join(n).join("Local State").exists())
        })
        .collect();
    names.sort_by(|a, b| {
        if a == "Claude" {
            std::cmp::Ordering::Less
        } else if b == "Claude" {
            std::cmp::Ordering::Greater
        } else {
            a.cmp(b)
        }
    });
    names.into_iter().map(|n| base.join(n)).collect()
}

// Newer Windows builds move their data to %LOCALAPPDATA%\Claude-Data\<name>\ and leave a
// ".user-data-left.<name>" marker in the old folder; Claude no longer reads a folder with that marker.
fn has_left_marker(dir: &Path) -> bool {
    list(dir).iter().any(|n| n.starts_with(".user-data-left."))
}

fn windows_dirs() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = claude_dirs_in(&roaming());

    let pkgs = local().join("Packages");
    for name in list(&pkgs) {
        let lower = name.to_lowercase();
        if !(lower.contains("claude") || lower.contains("anthropic")) {
            continue;
        }
        let d = pkgs.join(&name).join("LocalCache").join("Roaming").join("Claude");
        if d.exists() {
            found.push(d);
        }
    }

    let data_root = local().join("Claude-Data");
    for name in list(&data_root) {
        let d = data_root.join(&name);
        if ["claude_desktop_config.json", "config.json", "Local State"]
            .iter()
            .any(|f| d.join(f).exists())
        {
            found.push(d);
        }
    }

    // De-duplicate by resolved path, drop folders Claude has marked as moved-away.
    let mut seen = BTreeSet::new();
    let live: Vec<PathBuf> = found
        .into_iter()
        .map(|p| fs::canonicalize(&p).unwrap_or(p))
        .filter(|p| seen.insert(p.clone()))
        .filter(|p| !has_left_marker(p))
        .collect();

    if live.is_empty() {
        vec![roaming().join("Claude")]
    } else {
        live
    }
}

pub fn claude_profiles() -> Vec<Profile> {
    if let Ok(dir) = std::env::var("CMM_TEST_CONFIG_DIR") {
        let dir = PathBuf::from(dir);
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Claude".into());
        return vec![Profile { name, dir }];
    }

    let dirs: Vec<PathBuf> = if cfg!(target_os = "macos") {
        let base = home().join("Library").join("Application Support");
        let mut d = claude_dirs_in(&base);
        if !d.iter().any(|p| p.file_name().map(|n| n == "Claude").unwrap_or(false)) {
            d.insert(0, base.join("Claude"));
        }
        d
    } else if cfg!(target_os = "windows") {
        windows_dirs()
    } else {
        vec![home().join(".config").join("Claude")]
    };

    dirs.into_iter()
        .map(|dir| Profile {
            name: dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Claude".into()),
            dir,
        })
        .collect()
}

pub fn install_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CMM_TEST_INSTALL_DIR") {
        return PathBuf::from(dir);
    }
    if cfg!(target_os = "windows") {
        local().join(APP_ID)
    } else if cfg!(target_os = "macos") {
        home().join("Library").join("Application Support").join(APP_ID)
    } else {
        home().join(".local").join("share").join(APP_ID)
    }
}

// The path every bridge entry points at. It never changes, so updates keep entries valid.
pub fn installed_executable() -> PathBuf {
    let dir = install_dir();
    if cfg!(target_os = "windows") {
        dir.join(format!("{APP_ID}.exe"))
    } else if cfg!(target_os = "macos") {
        dir.join(format!("{MAC_APP_NAME}.app"))
            .join("Contents")
            .join("MacOS")
            .join(APP_ID)
    } else {
        dir.join(APP_ID)
    }
}

#[cfg(target_os = "macos")]
pub fn installed_bundle() -> PathBuf {
    install_dir().join(format!("{MAC_APP_NAME}.app"))
}

// A windowed Windows program has no console. When a diagnostic command is typed in a terminal, borrow
// that terminal so its output shows up; output already sent to a pipe or file is left alone.
#[cfg(windows)]
pub fn attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n: u32) -> isize;
        fn AttachConsole(pid: u32) -> i32;
    }
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h == 0 || h == -1 {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(windows))]
pub fn attach_parent_console() {}

// Windows: start a console helper (PowerShell, cmd) without flashing a terminal window.
pub fn hide_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

// Operating system version for problem reports, e.g. "15.6" on macOS or "10.0.26100.4349" on Windows.
pub fn os_version() -> String {
    let out = if cfg!(target_os = "macos") {
        std::process::Command::new("sw_vers").arg("-productVersion").output()
    } else if cfg!(target_os = "windows") {
        hide_window(&mut std::process::Command::new("cmd")).args(["/C", "ver"]).output()
    } else {
        std::process::Command::new("uname").arg("-r").output()
    };
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    version_number(&text)
}

// Windows prints "Microsoft Windows [Version 10.0.26100.4349]", with "Version" in the system's own
// language and code page (a Chinese Windows gives garbled bytes there); keep the number in brackets.
fn version_number(text: &str) -> String {
    match (text.rfind('['), text.rfind(']')) {
        (Some(a), Some(b)) if b > a => text[a + 1..b]
            .split_whitespace()
            .last()
            .filter(|t| t.chars().all(|c| c.is_ascii_digit() || c == '.'))
            .map(|t| t.to_string())
            .unwrap_or_else(|| text.to_string()),
        _ => text.to_string(),
    }
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn windows_version_is_read_whatever_the_language() {
        assert_eq!(super::version_number("Microsoft Windows [Version 10.0.26100.4349]"), "10.0.26100.4349");
        assert_eq!(super::version_number("Microsoft Windows [\u{fffd}\u{fffd}\u{fffd}\u{fffd} 10.0.26200.9974]"), "10.0.26200.9974");
        assert_eq!(super::version_number("15.6.1"), "15.6.1");
    }
}
