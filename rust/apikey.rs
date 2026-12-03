// API keys for servers that take one instead of a sign-in. The key never goes into Claude's config:
// the entry only says where the key goes (`--key=bearer`, `--key=header:X-Api-Key`,
// `--key=query:api_key`), the key itself is kept in the macOS keychain or the Windows Credential
// Manager, and the bridge adds it to every request. Which servers need a key, and where, comes from
// the recommended list, so a new one needs no new release.
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub const KEY_ARG: &str = "--key=";
const SERVICE: &str = "claude-mcp-manager";

#[derive(Clone, Debug, PartialEq)]
pub enum KeySpec {
    Bearer,
    Header(String),
    Query(String),
}

// Header names the bridge sets itself, or that change how the request is carried, cannot hold a Key.
const RESERVED_HEADERS: [&str; 9] = [
    "host", "content-length", "content-type", "accept", "transfer-encoding", "connection",
    "mcp-session-id", "mcp-protocol-version", "cookie",
];

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !RESERVED_HEADERS.contains(&s.to_ascii_lowercase().as_str())
}

impl KeySpec {
    pub fn parse(s: &str) -> Option<KeySpec> {
        if s == "bearer" {
            return Some(KeySpec::Bearer);
        }
        if let Some(n) = s.strip_prefix("header:").filter(|n| valid_name(n)) {
            return Some(KeySpec::Header(n.to_string()));
        }
        if let Some(n) = s.strip_prefix("query:").filter(|n| valid_name(n)) {
            return Some(KeySpec::Query(n.to_string()));
        }
        None
    }

    // The recommended list says `{ "in": "bearer" | "header" | "query", "name": "..." }`.
    pub fn from_catalog(v: &serde_json::Value) -> Option<KeySpec> {
        let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("");
        match v.get("in").and_then(|x| x.as_str())? {
            "bearer" => Some(KeySpec::Bearer),
            "header" => KeySpec::parse(&format!("header:{name}")),
            "query" => KeySpec::parse(&format!("query:{name}")),
            _ => None,
        }
    }

    pub fn as_arg(&self) -> String {
        match self {
            KeySpec::Bearer => "bearer".into(),
            KeySpec::Header(n) => format!("header:{n}"),
            KeySpec::Query(n) => format!("query:{n}"),
        }
    }

    // The request address: a query key is added to it, the others leave it as it is.
    pub fn url(&self, url: &str, key: &str) -> String {
        match self {
            KeySpec::Query(n) => match url::Url::parse(url) {
                Ok(mut u) => {
                    u.query_pairs_mut().append_pair(n, key);
                    u.to_string()
                }
                Err(_) => url.to_string(),
            },
            _ => url.to_string(),
        }
    }

    // The header that carries the key, if it goes in one.
    pub fn header(&self, key: &str) -> Option<(String, String)> {
        match self {
            KeySpec::Bearer => Some(("authorization".into(), format!("Bearer {key}"))),
            KeySpec::Header(n) => Some((n.clone(), key.to_string())),
            KeySpec::Query(_) => None,
        }
    }

    pub fn apply(&self, req: ureq::Request, key: &str) -> ureq::Request {
        match self.header(key) {
            Some((n, v)) => req.set(&n, &v),
            None => req,
        }
    }
}

// Keys are pasted by hand: visible ASCII only, no quotes or backslashes (they would end the
// keychain command), and a sane length.
// `security -i` splits its input at about 4 KB and Windows keeps at most 2,560 bytes per credential.
const MAX_KEY: usize = 2048;

pub fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY && key.bytes().all(|b| (0x21..0x7f).contains(&b) && b != b'"' && b != b'\\')
}

