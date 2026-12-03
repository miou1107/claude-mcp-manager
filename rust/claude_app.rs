// Quitting and reopening Claude Desktop. Only ever called after the user confirmed in the page.
// Windows: only the desktop app's claude.exe (path under AnthropicClaude or WindowsApps); the
// Claude Code command line is also claude.exe and must be left alone.
use crate::util::sleep_ms;
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;

#[cfg(target_os = "windows")]
const WIN_DESKTOP: &str = "AnthropicClaude|WindowsApps";

#[cfg(target_os = "windows")]
fn powershell(cmd: &str) -> Option<String> {
    let out = crate::platform::hide_window(&mut Command::new("powershell.exe"))
        .args(["-NoProfile", "-Command", cmd])
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

// Processes with this name in this sign-in session only. Programs that run as a Windows service
// (session 0) or for another signed-in person cannot be closed from here, and waiting for them
// made the restart give up with "not closed" while Claude itself had already quit.
#[cfg(target_os = "windows")]
fn own_processes(name: &str) -> String {
    format!(
        "$s = [System.Diagnostics.Process]::GetCurrentProcess().SessionId; Get-Process -Name {name} -ErrorAction SilentlyContinue | Where-Object {{ $_.SessionId -eq $s }}"
    )
}

// Paths of the running processes with this name. PowerShell exits 1 when Get-Process finds
// nothing, even with SilentlyContinue, so the command ends with `exit 0`: otherwise "Claude has
// closed" reads as "cannot tell" and every restart stops at the closing step.
#[cfg(target_os = "windows")]
fn process_paths_command(name: &str) -> String {
    format!("{} | ForEach-Object {{ $_.Path }}; exit 0", own_processes(name))
}

#[cfg(target_os = "windows")]
fn win_desktop_paths() -> Option<Vec<String>> {
    let out = powershell(&process_paths_command("claude"))?;
    let re_ok = |p: &str| {
        let lower = p.to_lowercase();
        lower.contains("anthropicclaude") || lower.contains("windowsapps")
    };
    let mut seen = std::collections::BTreeSet::new();
    Some(
        out.lines()
            .map(|l| l.trim().to_string())
            .filter(|p| !p.is_empty() && re_ok(p))
            .filter(|p| seen.insert(p.clone()))
            .collect(),
    )
}

#[cfg(target_os = "windows")]
fn close_claude() -> bool {
    let pick = format!("{} | Where-Object {{ $_.Path -match '{WIN_DESKTOP}' }}", own_processes("claude"));
    let _ = powershell(&format!("{pick} | ForEach-Object {{ [void]$_.CloseMainWindow() }}"));
    crate::util::log("manager", "restart: asked Claude to close");
    for _ in 0..10 {
        match win_desktop_paths() {
            None => {
                crate::util::log("manager", "restart: could not list the running programs with PowerShell");
                return false;
            }
            Some(v) if v.is_empty() => {
                crate::util::log("manager", "restart: Claude closed");
                return true;
            }
            _ => sleep_ms(500),
        }
    }
    let _ = powershell(&format!("{pick} | Stop-Process -Force"));
    crate::util::log("manager", "restart: Claude was still running after 5 seconds; forced it to close");
    for _ in 0..20 {
        match win_desktop_paths() {
            None => {
                crate::util::log("manager", "restart: could not list the running programs with PowerShell");
                return false;
            }
            Some(v) if v.is_empty() => {
                crate::util::log("manager", "restart: Claude closed after the forced close");
                return true;
            }
            _ => sleep_ms(500),
        }
    }
    // Say what is still running, so a report shows why the restart stopped here.
    let left = powershell(&format!("{pick} | ForEach-Object {{ \"$($_.Id) $($_.Path)\" }}; exit 0")).unwrap_or_default();
    let left: Vec<&str> = left.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    crate::util::log("manager", &format!("restart: Claude did not close; still running: {}", left.join("; ")));
    false
}

// Store app ID such as "Claude_pub123!Claude", from the running exe path or the Start menu list.
#[cfg(target_os = "windows")]
fn win_store_app_id(win_exe: Option<&str>) -> Option<String> {
    if let Some(exe) = win_exe {
        // ...WindowsApps\<name>_<ver>__<hash>\...
        let lower = exe.replace('/', "\\");
        if let Some(idx) = lower.to_lowercase().find("windowsapps\\") {
            let rest = &lower[idx + "windowsapps\\".len()..];
            if let Some(folder) = rest.split('\\').next() {
                // folder = <name>_<ver>__<hash>
                if let Some((name, tail)) = folder.split_once('_') {
                    if let Some(hash) = tail.rsplit("__").next() {
                        if !name.is_empty() && !hash.is_empty() {
                            return Some(format!("{name}_{hash}!Claude"));
                        }
                    }
                }
            }
        }
    }
    let out = powershell(
        "Get-StartApps | Where-Object { $_.AppID -match '^Claude_[a-z0-9]+!Claude$' } | Select-Object -First 1 -ExpandProperty AppID",
    )?;
    let id = out.trim().to_string();
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
}

#[cfg(target_os = "windows")]
fn open_claude(win_exe: Option<&str>) -> bool {
    let local = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    let stub = local.join("AnthropicClaude").join("claude.exe");
    let direct = if stub.exists() {
        Some(stub.to_string_lossy().into_owned())
    } else {
        win_exe
            .filter(|e| !e.to_lowercase().contains("windowsapps"))
            .map(|e| e.to_string())
    };
    if let Some(exe) = direct {
        let ok = Command::new(&exe).spawn().is_ok();
        crate::util::log("manager", &format!("restart: opening Claude from {exe} (started: {ok})"));
        return ok;
    }
    if let Some(app_id) = win_store_app_id(win_exe) {
        let ok = Command::new("explorer.exe")
            .arg(format!("shell:AppsFolder\\{app_id}"))
            .spawn()
            .is_ok();
        crate::util::log("manager", &format!("restart: opening the Store version of Claude ({app_id}) (started: {ok})"));
        return ok;
    }
    false
}

#[cfg(target_os = "windows")]
pub fn restart_claude() -> serde_json::Value {
    let win_exe = win_desktop_paths().unwrap_or_default().into_iter().next();
    crate::util::log("manager", &format!("restart: Claude running from {}", win_exe.as_deref().unwrap_or("(not found)")));
    let closed = close_claude();
    if !closed {
        return json!({ "reopened": false, "closed": false });
    }
    sleep_ms(800);
    let reopened = open_claude(win_exe.as_deref());
    if !reopened {
        crate::util::log("manager", &format!("restart: could not find how to open Claude again (was running from {win_exe:?})"));
    }
    json!({ "reopened": reopened, "closed": true })
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    // Once Claude has closed, the check must say "nothing running", not "cannot tell".
    #[test]
    fn finding_no_process_is_an_answer() {
        let out = powershell(&process_paths_command("cmm_no_such_process_42"));
        assert_eq!(out.as_deref().map(str::trim), Some(""));
    }
}

// ---------------- macOS ----------------

#[cfg(target_os = "macos")]
fn mac_app() -> String {
    std::env::var("CMM_TEST_APP_NAME").unwrap_or_else(|_| "Claude".into())
}

#[cfg(target_os = "macos")]
fn mac_running() -> bool {
    let out = Command::new("ps").args(["-axo", "comm"]).output().ok();
    let app = mac_app();
    let needle = format!("/{app}.app/Contents/MacOS/{app}");
    out.map(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| l.trim().ends_with(&needle)))
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn mac_running_profile() -> Option<String> {
    let out = Command::new("ps").args(["-axo", "args"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let flag = "--user-data-dir=";
    let default = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Library/Application Support/Claude")
        .to_string_lossy()
        .into_owned();
    let main = text
        .lines()
        .map(|l| l.trim())
        .find(|l| l.contains("/Claude.app/Contents/MacOS/Claude"))?;
    match main.find(flag) {
        None => Some(default),
        Some(i) => {
            let rest = &main[i + flag.len()..];
            let end = rest.find(" --").unwrap_or(rest.len());
            Some(rest[..end].trim().to_string())
        }
    }
}

#[cfg(target_os = "macos")]
fn close_claude() -> bool {
    let app = mac_app();
    let _ = Command::new("osascript")
        .args(["-e", &format!("tell application \"{app}\" to quit")])
        .status();
    for _ in 0..40 {
        if !mac_running() {
            return true;
        }
        sleep_ms(500);
    }
    false
}

#[cfg(target_os = "macos")]
pub fn restart_claude() -> serde_json::Value {
    let profile = mac_running_profile();
    let closed = close_claude();
    if !closed {
        return json!({ "reopened": false, "closed": false });
    }
    sleep_ms(800);
    let app = mac_app();
    let reopened = match profile {
        Some(dir) => Command::new("open")
            .args(["-n", "-a", &app, "--args", &format!("--user-data-dir={dir}")])
            .status(),
        None => Command::new("open").args(["-a", &app]).status(),
    }
    .map(|s| s.success())
    .unwrap_or(false);
    json!({ "reopened": reopened, "closed": true })
}

// ---------------- every OS ----------------

// The page updates the program on disk but keeps running the version it started with, so a restart
// pressed right after "Update" ran the old restart code (on Windows, the one that never reopened
// Claude). When the installed copy is newer than this process, it does the restart instead.
pub fn newer_install_runs_restart(installed: Option<&str>, running: &str) -> bool {
    installed.map(|v| crate::install::newer(v, running)).unwrap_or(false)
}

pub fn restart_with_newest() -> serde_json::Value {
    let dir = crate::platform::install_dir();
    let installed = crate::install::installed_version(&dir);
    if newer_install_runs_restart(installed.as_deref(), crate::version::VERSION) {
        let exe = crate::platform::installed_executable();
        let out = crate::platform::hide_window(&mut Command::new(&exe))
            .arg("restart-claude")
            .output();
        if let Ok(o) = out {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) {
                if v.get("closed").is_some() {
                    return v;
                }
            }
        }
        crate::util::log("manager", "the newer installed copy could not restart Claude; trying here");
    }
    restart_claude()
}

#[cfg(test)]
mod newest_tests {
    use super::*;

    #[test]
    fn only_a_newer_installed_copy_takes_over_the_restart() {
        assert!(newer_install_runs_restart(Some("0.1.16"), "0.1.15"));
        assert!(!newer_install_runs_restart(Some("0.1.15"), "0.1.15"));
        assert!(!newer_install_runs_restart(Some("0.1.14"), "0.1.15"));
        assert!(!newer_install_runs_restart(None, "0.1.15"));
    }
}

// ---------------- Linux / other ----------------

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn restart_claude() -> serde_json::Value {
    json!({ "reopened": false, "closed": true })
}
