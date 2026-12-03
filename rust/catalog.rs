// Recommended MCP servers shown at the top of the manager page. The list is kept outside this public
// repository, on a site its owner can edit without a new release; the program only knows its
// address, given at build time (CMM_CATALOG_URL) or, for tests, at run time. A build without an
// address, or a list that cannot be fetched, simply shows no recommendations.
use serde_json::{json, Value};
use std::time::Duration;

const MAX_ITEMS: usize = 200;
const MAX_TEXT: usize = 120;

pub fn catalog_url() -> Option<String> {
    std::env::var("CMM_CATALOG_URL")
        .ok()
        .or_else(|| option_env!("CMM_CATALOG_URL").map(String::from))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn text(v: &Value, key: &str) -> String {
    let s = v.get(key).and_then(|x| x.as_str()).unwrap_or("").trim();
    s.chars().take(MAX_TEXT).collect()
}

// Whole field or nothing: a cut-off address would install a broken server.
fn field(v: &Value, key: &str) -> String {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

const MAX_URL: usize = 2048;

fn https(s: &str) -> bool {
    s.len() <= MAX_URL && crate::config::valid_url(s)
}

// Keeps only items the page can install: a name and an https:// address. Text is cut to a sane
// length and anything unexpected is dropped, since the list comes from outside the program.
pub fn sanitize(list: &Value) -> Vec<Value> {
    let items = list.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    items
        .iter()
        .filter_map(|it| {
            let name = text(it, "name");
            let url = field(it, "url");
            if name.is_empty() || !https(&url) {
                return None;
            }
            let id = Some(text(it, "id")).filter(|s| !s.is_empty()).unwrap_or_else(|| name.clone());
            let docs = Some(field(it, "docs")).filter(|s| https(s));
            let desc = it.get("desc").cloned().unwrap_or(Value::Null);
            // A server that takes an API key: where the key goes, and the page to get one.
            let api_key = it.get("apiKey").and_then(|k| {
                let spec = crate::apikey::KeySpec::from_catalog(k)?;
                let signup = Some(field(k, "signup")).filter(|s| https(s));
                Some(json!({ "place": spec.as_arg(), "signup": signup }))
            });
            Some(json!({
                "id": id,
                "name": name,
                "url": url,
                "docs": docs,
                "icon": text(it, "icon"),
                "needsSignIn": it.get("needsSignIn").and_then(|x| x.as_bool()).unwrap_or(false),
                "category": Some(text(it, "category")).filter(|c| CATEGORIES.contains(&c.as_str())).unwrap_or_else(|| "other".into()),
                "desc": { "zh": text(&desc, "zh"), "en": text(&desc, "en") },
                "apiKey": api_key,
            }))
        })
        .take(MAX_ITEMS)
        .collect()
}

// The page's categories for the third-party list; anything else shows under "Other".
const CATEGORIES: [&str; 6] = ["work", "design", "lookup", "dev", "sales", "other"];

// The third-party list is public: it is built weekly from an open-source list of remote MCP servers
// (scripts/update-third-party.mjs) and served from this repository's GitHub Pages. Tests point it
// elsewhere; an empty value turns it off, and the page then shows its built-in list.
const PUBLIC_LIST: &str = "https://miou1107.github.io/claude-mcp-manager/catalog/third-party.json";

pub fn public_url() -> Option<String> {
    let url = std::env::var("CMM_PUBLIC_CATALOG_URL").unwrap_or_else(|_| PUBLIC_LIST.to_string());
    Some(url.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn fetch() -> Result<Vec<Value>, String> {
    catalog_url().map(|u| fetch_from(&u)).unwrap_or(Ok(Vec::new()))
}

pub fn fetch_public() -> Result<Vec<Value>, String> {
    public_url().map(|u| fetch_from(&u)).unwrap_or(Ok(Vec::new()))
}

fn fetch_from(url: &str) -> Result<Vec<Value>, String> {
    let agent = crate::util::http_agent(Duration::from_secs(8));
    let resp = agent
        .get(url)
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| e.to_string())?;
    let body = resp.into_string().map_err(|e| e.to_string())?;
    let list: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    Ok(sanitize(&list))
}

#[cfg(test)]
mod key_tests {
    use super::sanitize;
    use serde_json::json;

    #[test]
    fn a_server_that_takes_a_key_says_where_it_goes_and_where_to_get_one() {
        let list = json!({ "items": [
            { "name": "A", "url": "https://a.example/mcp",
              "apiKey": { "in": "header", "name": "X-Api-Key", "signup": "https://a.example/keys" } },
            { "name": "B", "url": "https://b.example/mcp", "apiKey": { "in": "cookie", "name": "k" } },
            { "name": "C", "url": "https://c.example/mcp", "apiKey": { "in": "bearer", "signup": "http://c.example/keys" } },
        ] });
        let out = sanitize(&list);
        assert_eq!(out[0]["apiKey"], json!({ "place": "header:X-Api-Key", "signup": "https://a.example/keys" }));
        assert!(out[1]["apiKey"].is_null(), "an unknown place is dropped");
        assert_eq!(out[2]["apiKey"], json!({ "place": "bearer", "signup": null }), "only https sign-up pages");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_installable_items_and_drops_the_rest() {
        let list = json!({ "items": [
            { "id": "A", "name": "Alpha", "url": "https://a.example/mcp", "docs": "https://a.example/",
              "needsSignIn": true, "desc": { "zh": "甲", "en": "First" } },
            { "id": "B", "name": "Beta", "url": "" },
            { "name": "Gamma", "url": "http://g.example/mcp" },
            { "name": "", "url": "https://d.example/mcp" },
            { "name": "Echo", "url": "https://e.example/mcp", "docs": "javascript:alert(1)" },
            { "name": "Local", "url": "https://localhost/mcp" },
            { "name": "Long", "url": format!("https://l.example/{}", "a".repeat(3000)) }
        ]});
        let out = sanitize(&list);
        assert_eq!(out.len(), 2, "no host with a dot, or an over-long address, is dropped");
        assert_eq!(out[0]["id"], "A");
        assert_eq!(out[0]["needsSignIn"], true);
        assert!(out[0]["apiKey"].is_null());
        assert_eq!(out[0]["desc"]["en"], "First");
        assert_eq!(out[1]["id"], "Echo", "a missing id falls back to the name");
        assert!(out[1]["docs"].is_null(), "only https:// documentation links are kept");
    }

    #[test]
    fn a_category_the_page_does_not_know_shows_under_other() {
        let out = sanitize(&json!({ "items": [
            { "name": "A", "url": "https://a.example/mcp", "category": "work" },
            { "name": "B", "url": "https://b.example/mcp", "category": "<b>x</b>" },
            { "name": "C", "url": "https://c.example/mcp" },
        ] }));
        let cats: Vec<&str> = out.iter().map(|i| i["category"].as_str().unwrap()).collect();
        assert_eq!(cats, ["work", "other", "other"]);
    }

    #[test]
    fn the_published_third_party_list_is_kept_whole() {
        let text = include_str!("../docs/catalog/third-party.json");
        let list: Value = serde_json::from_str(text).unwrap();
        let n = list["items"].as_array().unwrap().len();
        let out = sanitize(&list);
        assert_eq!(out.len(), n, "every published server passes the page's checks");
        assert!(out.iter().all(|i| i["category"] != "" && i["desc"]["zh"] != ""));
    }

    #[test]
    fn long_text_is_cut_and_bad_lists_give_nothing() {
        let long = "x".repeat(500);
        let out = sanitize(&json!({ "items": [{ "name": long, "url": "https://x.example/mcp" }] }));
        assert_eq!(out[0]["name"].as_str().unwrap().chars().count(), MAX_TEXT);
        assert!(sanitize(&json!({ "nope": 1 })).is_empty());
        assert!(sanitize(&json!([1, 2])).is_empty());
    }
}