// One key per Claude profile and server address, like sign-ins (see oauth.rs).
fn account(profile: Option<&str>, url: &str) -> String {
    let url = crate::util::canonical_url(url);
    let mut h = Sha256::new();
    h.update(profile.unwrap_or("").as_bytes());
    h.update(b"\n");
    h.update(url.as_bytes());
    h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

// Tests keep keys in a folder instead of the real keychain.
fn test_dir() -> Option<PathBuf> {
    // Only test builds honour it, so a release never writes a Key to a plain file.
    std::env::var_os("CMM_TEST_SECRETS_DIR").filter(|_| cfg!(debug_assertions)).map(PathBuf::from)
}

pub fn get(profile: Option<&str>, url: &str) -> Option<String> {
    let acct = account(profile, url);
    if let Some(dir) = test_dir() {
        return std::fs::read_to_string(dir.join(acct)).ok().filter(|k| !k.is_empty());
    }
    store::get(&acct).filter(|k| !k.is_empty())
}

pub fn set(profile: Option<&str>, url: &str, key: &str) -> Result<(), String> {
    if !valid_key(key) {
        return Err("invalid_key".into());
    }
    let acct = account(profile, url);
    if let Some(dir) = test_dir() {
        let _ = std::fs::create_dir_all(&dir);
        return crate::util::write_private(&dir.join(acct), key).map_err(|e| e.to_string());
    }
    store::set(&acct, key)
}

pub fn delete(profile: Option<&str>, url: &str) {
    let acct = account(profile, url);
    if let Some(dir) = test_dir() {
        let _ = std::fs::remove_file(dir.join(acct));
        return;
    }
    store::delete(&acct);
}

#[cfg(target_os = "macos")]
mod store {
    use super::SERVICE;
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub fn get(acct: &str) -> Option<String> {
        let out = Command::new("/usr/bin/security")
            .args(["find-generic-password", "-s", SERVICE, "-a", acct, "-w"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).to_string())
    }

    // The key goes in through standard input (`security -i`), so it never shows in the process list.
    pub fn set(acct: &str, key: &str) -> Result<(), String> {
        let mut child = Command::new("/usr/bin/security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let line = format!(
            "add-generic-password -U -s \"{SERVICE}\" -a \"{acct}\" -l \"{SERVICE}\" -w \"{key}\"\n"
        );
        child.stdin.take().ok_or("no stdin")?.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        // The error text can repeat the input line, Key included, so only its status is reported.
        if out.status.success() && out.stderr.iter().all(|b| b.is_ascii_whitespace()) {
            Ok(())
        } else {
            Err(format!("the keychain refused the Key (exit status {:?})", out.status.code()))
        }
    }

    pub fn delete(acct: &str) {
        let _ = Command::new("/usr/bin/security")
            .args(["delete-generic-password", "-s", SERVICE, "-a", acct])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(windows)]
#[allow(non_snake_case)]
mod store {
    use super::SERVICE;
    use std::ffi::c_void;

    #[repr(C)]
    struct FILETIME {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct CREDENTIALW {
        Flags: u32,
        Type: u32,
        TargetName: *mut u16,
        Comment: *mut u16,
        LastWritten: FILETIME,
        CredentialBlobSize: u32,
        CredentialBlob: *mut u8,
        Persist: u32,
        AttributeCount: u32,
        Attributes: *mut c_void,
        TargetAlias: *mut u16,
        UserName: *mut u16,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredWriteW(credential: *const CREDENTIALW, flags: u32) -> i32;
        fn CredReadW(target: *const u16, kind: u32, flags: u32, credential: *mut *mut CREDENTIALW) -> i32;
        fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut c_void);
    }

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn target(acct: &str) -> Vec<u16> {
        wide(&format!("{SERVICE}:{acct}"))
    }

    pub fn get(acct: &str) -> Option<String> {
        let name = target(acct);
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: CredReadW fills `cred` with a buffer we free with CredFree.
        unsafe {
            if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 || cred.is_null() {
                return None;
            }
            let c = &*cred;
            let bytes = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(cred as *mut c_void);
            String::from_utf8(bytes).ok()
        }
    }

    pub fn set(acct: &str, key: &str) -> Result<(), String> {
        let mut name = target(acct);
        let mut user = wide(SERVICE);
        let mut blob = key.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            Comment: std::ptr::null_mut(),
            LastWritten: FILETIME { low: 0, high: 0 },
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user.as_mut_ptr(),
        };
        // SAFETY: every pointer in `cred` points into a buffer that lives until this returns.
        if unsafe { CredWriteW(&cred, 0) } != 0 {
            Ok(())
        } else {
            Err(format!("Credential Manager refused the key: {}", std::io::Error::last_os_error()))
        }
    }

    pub fn delete(acct: &str) {
        let name = target(acct);
        // SAFETY: `name` is a zero-terminated UTF-16 string.
        unsafe {
            CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0);
        }
    }
}

