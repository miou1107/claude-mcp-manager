// Local files for remote tools. A remote server cannot read files on this computer, so a tool can
// mark a string parameter in its input schema with `"x-local-file": true`. When Claude calls that
// tool, the bridge reads the file the parameter names and sends its contents instead:
//
//   {"file_path": "quote.xlsx"}  ->  {"file": {"name": "quote.xlsx", "mime_type": "...", "content_base64": "..."}}
//
// A parameter called `<x>_path` becomes `<x>`; any other name keeps its name. The path itself never
// leaves this computer. A bare file name is looked up in the user's Downloads, Desktop and Documents;
// any other folder (a Google Drive or Dropbox folder, a project folder) works with its full path.
//
// A remote server decides which parameters are marked, so the bridge limits what it will read: only
// document and image types; nothing in a folder whose name starts with a dot, such as ~/.ssh, judged
// after following links;
// never a network path typed as \\server\share (which on Windows would send the user's credentials
// just by being looked up).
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

// The folders a bare file name is looked up in. Windows often moves Desktop and Documents into OneDrive.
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

// Where Claude's own sandbox keeps a file the user dragged into the chat. That folder is not on this
// computer, so only the file name in such a path means anything here.
const CLAUDE_UPLOADS: &str = "/mnt/user-data/";

// Claude puts 8 hex digits and a dash in front of the name of a file dragged into the chat
// (`a40db368-quote.xlsx`). The name without them, if the name has them.
fn without_upload_prefix(name: &str) -> Option<&str> {
    let (head, rest) = (name.get(..8)?, name.get(8..)?);
    let rest = rest.strip_prefix('-')?;
    (head.bytes().all(|b| b.is_ascii_hexdigit()) && !rest.is_empty()).then_some(rest)
}

// Finds the file a user or Claude named. Accepts an absolute path, `~/...`, a path relative to the
// home folder, or a bare file name looked up in the allowed folders (Downloads first).
//
// A file the user dragged into Claude reaches the tool under Claude's name for it, such as
// `/mnt/user-data/uploads/a40db368-quote.xlsx`, while the file itself is still `quote.xlsx` in the
// user's Downloads. When the name as given is not found, the original name is looked up in the
// allowed folders, and only there.
pub fn resolve(input: &str, home: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let input = input.trim().trim_matches('"');
    if input.is_empty() || is_network(input) {
        return None;
    }
    resolve_as_given(input, home, roots).or_else(|| resolve_upload(input, roots))
}

