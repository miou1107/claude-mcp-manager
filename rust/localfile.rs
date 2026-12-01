// Local files for remote tools. A remote server cannot read files on this computer, so a tool can
// mark a string parameter in its input schema with `"x-local-file": true`. When Claude calls that
// tool, the bridge reads the file the parameter names and sends its contents instead:
//
//   {"file_path": "quote.xlsx"}  ->  {"file": {"name": "quote.xlsx", "mime_type": "...", "content_base64": "..."}}
//
// A parameter called `<x>_path` becomes `<x>`; any other name keeps its name. The path itself never
// leaves this computer. A bare file name is looked up in the user's Downloads, Desktop and Documents.
// Only document and image types are read, so a server cannot ask for keys or settings files.
use base64::Engine;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_MAX_BYTES: u64 = 20 * 1024 * 1024;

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
                max_bytes: schema.get("x-max-bytes").and_then(|v| v.as_u64()).unwrap_or(DEFAULT_MAX_BYTES),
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

// Finds the file a user or Claude named. Accepts an absolute path, `~/...`, a path relative to the
// home folder, or a bare file name looked up in Downloads, Desktop and Documents (in that order).
pub fn resolve(input: &str, home: &Path) -> Option<PathBuf> {
    let input = input.trim().trim_matches('"');
    if input.is_empty() {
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
    let mut candidates = vec![home.join(&expanded)];
    for dir in ["Downloads", "Desktop", "Documents"] {
        candidates.push(home.join(dir).join(&expanded));
    }
    candidates.into_iter().find(|p| p.is_file())
}

// A hidden folder or file anywhere in the path (".ssh", ".config", ".env").
fn is_hidden(path: &Path) -> bool {
    path.components().any(|c| match c {
        std::path::Component::Normal(s) => s.to_str().map(|s| s.starts_with('.')).unwrap_or(false),
        _ => false,
    })
}

// Replaces each local-file argument with the file's contents. Errors are short and meant for Claude
// to pass on to the user.
pub fn attach(args: &mut Map<String, Value>, params: &[FileParam], home: &Path) -> Result<(), String> {
    for p in params {
        let Some(raw) = args.get(&p.name).and_then(|v| v.as_str()).map(String::from) else {
            continue;
        };
        let path = resolve(&raw, home).ok_or_else(|| {
            format!("File not found: {raw}. Give the full path, or a file name in Downloads, Desktop or Documents.")
        })?;
        if is_hidden(&path) {
            return Err(format!("{} is in a hidden folder and will not be sent.", path.display()));
        }
        let mime = mime_for(&path).ok_or_else(|| {
            format!("{} is not a document or image file and will not be sent.", path.display())
        })?;
        let size = std::fs::metadata(&path).map(|m| m.len()).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        if size > p.max_bytes {
            return Err(format!(
                "{} is {:.1} MB; the limit is {:.1} MB.",
                path.display(),
                size as f64 / 1_048_576.0,
                p.max_bytes as f64 / 1_048_576.0
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
        args.remove(&p.name);
        args.insert(
            target_key(&p.name),
            json!({
                "name": name,
                "mime_type": mime,
                "size": size,
                "content_base64": base64::engine::general_purpose::STANDARD.encode(bytes),
            }),
        );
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

    fn list() -> Value {
        json!({ "tools": [
            { "name": "check_file", "inputSchema": { "type": "object", "properties": {
                "file_path": { "type": "string", "x-local-file": true },
                "note": { "type": "string" }
            }}},
            { "name": "small", "inputSchema": { "type": "object", "properties": {
                "doc": { "type": "string", "x-local-file": true, "x-max-bytes": 4 }
            }}},
            { "name": "echo", "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } } } }
        ]})
    }

    #[test]
    fn finds_marked_parameters_only() {
        let m = scan_tools(&list());
        assert_eq!(m.len(), 2);
        assert_eq!(m["check_file"], vec![FileParam { name: "file_path".into(), max_bytes: DEFAULT_MAX_BYTES }]);
        assert_eq!(m["small"][0].max_bytes, 4);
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
        std::fs::write(home.join("Desktop").join("quote.xlsx"), b"x").unwrap();
        std::fs::write(home.join("Downloads").join("quote.xlsx"), b"y").unwrap();
        assert_eq!(resolve("quote.xlsx", &home), Some(home.join("Downloads").join("quote.xlsx")));
        assert_eq!(resolve("Desktop/quote.xlsx", &home), Some(home.join("Desktop").join("quote.xlsx")));
        assert_eq!(resolve("~/Desktop/quote.xlsx", &home), Some(home.join("Desktop").join("quote.xlsx")));
        let abs = home.join("Desktop").join("quote.xlsx");
        assert_eq!(resolve(abs.to_str().unwrap(), &home), Some(abs));
        assert_eq!(resolve("missing.xlsx", &home), None);
        assert_eq!(resolve("  ", &home), None);
    }

    #[test]
    fn attaches_the_file_and_drops_the_path() {
        let home = tmp_home();
        std::fs::write(home.join("Downloads").join("quote.xlsx"), b"hello").unwrap();
        let params = &scan_tools(&list())["check_file"];
        let mut args = json!({ "file_path": "quote.xlsx", "note": "n" }).as_object().unwrap().clone();
        attach(&mut args, params, &home).unwrap();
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
        let params = &scan_tools(&list())["check_file"];
        let mut args = json!({ "note": "n" }).as_object().unwrap().clone();
        attach(&mut args, params, &home).unwrap();
        assert_eq!(Value::Object(args), json!({ "note": "n" }));
    }

    #[test]
    fn refuses_missing_large_hidden_and_non_document_files() {
        let home = tmp_home();
        std::fs::write(home.join("Downloads").join("big.pdf"), b"12345").unwrap();
        std::fs::write(home.join("Downloads").join("run.sh"), b"x").unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh").join("notes.txt"), b"x").unwrap();
        let small = &scan_tools(&list())["small"];
        let check = &scan_tools(&list())["check_file"];
        let call = |params: &[FileParam], key: &str, v: &str| {
            let mut a = Map::new();
            a.insert(key.into(), json!(v));
            attach(&mut a, params, &home)
        };
        assert!(call(check, "file_path", "nope.pdf").unwrap_err().starts_with("File not found"));
        assert!(call(small, "doc", "big.pdf").unwrap_err().contains("limit"));
        assert!(call(check, "file_path", "run.sh").unwrap_err().contains("not a document"));
        assert!(call(check, "file_path", ".ssh/notes.txt").unwrap_err().contains("hidden"));
    }
}
