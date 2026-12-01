// The Claude account a profile folder is signed in to, read from the claude.ai site data the desktop
// app keeps in that folder. Only the email is used, only shown in the local manager page so people
// can tell their profiles apart; nothing leaves the computer.
//
// Older Claude builds wrote the email into Local Storage under the analytics key `ajs_user_traits`.
// Newer builds no longer do; the signed-in user record lives in IndexedDB instead, so we read there
// as a fallback.
use crate::leveldb::read_records;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
pub struct Account {
    pub email: String,
}

// Chromium stores Local Storage values with a one-byte marker: 0 = UTF-16LE, 1 = Latin-1.
fn decode(value: &[u8]) -> String {
    match value.first() {
        None => String::new(),
        Some(0) => {
            let units: Vec<u16> = value[1..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        Some(1) => value[1..].iter().map(|&b| b as char).collect(),
        _ => String::from_utf8_lossy(value).into_owned(),
    }
}

// Keys look like "_https://claude.ai\0\x01ajs_user_traits"; only Claude's own origins count.
fn is_traits(key: &[u8]) -> bool {
    const SUFFIX: &[u8] = b"\0\x01ajs_user_traits";
    if !key.ends_with(SUFFIX) || !key.starts_with(b"_https://") {
        return false;
    }
    let Some(nul) = key.iter().position(|&b| b == 0) else {
        return false;
    };
    let origin = &key[1..nul];
    let Ok(origin) = std::str::from_utf8(origin) else {
        return false;
    };
    let host = match origin.strip_prefix("https://") {
        Some(h) => h,
        None => return false,
    };
    host == "claude.ai" || host.ends_with(".claude.ai")
}

fn is_email(s: &str) -> bool {
    if s.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let mut parts = s.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

// --- Local Storage path (older builds) -------------------------------------------------------

fn read_account_local_storage(profile_dir: &Path) -> Option<Account> {
    let dir = profile_dir.join("Local Storage").join("leveldb");
    // Keep only the newest record per key (highest sequence number).
    let mut latest: HashMap<Vec<u8>, (u64, Option<Vec<u8>>)> = HashMap::new();
    for r in read_records(&dir, &is_traits) {
        match latest.get(&r.key) {
            Some((seq, _)) if *seq >= r.seq => {}
            _ => {
                latest.insert(r.key, (r.seq, r.value));
            }
        }
    }
    // The analytics traits record is written at sign-in and names the signed-in user.
    let mut best: Option<(u64, String)> = None;
    for (_, (seq, value)) in latest {
        let Some(value) = value else { continue };
        let Ok(t) = serde_json::from_str::<Value>(&decode(&value)) else {
            continue;
        };
        let email = t
            .get("email")
            .or_else(|| t.get("email_address"))
            .and_then(|v| v.as_str());
        if let Some(email) = email {
            if is_email(email) && best.as_ref().map(|(s, _)| seq > *s).unwrap_or(true) {
                best = Some((seq, email.to_string()));
            }
        }
    }
    best.map(|(_, email)| Account { email })
}

// --- IndexedDB path (newer builds) -----------------------------------------------------------

// Positions just past each occurrence of `needle` in `hay`.
fn positions_after(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    if needle.is_empty() || hay.len() < needle.len() {
        return out;
    }
    for i in 0..=hay.len() - needle.len() {
        if &hay[i..i + needle.len()] == needle {
            out.push(i + needle.len());
        }
    }
    out
}

fn contains_sub(hay: &[u8], needle: &[u8]) -> bool {
    !positions_after(hay, needle).is_empty()
}

// Find the first email-shaped token within a short window after `start`. IndexedDB stores the user
// record with blink/V8 serialization, so the email sits as a Latin-1 string a few bytes after its
// property name; we don't parse the whole format, just pick out the address next to the key.
fn email_near(buf: &[u8], start: usize) -> Option<String> {
    let end = (start + 128).min(buf.len());
    let window = &buf[start..end];
    let is_local = |c: u8| c.is_ascii_alphanumeric() || b"._%+-".contains(&c);
    let is_domain = |c: u8| c.is_ascii_alphanumeric() || b".-".contains(&c);
    for (i, &b) in window.iter().enumerate() {
        if b != b'@' {
            continue;
        }
        let mut l = i;
        while l > 0 && is_local(window[l - 1]) {
            l -= 1;
        }
        let mut r = i + 1;
        while r < window.len() && is_domain(window[r]) {
            r += 1;
        }
        let cand: String = window[l..r].iter().map(|&c| c as char).collect();
        if is_email(&cand) {
            return Some(cand);
        }
    }
    None
}

// Pull the signed-in email out of one IndexedDB value, anchored on the user record's property name.
fn extract_email(value: &[u8]) -> Option<String> {
    for key in [b"email_address".as_slice(), b"email".as_slice()] {
        for pos in positions_after(value, key) {
            if let Some(email) = email_near(value, pos) {
                return Some(email);
            }
        }
    }
    None
}

// IndexedDB folders for claude.ai origins, e.g. "https_claude.ai_0.indexeddb.leveldb".
fn indexeddb_dirs(profile_dir: &Path) -> Vec<PathBuf> {
    let root = profile_dir.join("IndexedDB");
    let mut dirs = Vec::new();
    let Ok(entries) = std::fs::read_dir(&root) else {
        return dirs;
    };
    for e in entries.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.contains("claude.ai") && name.ends_with(".indexeddb.leveldb") && e.path().is_dir() {
            dirs.push(e.path());
        }
    }
    dirs
}

fn read_account_indexeddb(profile_dir: &Path) -> Option<Account> {
    let mut best: Option<(u64, String)> = None;
    for dir in indexeddb_dirs(profile_dir) {
        // IndexedDB keys are binary, so we scan every record and look inside the value.
        for r in read_records(&dir, &|_k| true) {
            let Some(value) = r.value else { continue };
            if !contains_sub(&value, b"email") {
                continue;
            }
            if let Some(email) = extract_email(&value) {
                if best.as_ref().map(|(s, _)| r.seq > *s).unwrap_or(true) {
                    best = Some((r.seq, email));
                }
            }
        }
    }
    best.map(|(_, email)| Account { email })
}

pub fn read_account(profile_dir: &Path) -> Option<Account> {
    read_account_local_storage(profile_dir).or_else(|| read_account_indexeddb(profile_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_email_address_property() {
        // One-byte-string property name, then the value as another one-byte string (tag 0x22,
        // length, Latin-1 bytes), as blink serialization writes it.
        let mut v = Vec::new();
        v.extend_from_slice(b"\x22\x0demail_address");
        v.push(0x22);
        v.push(16); // length of "alex@example.com"
        v.extend_from_slice(b"alex@example.com");
        v.extend_from_slice(b"\x22\x09full_name\x22\x04Alex");
        assert_eq!(extract_email(&v).as_deref(), Some("alex@example.com"));
    }

    #[test]
    fn extracts_plain_email_key() {
        let mut v = Vec::new();
        v.extend_from_slice(b"\x22\x05email");
        v.push(0x22);
        v.push(13);
        v.extend_from_slice(b"user@test.org");
        v.push(0x22); // next property tag, ends the value
        assert_eq!(extract_email(&v).as_deref(), Some("user@test.org"));
    }

    #[test]
    fn ignores_non_email() {
        assert_eq!(extract_email(b"email is not set here"), None);
        assert_eq!(extract_email(b"nothing relevant"), None);
    }

    #[test]
    fn rejects_trailing_dot_domain() {
        // A token that fails is_email must not be returned.
        let v = b"\x22\x05email\x22\x08bad@dot.".to_vec();
        assert_eq!(extract_email(&v), None);
    }
}
