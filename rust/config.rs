// Reads and changes the mcpServers entries of one Claude profile folder.
// Every write backs up the file first and edits only the text of the one entry being changed, so
// Claude's other settings and their formatting stay as they were. The config must be plain JSON.
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const CONFIG_FILE: &str = "claude_desktop_config.json";
const MAX_BACKUPS: usize = 10;

#[derive(Debug)]
pub struct ConfigError {
    pub code: &'static str,
}
impl ConfigError {
    fn new(code: &'static str) -> Self {
        ConfigError { code }
    }
}
impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.code)
    }
}

#[derive(Clone, Copy)]
enum Indent {
    Tab,
    Spaces(usize),
}
impl Indent {
    fn unit(&self) -> String {
        match self {
            Indent::Tab => "\t".into(),
            Indent::Spaces(n) => " ".repeat(*n),
        }
    }
}

struct State {
    file: PathBuf,
    raw: Option<String>,
    config: Value,
    indent: Indent,
    eol: String,
    newline: bool,
    bom: bool,
}

fn detect_indent(raw: &str) -> Indent {
    // First line that begins with whitespace followed by a quoted key.
    for line in raw.lines() {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let lead = &line[..line.len() - trimmed.len()];
        if !lead.is_empty() && trimmed.starts_with('"') {
            return if lead.contains('\t') {
                Indent::Tab
            } else {
                Indent::Spaces(lead.len())
            };
        }
    }
    Indent::Spaces(2)
}

fn load(dir: &Path) -> Result<State, ConfigError> {
    let file = dir.join(CONFIG_FILE);
    if !file.exists() {
        return Ok(State {
            file,
            raw: None,
            config: Value::Object(Default::default()),
            indent: Indent::Spaces(2),
            eol: "\n".into(),
            newline: true,
            bom: false,
        });
    }
    let mut raw = fs::read_to_string(&file).map_err(|_| ConfigError::new("unreadable"))?;
    let bom = raw.starts_with('\u{feff}');
    if bom {
        raw = raw.trim_start_matches('\u{feff}').to_string();
    }
    let config: Value = if raw.trim().is_empty() {
        Value::Object(Default::default())
    } else {
        serde_json::from_str(&raw).map_err(|_| ConfigError::new("invalid_json"))?
    };
    if !config.is_object() {
        return Err(ConfigError::new("invalid_json"));
    }
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" }.to_string();
    let newline = raw.is_empty() || raw.ends_with('\n');
    let indent = detect_indent(&raw);
    Ok(State {
        file,
        raw: Some(raw),
        config,
        indent,
        eol,
        newline,
        bom,
    })
}

fn norm_path(s: &str) -> String {
    let r = s.replace('\\', "/");
    if cfg!(target_os = "windows") {
        r.to_lowercase()
    } else {
        r
    }
}

pub fn is_bridge_entry(entry: &Value, exe: &Path) -> bool {
    let cmd = entry.get("command").and_then(|v| v.as_str());
    let args = entry.get("args").and_then(|v| v.as_array());
    match (cmd, args) {
        (Some(cmd), Some(args)) => {
            norm_path(cmd) == norm_path(&exe.to_string_lossy())
                && args.first().and_then(|v| v.as_str()) == Some("bridge")
                && args.get(1).map(|v| v.is_string()).unwrap_or(false)
        }
        _ => false,
    }
}

pub fn valid_url(url: &str) -> bool {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    match url::Url::parse(url) {
        Ok(u) => u.scheme() == "https" && u.host_str().map(|h| h.contains('.')).unwrap_or(false),
        Err(_) => false,
    }
}

pub fn name_from_url(url: &str) -> String {
    let host = match url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)) {
        Some(h) => h,
        None => return String::new(),
    };
    let mut labels: Vec<String> = host.split('.').filter(|s| !s.is_empty()).map(String::from).collect();
    while labels.len() > 2 && matches!(labels[0].as_str(), "www" | "mcp" | "api") {
        labels.remove(0);
    }
    if labels.len() == 2 && labels[0] == "www" {
        labels.remove(0);
    }
    labels.into_iter().next().unwrap_or_default()
}

fn unique_name(base: &str, taken: &[String]) -> String {
    let root = if base.is_empty() { "mcp" } else { base };
    let mut name = root.to_string();
    let mut k = 2;
    while taken.iter().any(|t| t == &name) {
        name = format!("{root}-{k}");
        k += 1;
    }
    name
}