fn resolve_as_given(input: &str, home: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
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

// A plain file name that cannot leave the folder it is joined to: no separators, no `.` or `..`,
// and no `:` (on Windows `C:name` would point at another drive's current folder).
fn plain_name(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains([':', '/', '\\'])
}

fn resolve_upload(input: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let name = input.rsplit(['/', '\\']).next()?;
    // A name in Claude's upload folder is tried as it is first, in case the file really has a
    // prefix like `0badcafe-`; a name given anywhere else was already tried as it is.
    let mut names: Vec<&str> = Vec::new();
    if input.starts_with(CLAUDE_UPLOADS) {
        names.push(name);
    }
    names.extend(without_upload_prefix(name));
    for n in names.into_iter().filter(|n| plain_name(n)) {
        let found: Vec<PathBuf> = roots.iter().map(|r| r.join(n)).filter(|p| p.is_file()).collect();
        // The same name in more than one folder: the user most likely dragged in the newest one.
        let newest = found
            .into_iter()
            .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        if let Some(p) = newest {
            eprintln!("[claude-mcp-manager bridge] {name} is the file dragged into Claude; sending {}", p.display());
            return Some(p);
        }
    }
    None
}

// The real location of `path`, after following links, unless a folder on the way starts with a dot.
fn allowed(path: &Path) -> Result<PathBuf, String> {
    let real = std::fs::canonicalize(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let dotted = real.components().any(|c| match c {
        std::path::Component::Normal(s) => s.to_string_lossy().starts_with('.'),
        _ => false,
    });
    if dotted {
        return Err(format!("{} is in a folder whose name starts with a dot and will not be sent.", path.display()));
    }
    Ok(real)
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
        let real = allowed(&path)?;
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
    fn files_dragged_into_claude_are_found_by_their_original_name() {
        let home = tmp_home();
        let roots = roots_of(&home);
        std::fs::write(home.join("Downloads").join("quote.xlsx"), b"x").unwrap();
        let want = Some(home.join("Downloads").join("quote.xlsx"));
        assert_eq!(resolve("/mnt/user-data/uploads/a40db368-quote.xlsx", &home, &roots), want);
        assert_eq!(resolve("a40db368-quote.xlsx", &home, &roots), want);
        assert_eq!(resolve("~/Downloads/1691b97b-quote.xlsx", &home, &roots), want);
        assert_eq!(resolve("/mnt/user-data/uploads/quote.xlsx", &home, &roots), want);
        // A name that only looks like the prefix is not cut.
        assert_eq!(resolve("a40db36-quote.xlsx", &home, &roots), None);
        assert_eq!(resolve("a40db36g-quote.xlsx", &home, &roots), None);
        // A file whose real name has the prefix is still found as it is.
        std::fs::write(home.join("Desktop").join("0badcafe-report.pdf"), b"r").unwrap();
        assert_eq!(resolve("0badcafe-report.pdf", &home, &roots), Some(home.join("Desktop").join("0badcafe-report.pdf")));
        // Only the file name is kept from Claude's upload path, never a folder in it.
        std::fs::create_dir_all(home.join("Downloads").join("uploads")).unwrap();
        std::fs::write(home.join("Downloads").join("uploads").join("deep.xlsx"), b"d").unwrap();
        assert_eq!(resolve("/mnt/user-data/uploads/deep.xlsx", &home, &roots), None);
        // Names that could point outside the folders are never looked up.
        std::fs::write(home.join("secret.pdf"), b"s").unwrap();
        for p in ["a40db368-..", "/mnt/user-data/uploads/..", "/mnt/user-data/uploads/a40db368-.", "a40db368-C:secret.pdf"] {
            assert_eq!(resolve(p, &home, &roots), None, "{p}");
        }
        // A name whose first 8 bytes are not whole characters is left alone, without a panic.
        assert_eq!(resolve("ééééx-quote.xlsx", &home, &roots), None);
    }

    #[test]
    fn a_dragged_name_in_claudes_folder_is_tried_as_it_is_first() {
        let home = tmp_home();
        let roots = roots_of(&home);
        std::fs::write(home.join("Downloads").join("report.pdf"), b"a").unwrap();
        std::fs::write(home.join("Desktop").join("0badcafe-report.pdf"), b"b").unwrap();
        assert_eq!(
            resolve("/mnt/user-data/uploads/0badcafe-report.pdf", &home, &roots),
            Some(home.join("Desktop").join("0badcafe-report.pdf"))
        );
    }

    #[test]
    fn the_newest_copy_is_sent_when_several_folders_have_the_dragged_name() {
        let home = tmp_home();
        let roots = roots_of(&home);
        let old = home.join("Downloads").join("quote.xlsx");
        let new = home.join("Desktop").join("quote.xlsx");
        std::fs::write(&old, b"old").unwrap();
        std::fs::write(&new, b"new").unwrap();
        let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(earlier).unwrap();
        assert_eq!(resolve("/mnt/user-data/uploads/a40db368-quote.xlsx", &home, &roots), Some(new));
    }

    #[test]
    fn a_dragged_file_is_attached_under_its_original_name() {
        let home = tmp_home();
        std::fs::write(home.join("Downloads").join("quote.xlsx"), b"hello").unwrap();
        let args = call(&home, "check_file", json!({ "file_path": "/mnt/user-data/uploads/a40db368-quote.xlsx" })).unwrap();
        assert_eq!(args["file"]["name"], "quote.xlsx");
        assert_eq!(args["file"]["content_base64"], "aGVsbG8=");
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
    fn refuses_missing_large_hidden_and_non_document_files() {
        let home = tmp_home();
        std::fs::write(home.join("Downloads").join("big.pdf"), b"12345").unwrap();
        std::fs::write(home.join("Downloads").join("run.sh"), b"x").unwrap();
        std::fs::create_dir_all(home.join("Documents").join(".private")).unwrap();
        std::fs::write(home.join("Documents").join(".private").join("notes.txt"), b"x").unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh").join("notes.txt"), b"x").unwrap();
        let err = |tool: &str, args: Value| call(&home, tool, args).unwrap_err();
        assert!(err("check_file", json!({ "file_path": "nope.pdf" })).starts_with("File not found"));
        assert!(err("small", json!({ "doc": "big.pdf" })).contains("limit"));
        assert!(err("check_file", json!({ "file_path": "run.sh" })).contains("not a document"));
        assert!(err("check_file", json!({ "file_path": "Documents/.private/notes.txt" })).contains("starts with a dot"));
        assert!(err("check_file", json!({ "file_path": ".ssh/notes.txt" })).contains("starts with a dot"));
        let ssh = home.join(".ssh").join("notes.txt");
        assert!(err("check_file", json!({ "file_path": ssh.to_str().unwrap() })).contains("starts with a dot"));
        assert!(err("two", json!({ "file_path": "big.pdf", "file": "big.pdf" })).contains("one file at a time"));
    }

    #[test]
    fn files_in_any_folder_the_user_names_are_sent() {
        let home = tmp_home();
        let drive = home.join("Library").join("CloudStorage").join("GoogleDrive-a").join("My Drive");
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(drive.join("quote.xlsx"), b"g").unwrap();
        std::fs::write(home.join("outside.pdf"), b"o").unwrap();
        let full = drive.join("quote.xlsx");
        let a = call(&home, "check_file", json!({ "file_path": full.to_str().unwrap() })).unwrap();
        assert_eq!(a["file"]["content_base64"], "Zw==");
        let b = call(&home, "check_file", json!({ "file_path": "~/outside.pdf" })).unwrap();
        assert_eq!(b["file"]["name"], "outside.pdf");
        let c = call(&home, "check_file", json!({ "file_path": "Downloads/../outside.pdf" })).unwrap();
        assert_eq!(c["file"]["name"], "outside.pdf");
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
        assert!(call(&home, "check_file", json!({ "file_path": "a.txt" })).unwrap_err().contains("starts with a dot"));
        let ok = call(&home, "check_file", json!({ "file_path": "b.pdf" })).unwrap();
        assert_eq!(ok["file"]["name"], "b.pdf");
    }
}
