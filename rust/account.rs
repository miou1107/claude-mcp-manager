// The Claude account a profile folder is signed in to, read from the claude.ai Local Storage the
// desktop app keeps in that folder. Only the email is used, only shown in the local manager page so
// people can tell their profiles apart; nothing leaves the computer.
use crate::leveldb::read_records;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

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

pub fn read_account(profile_dir: &Path) -> Option<Account> {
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