// --- raw JSON scanner: finds object members and their byte spans in valid JSON text ---

struct Member {
    key: String,
    start: usize, // at the key's opening quote
    end: usize,   // just after the value
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

// `i` at an opening quote; returns index just after the closing quote.
fn scan_string(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    i
}

// `i` at the first byte of a JSON value; returns index just after it.
fn scan_value(b: &[u8], i: usize) -> usize {
    match b.get(i) {
        Some(b'"') => scan_string(b, i),
        Some(b'{') | Some(b'[') => {
            let (open, close) = if b[i] == b'{' { (b'{', b'}') } else { (b'[', b']') };
            let mut depth = 0i32;
            let mut j = i;
            while j < b.len() {
                match b[j] {
                    b'"' => {
                        j = scan_string(b, j);
                        continue;
                    }
                    c if c == open => depth += 1,
                    c if c == close => {
                        depth -= 1;
                        if depth == 0 {
                            return j + 1;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            j
        }
        _ => {
            // number / true / false / null: read until a delimiter.
            let mut j = i;
            while j < b.len() && !matches!(b[j], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                j += 1;
            }
            j
        }
    }
}

// Given the index of an object's opening '{', returns its members and the index of its '}'.
fn object_members(b: &[u8], open: usize) -> (Vec<Member>, usize) {
    let mut members = Vec::new();
    let mut i = skip_ws(b, open + 1);
    while i < b.len() && b[i] != b'}' {
        if b[i] != b'"' {
            break;
        }
        let key_start = i;
        let key_end = scan_string(b, i);
        let key = String::from_utf8_lossy(&b[key_start + 1..key_end - 1]).into_owned();
        let colon = skip_ws(b, key_end);
        if b.get(colon) != Some(&b':') {
            break;
        }
        let val_start = skip_ws(b, colon + 1);
        let val_end = scan_value(b, val_start);
        members.push(Member {
            key,
            start: key_start,
            end: val_end,
        });
        i = skip_ws(b, val_end);
        if i < b.len() && b[i] == b',' {
            i = skip_ws(b, i + 1);
        }
    }
    (members, i)
}

fn root_open(b: &[u8]) -> usize {
    skip_ws(b, 0)
}

// Renders a value as pretty JSON, with every line after the first prefixed to sit at `base_indent`.
fn render_value(value: &Value, unit: &str, base_indent: &str, eol: &str) -> String {
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(unit.as_bytes());
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    value.serialize(&mut ser).expect("serialize value");
    let text = String::from_utf8(buf).expect("utf8");
    let mut out = String::new();
    for (idx, line) in text.split('\n').enumerate() {
        if idx > 0 {
            out.push_str(eol);
            out.push_str(base_indent);
        }
        out.push_str(line);
    }
    out
}

// Names of the current mcpServers entries, in file order.
fn server_names(state: &State) -> Vec<String> {
    let raw = match &state.raw {
        Some(r) => r,
        None => return Vec::new(),
    };
    let b = raw.as_bytes();
    let (root, _) = object_members(b, root_open(b));
    if let Some(m) = root.iter().find(|m| m.key == "mcpServers") {
        let val_start = skip_ws(b, {
            // start of the value: after the key and colon
            let colon = skip_ws(b, scan_string(b, m.start));
            colon + 1
        });
        if b.get(val_start) == Some(&b'{') {
            let (members, _) = object_members(b, val_start);
            return members.into_iter().map(|m| m.key).collect();
        }
    }
    Vec::new()
}

fn mcp_object_span(b: &[u8]) -> Option<(usize, Vec<Member>, usize)> {
    let (root, _) = object_members(b, root_open(b));
    let m = root.iter().find(|m| m.key == "mcpServers")?;
    let colon = skip_ws(b, scan_string(b, m.start));
    let val_start = skip_ws(b, colon + 1);
    if b.get(val_start) != Some(&b'{') {
        return None;
    }
    let (members, close) = object_members(b, val_start);
    Some((val_start, members, close))
}

// Inserts or replaces mcpServers[name] = value, preserving every other entry's text.
fn put_entry(state: &mut State, name: &str, value: &Value, insertion_index: Option<usize>) {
    let unit = state.indent.unit();
    let eol = state.eol.clone();
    let indent1 = unit.clone();
    let indent2 = unit.repeat(2);
    let raw = state.raw.clone().filter(|r| !r.trim().is_empty());

    let value_text = render_value(value, &unit, &indent2, &eol);
    let prop = format!("\"{name}\": {value_text}");

    // No file yet, or mcpServers is missing / not an object: write a whole mcpServers object.
    let has_object = raw
        .as_deref()
        .map(|r| mcp_object_span(r.as_bytes()).is_some())
        .unwrap_or(false);

    if !has_object {
        let inner_text = {
            let v = render_value(value, &unit, &indent2, &eol);
            format!("{{{eol}{indent2}\"{name}\": {v}{eol}{indent1}}}")
        };
        let mcp_value: String = inner_text;
        match raw {
            None => {
                state.raw = Some(format!("{{{eol}{indent1}\"mcpServers\": {mcp_value}{eol}}}{eol}"));
            }
            Some(r) => {
                let b = r.as_bytes();
                let root_brace = root_open(b);
                let (root_members, root_close) = object_members(b, root_brace);
                // Replace an existing non-object mcpServers, else append a new root member.
                if let Some(m) = root_members.iter().find(|m| m.key == "mcpServers") {
                    let colon = skip_ws(b, scan_string(b, m.start));
                    let val_start = skip_ws(b, colon + 1);
                    let val_end = scan_value(b, val_start);
                    let mut s = String::new();
                    s.push_str(&r[..val_start]);
                    s.push_str(&mcp_value);
                    s.push_str(&r[val_end..]);
                    state.raw = Some(s);
                } else if root_members.is_empty() {
                    let s = format!("{{{eol}{indent1}\"mcpServers\": {mcp_value}{eol}}}");
                    // keep anything after the root object (rare)
                    let tail = &r[root_close + 1..];
                    state.raw = Some(format!("{s}{tail}"));
                } else {
                    let last = root_members.last().unwrap();
                    let mut s = String::new();
                    s.push_str(&r[..last.end]);
                    s.push_str(&format!(",{eol}{indent1}\"mcpServers\": {mcp_value}"));
                    s.push_str(&r[last.end..]);
                    state.raw = Some(s);
                }
            }
        }
        return;
    }

    // mcpServers object exists: insert or replace one member.
    let r = raw.unwrap();
    let b = r.as_bytes();
    let (val_start, members, close) = mcp_object_span(b).unwrap();

    if let Some(existing) = members.iter().find(|m| m.key == name) {
        // Replace the member's value text in place (preserve key and formatting around it).
        let colon = skip_ws(b, scan_string(b, existing.start));
        let v_start = skip_ws(b, colon + 1);
        let mut s = String::new();
        s.push_str(&r[..v_start]);
        s.push_str(&value_text);
        s.push_str(&r[existing.end..]);
        state.raw = Some(s);
        return;
    }

    if members.is_empty() {
        let mut s = String::new();
        s.push_str(&r[..val_start]);
        s.push_str(&format!("{{{eol}{indent2}{prop}{eol}{indent1}}}"));
        s.push_str(&r[close + 1..]);
        state.raw = Some(s);
        return;
    }

    match insertion_index {
        Some(k) if k < members.len() => {
            let at = members[k].start;
            let mut s = String::new();
            s.push_str(&r[..at]);
            s.push_str(&format!("{prop},{eol}{indent2}"));
            s.push_str(&r[at..]);
            state.raw = Some(s);
        }
        _ => {
            let last = members.last().unwrap();
            let mut s = String::new();
            s.push_str(&r[..last.end]);
            s.push_str(&format!(",{eol}{indent2}{prop}"));
            s.push_str(&r[last.end..]);
            state.raw = Some(s);
        }
    }
}

// Removes mcpServers[name], fixing commas so the rest stays valid and unchanged.
fn remove_entry(state: &mut State, name: &str) {
    let r = match state.raw.clone() {
        Some(r) => r,
        None => return,
    };
    let b = r.as_bytes();
    let (val_start, members, close) = match mcp_object_span(b) {
        Some(x) => x,
        None => return,
    };
    let idx = match members.iter().position(|m| m.key == name) {
        Some(i) => i,
        None => return,
    };
    let mut s = String::new();
    if members.len() == 1 {
        // Only member: collapse to an empty object.
        s.push_str(&r[..val_start]);
        s.push_str("{}");
        s.push_str(&r[close + 1..]);
    } else if idx < members.len() - 1 {
        // Remove this member and the gap up to the next one.
        s.push_str(&r[..members[idx].start]);
        s.push_str(&r[members[idx + 1].start..]);
    } else {
        // Last member: remove the preceding comma/gap and this member.
        s.push_str(&r[..members[idx - 1].end]);
        s.push_str(&r[members[idx].end..]);
    }
    state.raw = Some(s);
}

// Tells apart the Claude profiles on one computer, so each signs in to a server on its own: two
// profiles that add the same address (a work and a personal account) must not share one sign-in.
// A hash of the folder path, so the config does not spell out the folder or the user name.
pub fn profile_id(dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    // Resolve the parent, which exists even before Claude creates the profile folder, so the id is
    // the same before and after the folder appears.
    let path = match (dir.parent(), dir.file_name()) {
        (Some(parent), Some(name)) => fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf()).join(name),
        _ => dir.to_path_buf(),
    };
    let hash = Sha256::digest(path.to_string_lossy().as_bytes());
    hash.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

const PROFILE_ARG: &str = "--profile=";

fn bridge_args(url: &str, dir: &Path, key: Option<&str>) -> Value {
    let mut args = vec![Value::from("bridge"), Value::from(url), Value::from(format!("{PROFILE_ARG}{}", profile_id(dir)))];
    if let Some(k) = key {
        args.push(Value::from(format!("{}{k}", crate::apikey::KEY_ARG)));
    }
    Value::Array(args)
}

fn bridge_value(exe: &Path, url: &str, dir: &Path, key: Option<&str>) -> Value {
    serde_json::json!({ "command": exe.to_string_lossy(), "args": bridge_args(url, dir, key) })
}

// Where the entry's API key goes (`bearer`, `header:Name`, `query:name`), for servers that take one.
fn entry_key(entry: &Value) -> Option<String> {
    entry
        .get("args")?
        .as_array()?
        .iter()
        .skip(2)
        .filter_map(|v| v.as_str()?.strip_prefix(crate::apikey::KEY_ARG))
        .find(|k| crate::apikey::KeySpec::parse(k).is_some())
        .map(String::from)
}

// The profile id an entry carries; entries written before ids existed have none.
fn entry_profile(entry: &Value) -> Option<String> {
    entry
        .get("args")?
        .as_array()?
        .iter()
        .skip(2)
        .filter_map(|v| v.as_str()?.strip_prefix(PROFILE_ARG))
        .find(|id| !id.is_empty())
        .map(String::from)
}

// --- public API ---

#[derive(Serialize)]
pub struct Entry {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    // Which sign-in this entry uses; not shown on the page.
    #[serde(skip)]
    pub profile: Option<String>,
    // Where this server takes an API key; the page shows the Key tag for these entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Serialize)]
pub struct ProfileData {
    pub entries: Vec<Entry>,
    pub extensions: Vec<String>,
}

pub fn read_profile(dir: &Path, exe: &Path) -> Result<ProfileData, ConfigError> {
    let state = load(dir)?;
    let names = server_names(&state);
    let servers = state.config.get("mcpServers");
    let entries = names
        .into_iter()
        .map(|name| {
            let e = servers.and_then(|s| s.get(&name));
            if let Some(e) = e {
                if is_bridge_entry(e, exe) {
                    let source = e
                        .get("args")
                        .and_then(|a| a.get(1))
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    return Entry {
                        name,
                        kind: "url".into(),
                        source,
                        profile: entry_profile(e),
                        key: entry_key(e),
                    };
                }
            }
            Entry {
                name,
                kind: "local".into(),
                source: None,
                profile: None,
                key: None,
            }
        })
        .collect();
    Ok(ProfileData {
        entries,
        extensions: read_extensions(dir),
    })
}

pub fn read_extensions(dir: &Path) -> Vec<String> {
    let registry = dir.join("extensions-installations.json");
    if let Ok(text) = fs::read_to_string(&registry) {
        if let Ok(data) = serde_json::from_str::<Value>(&text) {
            if let Some(exts) = data.get("extensions").and_then(|v| v.as_object()) {
                return exts
                    .iter()
                    .map(|(id, x)| {
                        x.get("manifest")
                            .and_then(|m| {
                                m.get("display_name")
                                    .or_else(|| m.get("name"))
                                    .and_then(|v| v.as_str())
                            })
                            .map(String::from)
                            .unwrap_or_else(|| id.clone())
                    })
                    .collect();
            }
        }
    }
    fs::read_dir(dir.join("Claude Extensions"))
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
pub fn add_entry(dir: &Path, name: &str, url: &str, exe: &Path) -> Result<String, ConfigError> {
    add_entry_with_key(dir, name, url, exe, None)
}

// `key` says where the server takes an API key (from the recommended list), or None.
pub fn add_entry_with_key(dir: &Path, name: &str, url: &str, exe: &Path, key: Option<&str>) -> Result<String, ConfigError> {
    let mut state = load(dir)?;
    let url = url.trim();
    if !valid_url(url) {
        return Err(ConfigError::new("invalid_url"));
    }
    if key.is_some_and(|k| crate::apikey::KeySpec::parse(k).is_none()) {
        return Err(ConfigError::new("invalid_key_place"));
    }
    let taken = server_names(&state);
    let name = name.trim();
    let final_name = if name.is_empty() {
        unique_name(&name_from_url(url), &taken)
    } else {
        if taken.iter().any(|t| t == name) {
            return Err(ConfigError::new("duplicate_name"));
        }
        name.to_string()
    };
    let original = state.raw.clone();
    put_entry(&mut state, &final_name, &bridge_value(exe, url, dir, key), None);
    save(dir, &state, original.as_deref())?;
    Ok(final_name)
}

pub fn edit_entry(
    dir: &Path,
    old_name: &str,
    name: &str,
    url: &str,
    exe: &Path,
) -> Result<String, ConfigError> {
    let mut state = load(dir)?;
    let names = server_names(&state);
    if !names.iter().any(|n| n == old_name) {
        return Err(ConfigError::new("not_found"));
    }
    let current = state
        .config
        .get("mcpServers")
        .and_then(|s| s.get(old_name))
        .cloned()
        .unwrap_or(Value::Null);
    if !is_bridge_entry(&current, exe) {
        return Err(ConfigError::new("not_editable"));
    }
    let url = url.trim();
    if !valid_url(url) {
        return Err(ConfigError::new("invalid_url"));
    }
    let name = name.trim();
    let final_name = if name.is_empty() { old_name } else { name };
    if final_name != old_name && names.iter().any(|n| n == final_name) {
        return Err(ConfigError::new("duplicate_name"));
    }
    // Preserve any extra fields the entry had, update command + args. The API key place stays.
    let key = entry_key(&current);
    let mut value = current;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("command".into(), Value::String(exe.to_string_lossy().into_owned()));
        obj.insert("args".into(), bridge_args(url, dir, key.as_deref()));
    }
    let original = state.raw.clone();
    if final_name == old_name {
        put_entry(&mut state, old_name, &value, None);
    } else {
        let index = names.iter().position(|n| n == old_name);
        remove_entry(&mut state, old_name);
        put_entry(&mut state, final_name, &value, index);
    }
    save(dir, &state, original.as_deref())?;
    Ok(final_name.to_string())
}

pub fn delete_entry(dir: &Path, name: &str) -> Result<String, ConfigError> {
    let mut state = load(dir)?;
    let names = server_names(&state);
    if !names.iter().any(|n| n == name) {
        return Err(ConfigError::new("not_found"));
    }
    let original = state.raw.clone();
    remove_entry(&mut state, name);
    save(dir, &state, original.as_deref())?;
    Ok(name.to_string())
}

fn two_digits(n: u64) -> String {
    format!("{n:02}")
}

// UTC timestamp YYYYMMDD-HHMMSS-mmm for backup filenames (sortable and unique enough).
fn stamp() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs();
    let ms = now.subsec_millis();
    let days = secs / 86400;
    let sod = secs % 86400;
    let (h, mi, s) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days as i64 + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}{}{}-{}{}{}-{:03}",
        y,
        two_digits(m as u64),
        two_digits(d as u64),
        two_digits(h),
        two_digits(mi),
        two_digits(s),
        ms
    )
}

fn prune_backups(dir: &Path) {
    let mut ours: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .map(is_backup_name)
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    ours.sort();
    let extra = ours.len().saturating_sub(MAX_BACKUPS);
    for p in ours.into_iter().take(extra) {
        let _ = fs::remove_file(p);
    }
}

fn is_backup_name(n: &str) -> bool {
    // claude_desktop_config.backup-YYYYMMDD-HHMMSS[-mmm][-k].json
    let Some(rest) = n.strip_prefix("claude_desktop_config.backup-") else {
        return false;
    };
    let Some(rest) = rest.strip_suffix(".json") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('-').collect();
    parts.len() >= 2
        && parts[0].len() == 8
        && parts[0].chars().all(|c| c.is_ascii_digit())
        && parts[1].len() == 6
        && parts[1].chars().all(|c| c.is_ascii_digit())
}

fn save(dir: &Path, state: &State, original: Option<&str>) -> Result<(), ConfigError> {
    let raw = state.raw.as_deref().unwrap_or("{}\n");
    // Never write something that is not valid JSON.
    serde_json::from_str::<Value>(raw).map_err(|_| ConfigError::new("internal"))?;

    if original.is_some() {
        let mut backup = dir.join(format!("claude_desktop_config.backup-{}.json", stamp()));
        let mut k = 2;
        while backup.exists() {
            backup = dir.join(format!("claude_desktop_config.backup-{}-{}.json", stamp(), k));
            k += 1;
        }
        let _ = fs::copy(&state.file, &backup);
        prune_backups(dir);
    } else {
        let _ = fs::create_dir_all(dir);
    }

    let mut body = raw.to_string();
    if !body.ends_with('\n') && state.newline {
        body.push('\n');
    }
    if state.bom {
        body.insert(0, '\u{feff}');
    }
    let tmp = state.file.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&tmp, &body).map_err(|_| ConfigError::new("internal"))?;
    #[cfg(unix)]
    if let Some(_o) = original {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(&state.file) {
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(meta.permissions().mode() & 0o777));
        }
    }
    fs::rename(&tmp, &state.file).map_err(|_| ConfigError::new("internal"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "cmm-cfg-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::create_dir_all(&d);
        d
    }

    fn exe() -> PathBuf {
        PathBuf::from("C:/Users/Vin/AppData/Local/claude-mcp-manager/claude-mcp-manager.exe")
    }

    fn read(dir: &Path) -> String {
        fs::read_to_string(dir.join(CONFIG_FILE)).unwrap()
    }

    #[test]
    fn add_to_missing_file() {
        let d = tmp();
        let name = add_entry(&d, "weather", "https://weather.example/mcp", &exe()).unwrap();
        assert_eq!(name, "weather");
        let txt = read(&d);
        let v: Value = serde_json::from_str(&txt).unwrap();
        assert!(is_bridge_entry(v["mcpServers"]["weather"].clone().as_object().map(|_| &v["mcpServers"]["weather"]).unwrap(), &exe()));
    }

    #[test]
    fn preserves_other_entries_and_keys() {
        let d = tmp();
        // A hand-formatted config with a local entry and an unrelated root key.
        let input = "{\n  \"globalShortcut\": \"Ctrl+Space\",\n  \"mcpServers\": {\n    \"OPS\": {\n      \"command\": \"ops-local\",\n      \"args\": [\"serve\"]\n    }\n  }\n}\n";
        fs::write(d.join(CONFIG_FILE), input).unwrap();
        add_entry(&d, "weather", "https://weather.example/mcp", &exe()).unwrap();
        let txt = read(&d);
        // The untouched entry and root key must still be present verbatim.
        assert!(txt.contains("\"globalShortcut\": \"Ctrl+Space\""), "root key kept:\n{txt}");
        assert!(txt.contains("\"OPS\": {\n      \"command\": \"ops-local\",\n      \"args\": [\"serve\"]\n    }"), "OPS kept:\n{txt}");
        let v: Value = serde_json::from_str(&txt).unwrap();
        assert_eq!(v["mcpServers"]["weather"]["args"][1], "https://weather.example/mcp");
        // Order preserved: OPS first, weather second.
        let names = server_names(&load(&d).unwrap());
        assert_eq!(names, vec!["OPS".to_string(), "weather".to_string()]);
    }

    #[test]
    fn each_claude_profile_gets_its_own_sign_in_id() {
        let work = tmp();
        let home = tmp();
        add_entry(&work, "ops", "https://ops.example/mcp", &exe()).unwrap();
        add_entry(&home, "ops", "https://ops.example/mcp", &exe()).unwrap();
        let args = |d: &Path| {
            let v: Value = serde_json::from_str(&read(d)).unwrap();
            v["mcpServers"]["ops"]["args"].clone()
        };
        assert_eq!(args(&work)[0], "bridge");
        assert_eq!(args(&work)[1], "https://ops.example/mcp");
        assert_eq!(args(&work)[2], format!("--profile={}", profile_id(&work)));
        assert_ne!(profile_id(&work), profile_id(&home));
        let later = std::env::temp_dir().join(format!("cmm-cfg-later-{}", std::process::id()));
        let before = profile_id(&later);
        fs::create_dir_all(&later).unwrap();
        assert_eq!(profile_id(&later), before, "the id is the same before and after the folder exists");
        let _ = fs::remove_dir_all(&later);
        let entry = |d: &Path| read_profile(d, &exe()).unwrap().entries.into_iter().next().unwrap();
        assert_eq!(entry(&work).profile, Some(profile_id(&work)));
        assert_eq!(entry(&work).source.as_deref(), Some("https://ops.example/mcp"));

        // Editing the address keeps the profile id.
        edit_entry(&work, "ops", "ops", "https://ops2.example/mcp", &exe()).unwrap();
        assert_eq!(args(&work)[2], format!("--profile={}", profile_id(&work)));
    }

    #[test]
    fn entries_written_before_profile_ids_still_read() {
        let d = tmp();
        let exe_s = exe().to_string_lossy().replace('\\', "\\\\");
        let input = format!(
            "{{\n  \"mcpServers\": {{\n    \"ops\": {{\n      \"command\": \"{exe_s}\",\n      \"args\": [\"bridge\", \"https://ops.example/mcp\"]\n    }}\n  }}\n}}\n"
        );
        fs::write(d.join(CONFIG_FILE), input).unwrap();
        let e = read_profile(&d, &exe()).unwrap().entries.into_iter().next().unwrap();
        assert_eq!(e.kind, "url");
        assert_eq!(e.source.as_deref(), Some("https://ops.example/mcp"));
        assert_eq!(e.profile, None);

        // Editing it adds the profile id and keeps the entry's other fields.
        let mut v: Value = serde_json::from_str(&read(&d)).unwrap();
        v["mcpServers"]["ops"]["env"] = serde_json::json!({ "KEEP": "1" });
        fs::write(d.join(CONFIG_FILE), serde_json::to_string_pretty(&v).unwrap()).unwrap();
        edit_entry(&d, "ops", "ops", "https://ops.example/mcp", &exe()).unwrap();
        let v: Value = serde_json::from_str(&read(&d)).unwrap();
        assert_eq!(v["mcpServers"]["ops"]["args"][2], format!("--profile={}", profile_id(&d)));
        assert_eq!(v["mcpServers"]["ops"]["env"]["KEEP"], "1");
    }

    #[test]
    fn edit_and_delete() {
        let d = tmp();
        add_entry(&d, "a", "https://a.example/mcp", &exe()).unwrap();
        add_entry(&d, "b", "https://b.example/mcp", &exe()).unwrap();
        // edit b's url, keep name
        edit_entry(&d, "b", "b", "https://b2.example/mcp", &exe()).unwrap();
        let v: Value = serde_json::from_str(&read(&d)).unwrap();
        assert_eq!(v["mcpServers"]["b"]["args"][1], "https://b2.example/mcp");
        // rename a -> c, position kept (first)
        edit_entry(&d, "a", "c", "https://a.example/mcp", &exe()).unwrap();
        let names = server_names(&load(&d).unwrap());
        assert_eq!(names, vec!["c".to_string(), "b".to_string()]);
        // delete c
        delete_entry(&d, "c").unwrap();
        let names = server_names(&load(&d).unwrap());
        assert_eq!(names, vec!["b".to_string()]);
        // valid json throughout
        serde_json::from_str::<Value>(&read(&d)).unwrap();
    }

    #[test]
    fn rejects_bad_url_and_dupes() {
        let d = tmp();
        assert!(add_entry(&d, "x", "http://insecure.example", &exe()).is_err());
        add_entry(&d, "x", "https://x.example/mcp", &exe()).unwrap();
        assert_eq!(add_entry(&d, "x", "https://y.example/mcp", &exe()).unwrap_err().code, "duplicate_name");
    }

    #[test]
    fn name_from_url_strips_prefixes() {
        assert_eq!(name_from_url("https://mcp.weather.example/x"), "weather");
        assert_eq!(name_from_url("https://api.github.com"), "github");
        assert_eq!(name_from_url("https://www.notion.so"), "notion");
    }
}
