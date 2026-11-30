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
    // Windows / Linux: copy the file into place (macOS ships a .app bundle; handled by the updater).
    let staging = dir.join(format!(
        "staging-{}.exe",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    ));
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
