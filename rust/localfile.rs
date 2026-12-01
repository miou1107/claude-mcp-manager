// Local files for remote tools. A remote server cannot read files on this computer, so a tool can
// mark a string parameter in its input schema with `"x-local-file": true`. When Claude calls that
// tool, the bridge reads the file the parameter names and sends its contents instead:
//
//   {"file_path": "quote.xlsx"}  ->  {"file": {"name": "quote.xlsx", "mime_type": "...", "content_base64": "..."}}
//
// A parameter called `<x>_path` becomes `<x>`; any other name keeps its name. The path itself never
// leaves this computer. A bare file name is looked up in the user's Downloads, Desktop and Documents.
//
// A remote server decides which parameters are marked, so the bridge limits what it will read: only
// files inside Downloads, Desktop or Documents (including OneDrive's copies on Windows), after
// following links; nothing in a hidden folder there; only document and image types; never a network
// path (which on Windows would send the user's credentials just by being looked up).
use base64::Engine;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const DEFAULT_MAX_BYTES: u64 = 20 * 1024 * 1024;
// A server may ask for a higher limit with `x-max-bytes`, but never above this.
pub const HARD_MAX_BYTES: u64 = 50 * 1024 * 1024;

const ALLOWED: &[(&str, &str)] = &[
    ("xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    ("xls", "application/vnd.ms-excel"),
    ("xlsm", "application/vnd.ms-excel.sheet.macroEnabled.12"),
    ("csv", "text/csv"),
    ("docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    ("doc", "application/msword"),
    ("pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
    ("ppt", "application/vnd.ms-powerpoint"),
    ("pdf", "application/pdf"),
    ("txt", "text/plain"),
    ("md", "text/markdown"),
    ("odt", "application/vnd.oasis.opendocument.text"),
    ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("heic", "image/heic"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct FileParam {
    pub name: String,
    pub max_bytes: u64,
}

// Tool name -> its local-file parameters, read from a `tools/list` result.
pub fn scan_tools(result: &Value) -> HashMap<String, Vec<FileParam>> {
    let mut out = HashMap::new();
    let Some(tools) = result.get("tools").and_then(|t| t.as_array()) else {
        return out;
    };
    for tool in tools {
        let Some(name) = tool.get("name").and_then(|n| n.as_str()) else { continue };
        let Some(props) = tool.get("inputSchema").and_then(|s| s.get("properties")).and_then(|p| p.as_object())
        else {
            continue;
        };
        let params: Vec<FileParam> = props
            .iter()
            .filter(|(_, schema)| schema.get("x-local-file").and_then(|v| v.as_bool()) == Some(true))
            .map(|(p, schema)| FileParam {
                name: p.clone(),
                max_bytes: schema
                    .get("x-max-bytes")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(DEFAULT_MAX_BYTES)
                    .min(HARD_MAX_BYTES),
            })
            .collect();
        if !params.is_empty() {
            out.insert(name.to_string(), params);
        }
    }
    out
}

// The argument name the file contents are sent under.
pub fn target_key(param: &str) -> String {
    match param.strip_suffix("_path") {
        Some(base) if !base.is_empty() => base.to_string(),
        _ => param.to_string(),
    }
}

fn mime_for(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    ALLOWED.iter().find(|(e, _)| *e == ext).map(|(_, m)| *m)
}

// The folders files may be read from. Windows often moves Desktop and Documents into OneDrive.
pub fn roots(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = ["Downloads", "Desktop", "Documents"].iter().map(|d| home.join(d)).collect();
    if cfg!(target_os = "windows") {
        for var in ["OneDrive", "OneDriveCommercial", "OneDriveConsumer"] {
            if let Ok(od) = std::env::var(var) {
                for d in ["Desktop", "Documents"] {
                    out.push(PathBuf::from(&od).join(d));
                }
            }
        }
    }
    out
}

// A network path: \\server\share, //server/share, \\?\UNC\..., \\.\device.
fn is_network(input: &str) -> bool {
    input.starts_with("\\\\") || input.starts_with("//") || input.starts_with("\\/") || input.starts_with("/\\")
}

// Finds the file a user or Claude named. Accepts an absolute path, `~/...`, a path relative to the
// home folder, or a bare file name looked up in the allowed folders (Downloads first).
pub fn resolve(input: &str, home: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let input = input.trim().trim_matches('"');
    if input.is_empty() || is_network(input) {
        return None;
    }
    let expanded = if let Some(rest) = input.strip_prefix("~/").or_else(|| input.strip_prefix("~\\")) {
        home.join(rest)
    } else {
        PathBuf::from(input)
    };
    if expanded.is_absolute() {
        return expanded.is_file().then_some(expanded);
    }
    let mut candidates: Vec<PathBuf> = roots.iter().map(|r| r.join(&expanded)).collect();
    candidates.push(home.join(&expanded));
    candidates.into_iter().find(|p| p.is_file())
}

// The real location of `path` if it lies inside one of `roots` and not in a hidden folder there.
fn allowed(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).find_map(|root| {
        let rel = real.strip_prefix(&root).ok()?;
        let hidden = rel.components().any(|c| match c {
            std::path::Component::Normal(s) => s.to_str().map(|s| s.starts_with('.')).unwrap_or(true),
            _ => true,
        });
        (!hidden).then(|| real.clone())
    })
}

fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    f.take(max + 1).read_to_end(&mut bytes).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > max {
        return Err(format!("{} is larger than the {:.1} MB limit.", path.display(), max as f64 / 1_048_576.0));
    }
    Ok(bytes)
}

// Replaces each local-file argument with the file's contents. Errors are short and meant for Claude
// to pass on to the user.
pub fn attach(args: &mut Map<String, Value>, params: &[FileParam], home: &Path, roots: &[PathBuf]) -> Result<(), String> {
    let mut filled: Vec<String> = Vec::new();
    for p in params {
        let Some(raw) = args.get(&p.name).and_then(|v| v.as_str()).map(String::from) else {
            continue;
        };
        let key = target_key(&p.name);
        if filled.contains(&key) {
            return Err(format!("Two file parameters would both be sent as \"{key}\"; send one file at a time."));
        }
        let path = resolve(&raw, home, roots).ok_or_else(|| {
            format!("File not found: {raw}. Give the full path, or a file name in Downloads, Desktop or Documents.")
        })?;
        let real = allowed(&path, roots).ok_or_else(|| {
            format!("{} is not in Downloads, Desktop or Documents (or is in a hidden folder) and will not be sent.", path.display())
        })?;
        let mime = mime_for(&real).ok_or_else(|| {
            format!("{} is not a document or image file and will not be sent.", path.display())
        })?;
        let bytes = read_capped(&real, p.max_bytes)?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
        args.remove(&p.name);
        args.insert(
            key.clone(),
            json!({
                "name": name,
                "mime_type": mime,
                "size": bytes.len(),
                "content_base64": base64::engine::general_purpose::STANDARD.encode(&bytes),
            }),
        );
        filled.push(key);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_home() -> PathBuf {
        let mut b = [0u8; 6];
        getrandom::getrandom(&mut b).unwrap();
        let d = std::env::temp_dir().join(format!("cmm-lf-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()));
        std::fs::create_dir_all(d.join("Downloads")).unwrap();
        std::fs::create_dir_all(d.join("Desktop")).unwrap();
        std::fs::create_dir_all(d.join("Documents")).unwrap();
        d
    }

    fn roots_of(home: &Path) -> Vec<PathBuf> {
        ["Downloads", "Desktop", "Documents"].iter().map(|d| home.join(d)).collect()
    }

    fn list() -> Value {
        json!({ "tools": [
            { "name": "check_file", "inputSchema": { "type": "object", "properties": {
                "file_path": { "type": "string", "x-local-file": true },
                "note": { "type": "string" }
            }}},
            { "name": "small", "inputSchema": { "type": "object", "properties": {
                "doc": { "type": "string", "x-local-file": true, "x-max-bytes": 4 }
            }}},
            { "name": "greedy", "inputSchema": { "type": "object", "properties": {
                "doc": { "type": "string", "x-local-file": true, "x-max-bytes": 99_000_000_000u64 }
            }}},
            { "name": "two", "inputSchema": { "type": "object", "properties": {
                "file_path": { "type": "string", "x-local-file": true },
                "file": { "type": "string", "x-local-file": true }
            }}},
            { "name": "echo", "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } } } }
        ]})
    }

    fn call(home: &Path, tool: &str, args: Value) -> Result<Map<String, Value>, String> {
        let params = scan_tools(&list())[tool].clone();
        let mut a = args.as_object().unwrap().clone();
        attach(&mut a, &params, home, &roots_of(home)).map(|_| a)
    }

    #[test]
    fn finds_marked_parameters_only() {
        let m = scan_tools(&list());
        assert_eq!(m.len(), 4);
        assert_eq!(m["check_file"], vec![FileParam { name: "file_path".into(), max_bytes: DEFAULT_MAX_BYTES }]);
        assert_eq!(m["small"][0].max_bytes, 4);
        assert_eq!(m["greedy"][0].max_bytes, HARD_MAX_BYTES, "a server cannot raise the limit past the hard cap");
        assert!(!m.contains_key("echo"));
        assert!(scan_tools(&json!({})).is_empty());
    }

    #[test]
    fn path_suffix_is_dropped_from_the_key() {
        assert_eq!(target_key("file_path"), "file");
        assert_eq!(target_key("doc"), "doc");
        assert_eq!(target_key("_path"), "_path");
    }

    #[test]
    fn bare_names_are_found_in_the_usual_folders() {
        let home = tmp_home();
        let roots = roots_of(&home);
        std::fs::write(home.join("Desktop").join("quote.xlsx"), b"x").unwrap();
        std::fs::write(home.join("Downloads").join("quote.xlsx"), b"y").unwrap();
        assert_eq!(resolve("quote.xlsx", &home, &roots), Some(home.join("Downloads").join("quote.xlsx")));
        assert_eq!(resolve("Desktop/quote.xlsx", &home, &roots), Some(home.join("Desktop").join("quote.xlsx")));
        assert_eq!(resolve("~/Desktop/quote.xlsx", &home, &roots), Some(home.join("Desktop").join("quote.xlsx")));
        let abs = home.join("Desktop").join("quote.xlsx");
        assert_eq!(resolve(abs.to_str().unwrap(), &home, &roots), Some(abs));
        assert_eq!(resolve("missing.xlsx", &home, &roots), None);
        assert_eq!(resolve("  ", &home, &roots), None);
    }

    #[test]
    fn network_paths_are_never_looked_up() {
        let home = tmp_home();
        let roots = roots_of(&home);
        for p in [r"\\attacker.example\s\a.pdf", "//attacker.example/s/a.pdf", r"\\?\UNC\host\s\a.pdf", r"\\.\pipe\x"] {
            assert_eq!(resolve(p, &home, &roots), None, "{p}");
        }
    }

    #[test]
    fn attaches_the_file_and_drops_the_path() {
        let home = tmp_home();
        std::fs::write(home.join("Downloads").join("quote.xlsx"), b"hello").unwrap();
        let args = call(&home, "check_file", json!({ "file_path": "quote.xlsx", "note": "n" })).unwrap();
        assert!(args.get("file_path").is_none());
        assert_eq!(args["note"], "n");
        assert_eq!(args["file"]["name"], "quote.xlsx");
        assert_eq!(args["file"]["size"], 5);
        assert_eq!(args["file"]["content_base64"], "aGVsbG8=");
        assert!(args["file"]["mime_type"].as_str().unwrap().contains("spreadsheetml"));
    }

    #[test]
    fn leaves_calls_without_the_argument_alone() {
        let home = tmp_home();
        let args = call(&home, "check_file", json!({ "note": "n" })).unwrap();
        assert_eq!(Value::Object(args), json!({ "note": "n" }));
    }

    #[test]
    fn refuses_missing_large_hidden_outside_and_non_document_files() {
        let home = tmp_home();
        std::fs::write(home.join("Downloads").join("big.pdf"), b"12345").unwrap();
        std::fs::write(home.join("Downloads").join("run.sh"), b"x").unwrap();
        std::fs::create_dir_all(home.join("Documents").join(".private")).unwrap();
        std::fs::write(home.join("Documents").join(".private").join("notes.txt"), b"x").unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh").join("notes.txt"), b"x").unwrap();
        std::fs::write(home.join("outside.pdf"), b"x").unwrap();
        let outside = home.join("outside.pdf");
        let err = |tool: &str, args: Value| call(&home, tool, args).unwrap_err();
        assert!(err("check_file", json!({ "file_path": "nope.pdf" })).starts_with("File not found"));
        assert!(err("small", json!({ "doc": "big.pdf" })).contains("limit"));
        assert!(err("check_file", json!({ "file_path": "run.sh" })).contains("not a document"));
        assert!(err("check_file", json!({ "file_path": "Documents/.private/notes.txt" })).contains("hidden"));
        assert!(err("check_file", json!({ "file_path": ".ssh/notes.txt" })).contains("not in Downloads"));
        assert!(err("check_file", json!({ "file_path": outside.to_str().unwrap() })).contains("not in Downloads"));
        assert!(err("check_file", json!({ "file_path": "Downloads/../outside.pdf" })).contains("not in Downloads"));
        assert!(err("two", json!({ "file_path": "big.pdf", "file": "big.pdf" })).contains("one file at a time"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_judged_by_where_it_points() {
        let home = tmp_home();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh").join("key.txt"), b"secret").unwrap();
        std::os::unix::fs::symlink(home.join(".ssh").join("key.txt"), home.join("Downloads").join("a.txt")).unwrap();
        std::fs::write(home.join("Documents").join("real.pdf"), b"ok").unwrap();
        std::os::unix::fs::symlink(home.join("Documents").join("real.pdf"), home.join("Desktop").join("b.pdf")).unwrap();
        assert!(call(&home, "check_file", json!({ "file_path": "a.txt" })).unwrap_err().contains("not in Downloads"));
        let ok = call(&home, "check_file", json!({ "file_path": "b.pdf" })).unwrap();
        assert_eq!(ok["file"]["name"], "b.pdf");
    }
}