// Linux is only used for tests and CI builds; keys go in a private file there.
#[cfg(not(any(target_os = "macos", windows)))]
mod store {
    fn file(acct: &str) -> std::path::PathBuf {
        crate::platform::install_dir().join("keys").join(acct)
    }
    pub fn get(acct: &str) -> Option<String> {
        std::fs::read_to_string(file(acct)).ok()
    }
    pub fn set(acct: &str, key: &str) -> Result<(), String> {
        let f = file(acct);
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        crate::util::write_private(&f, key).map_err(|e| e.to_string())
    }
    pub fn delete(acct: &str) {
        let _ = std::fs::remove_file(file(acct));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_page_and_the_bridge_file_a_key_under_the_same_address() {
        assert_eq!(super::account(Some("p"), "https://H.example"), super::account(Some("p"), "https://h.example/"));
        assert_eq!(super::account(None, "https://h.example:443/mcp"), super::account(None, "https://h.example/mcp"));
    }

    #[test]
    fn keys_too_long_for_the_password_stores_are_refused() {
        assert!(super::valid_key(&"k".repeat(2048)));
        assert!(!super::valid_key(&"k".repeat(2049)));
    }

    #[test]
    fn a_key_cannot_go_in_a_header_the_bridge_sets_itself() {
        assert!(super::KeySpec::parse("header:Host").is_none());
        assert!(super::KeySpec::parse("header:mcp-session-id").is_none());
        assert!(super::KeySpec::parse("header:X-Api-Key").is_some());
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn key_places_are_read_from_the_entry_and_the_list() {
        assert_eq!(KeySpec::parse("bearer"), Some(KeySpec::Bearer));
        assert_eq!(KeySpec::parse("header:X-Api-Key"), Some(KeySpec::Header("X-Api-Key".into())));
        assert_eq!(KeySpec::parse("query:api_key"), Some(KeySpec::Query("api_key".into())));
        assert_eq!(KeySpec::parse("header:"), None);
        assert_eq!(KeySpec::parse("header:X Api"), None);
        assert_eq!(KeySpec::parse("cookie:x"), None);
        assert_eq!(KeySpec::from_catalog(&json!({ "in": "header", "name": "X-Key" })), Some(KeySpec::Header("X-Key".into())));
        assert_eq!(KeySpec::from_catalog(&json!({ "in": "bearer" })), Some(KeySpec::Bearer));
        assert_eq!(KeySpec::from_catalog(&json!({ "in": "query" })), None);
        for s in ["bearer", "header:X-Key", "query:k"] {
            assert_eq!(KeySpec::parse(s).unwrap().as_arg(), s);
        }
    }

    #[test]
    fn a_query_key_goes_in_the_address_and_the_others_in_a_header() {
        let q = KeySpec::Query("api_key".into());
        assert_eq!(q.url("https://h.example/mcp?x=1", "abc"), "https://h.example/mcp?x=1&api_key=abc");
        assert_eq!(q.header("abc"), None);
        assert_eq!(KeySpec::Bearer.header("abc"), Some(("authorization".into(), "Bearer abc".into())));
        assert_eq!(KeySpec::Bearer.url("https://h.example/mcp", "abc"), "https://h.example/mcp");
    }

    #[test]
    fn only_keys_that_can_be_stored_safely_are_accepted() {
        assert!(valid_key("sk-abc_123.XYZ"));
        assert!(!valid_key(""));
        assert!(!valid_key("has space"));
        assert!(!valid_key("quote\"inside"));
        assert!(!valid_key("back\\slash"));
        assert!(!valid_key("new\nline"));
    }

    #[test]
    fn each_profile_keeps_its_own_key_for_one_server() {
        assert_ne!(account(Some("a"), "https://h/mcp"), account(Some("b"), "https://h/mcp"));
        assert_eq!(account(None, "https://h/mcp"), account(None, "https://h/mcp"));
    }
}

// Writes, reads and removes a throwaway key in the real macOS keychain. Not run by default, since it
// touches the person's keychain: `cargo test real_keychain -- --ignored`.
#[cfg(all(test, target_os = "macos"))]
mod real_keychain {
    #[test]
    #[ignore]
    fn real_keychain_round_trip() {
        let acct = "cmm-test-roundtrip";
        super::store::delete(acct);
        assert_eq!(super::store::get(acct), None);
        super::store::set(acct, "sk-test_123.abc").unwrap();
        assert_eq!(super::store::get(acct).as_deref(), Some("sk-test_123.abc"));
        super::store::set(acct, "sk-replaced").unwrap();
        assert_eq!(super::store::get(acct).as_deref(), Some("sk-replaced"));
        super::store::delete(acct);
        assert_eq!(super::store::get(acct), None);
    }
}
