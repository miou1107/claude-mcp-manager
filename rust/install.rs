// Copies the running program into the stable install folder, so bridge entries keep working after
// the downloaded file is deleted. Never replaces a newer installed version with an older one.
use crate::platform::{install_dir, installed_executable, APP_ID};
use std::fs;
use std::path::{Path, PathBuf};

fn version_file(dir: &Path) -> PathBuf {
    dir.join("installed-version.json")
}

pub fn installed_version(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(version_file(dir)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("version").and_then(|x| x.as_str()).map(String::from)
}

pub fn record_installed_version(dir: &Path, version: &str) {
    let _ = fs::create_dir_all(dir);
    let _ = fs::write(
        version_file(dir),
        serde_json::json!({ "version": version }).to_string(),
    );
}

fn parse(v: &str) -> Option<[u64; 3]> {
    let v = v.trim().trim_start_matches('v');
    let mut it = v.split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    let c = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some([a, b, c])
}

// True when `tag` is a strictly higher version than `current`.
pub fn newer(tag: &str, current: &str) -> bool {
    match (parse(tag), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

// Windows keeps the icon it first saw for a Start menu shortcut. A shortcut made while the program
// had no icon (before 0.1.12) keeps showing the default icon after updates. The first start of each
// new version re-saves the shortcut with the program's own icon and refreshes the icon cache, once.
const ICON_MARK: &str = "icon-refreshed.json";

pub fn icon_refresh_due(dir: &Path, version: &str) -> bool {
    std::fs::read_to_string(dir.join(ICON_MARK))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("version").and_then(|x| x.as_str()).map(String::from))
        .as_deref()
        != Some(version)
}

fn mark_icon_refreshed(dir: &Path, version: &str) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(ICON_MARK), serde_json::json!({ "version": version }).to_string());
}

pub fn refresh_start_menu_icon_once(dir: &Path, version: &str) {
    if !cfg!(target_os = "windows") || std::env::var("CMM_NO_ICON_REFRESH").is_ok() {
        return;
    }
    if !icon_refresh_due(dir, version) {
        return;
    }
    // Marked first, so a failure is not retried on every start.
    mark_icon_refreshed(dir, version);
    let Ok(appdata) = std::env::var("APPDATA") else { return };
    let lnk = Path::new(&appdata).join(r"Microsoft\Windows\Start Menu\Programs\Claude MCP Manager.lnk");
    if !lnk.exists() {
        return; // The installer makes the shortcut; this only repairs one that exists.
    }
    let exe = dir.join(format!("{APP_ID}.exe"));
    // Saving the shortcut makes Windows list the program under "Recently added" in the Start menu,
    // with the icon it reads at that moment, which can come out blank. So the shortcut is only
    // saved when its icon is not already the program's own.
    let script = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:CMM_LNK); \
                  $want = $env:CMM_EXE + ',0'; \
                  if ($s.IconLocation -ieq $want) { 'kept' } else { $s.IconLocation = $want; $s.Save(); 'saved' }";
    let out = crate::platform::hide_window(&mut std::process::Command::new("powershell"))
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("CMM_LNK", &lnk)
        .env("CMM_EXE", &exe)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if out != "saved" {
        crate::util::log("manager", &format!("Start menu icon for v{version}: shortcut already right ({out})"));
        return;
    }
    let cache = crate::platform::hide_window(&mut std::process::Command::new("ie4uinit.exe"))
        .arg("-show")
        .status()
        .is_ok();
    crate::util::log(
        "manager",
        &format!("Start menu icon refreshed for v{version} (shortcut saved: true, icon cache: {cache})"),
    );
}

pub fn is_compiled(exe: &Path) -> bool {
    exe.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_lowercase().starts_with(APP_ID))
        .unwrap_or(false)
}

// Windows cannot overwrite a running exe, but it can rename it.
pub fn swap_file(new_file: &Path, target: &Path) -> std::io::Result<()> {
    let old = target.with_extension(format!(
        "{}.old",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    ));
    if target.exists() {
        fs::rename(target, &old)?;
    }
    match fs::rename(new_file, target) {
        Ok(()) => Ok(()),
        Err(e) => {
            if old.exists() {
                let _ = fs::rename(&old, target);
            }
            Err(e)
        }
    }
}

// Files left by an earlier Windows swap; the running process could not delete them then.
pub fn cleanup_old(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        // <exe>.<ts>.old
        if let Some(stem) = name.strip_suffix(".old") {
            if let Some((base, ts)) = stem.rsplit_once('.') {
                if ts.chars().all(|c| c.is_ascii_digit()) && !ts.is_empty() {
                    let target = dir.join(base);
                    if !target.exists() {
                        let _ = fs::rename(e.path(), &target);
                    } else {
                        let _ = fs::remove_file(e.path());
                    }
                }
            }
        }
    }
}

pub enum InstallResult {
    Skipped(&'static str),
    AlreadyInstalled,
    KeptNewer(String),
    Installed(PathBuf),
    Error(String),
}

pub fn self_install(version: &str) -> InstallResult {
    let dir = install_dir();
    let _ = fs::create_dir_all(&dir);
    cleanup_old(&dir);

    let exe = std::env::current_exe().unwrap_or_default();
    if !is_compiled(&exe) {
        return InstallResult::Skipped("not_compiled");
    }
    let target = installed_executable();
    if exe == target {
        return InstallResult::AlreadyInstalled;
    }
    if let Some(have) = installed_version(&dir) {
        if target.exists() && newer(&have, version) {
            return InstallResult::KeptNewer(have);
        }
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();

    // macOS ships a .app bundle: copy the whole bundle, not just the binary.
    #[cfg(target_os = "macos")]
    {
        use crate::platform::installed_bundle;
        // The running binary is <bundle>.app/Contents/MacOS/<bin>; the bundle is three levels up.
        let bundle = match exe.ancestors().nth(3) {
            Some(b) if b.extension().map(|e| e == "app").unwrap_or(false) => b.to_path_buf(),
            _ => return InstallResult::Skipped("no_bundle"),
        };
        let staging = dir.join(format!("staging-{millis}.app"));
        let _ = fs::remove_dir_all(&staging);
        // `ditto` copies a bundle faithfully (symlinks, resource forks).
        let copied = std::process::Command::new("ditto")
            .arg(&bundle)
            .arg(&staging)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !copied {
            return InstallResult::Error("could not copy the app bundle".into());
        }
        let _ = std::process::Command::new("xattr")
            .args(["-dr", "com.apple.quarantine"])
            .arg(&staging)
            .status();
        return match swap_file(&staging, &installed_bundle()) {
            Ok(()) => {
                record_installed_version(&dir, version);
                InstallResult::Installed(target)
            }
            Err(e) => InstallResult::Error(e.to_string()),
        };
    }

    // Windows / Linux: a single binary; copy it into place.
    #[cfg(not(target_os = "macos"))]
    {
        let staging = dir.join(format!("staging-{millis}.exe"));
        if let Err(e) = fs::copy(&exe, &staging) {
            return InstallResult::Error(e.to_string());
        }
        match swap_file(&staging, &target) {
            Ok(()) => {
                record_installed_version(&dir, version);
                InstallResult::Installed(target)
            }
            Err(e) => InstallResult::Error(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_menu_icon_is_refreshed_once_per_version() {
        let d = std::env::temp_dir().join(format!("cmm-icon-mark-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(icon_refresh_due(&d, "0.1.14"), "never refreshed");
        mark_icon_refreshed(&d, "0.1.14");
        assert!(!icon_refresh_due(&d, "0.1.14"), "same version again");
        assert!(icon_refresh_due(&d, "0.1.15"), "a new version refreshes again");
        let _ = std::fs::remove_dir_all(&d);
    }
}
