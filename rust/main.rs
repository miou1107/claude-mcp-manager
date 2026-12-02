// On Windows the program is built as a windowed app, so double-clicking it (or Claude starting the
// bridge) opens no terminal window. Claude still talks to the bridge through the pipes it hands over.
#![cfg_attr(windows, windows_subsystem = "windows")]
// Claude MCP Manager: one executable, two modes.
//   (no arguments)  the manager page: install self, start the local page, open the browser
//   bridge <url>    stdio MCP server that forwards to a remote MCP server (started by Claude)
mod account;
mod bridge;
mod catalog;
mod claude_app;
mod config;
mod install;
mod leveldb;
mod localfile;
mod manager;
mod notice;
mod oauth;
mod platform;
mod release_key;
mod report;
mod selfcheck;
mod server;
mod updater;
mod util;
mod version;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_")).collect();

    if matches!(args.first().map(|s| s.as_str()), Some("--version" | "-v" | "profiles" | "selfcheck")) {
        platform::attach_parent_console();
    }

    match args.first().map(|s| s.as_str()) {
        Some("--version") | Some("-v") => {
            println!("claude-mcp-manager {}", version::VERSION);
        }
        // Hidden diagnostic: show the profiles and entries this machine's Claude is seen to have.
        Some("profiles") => {
            let exe = platform::installed_executable();
            for p in platform::claude_profiles() {
                let cfg = p.dir.join("claude_desktop_config.json");
                let acct = match account::read_account(&p.dir) {
                    Some(a) => {
                        let domain = a.email.split('@').nth(1).unwrap_or("?");
                        format!("found(@{domain})")
                    }
                    None => "none".into(),
                };
                let entries = config::read_profile(&p.dir, &exe)
                    .map(|d| {
                        d.entries
                            .iter()
                            .map(|e| format!("{}:{}", e.name, e.kind))
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .unwrap_or_else(|e| format!("err={}", e));
                println!("{}\t{}\tconfig={}\taccount={acct}\tentries=[{entries}]", p.name, p.dir.display(), cfg.exists());
            }
            println!("install_dir   = {}", platform::install_dir().display());
            println!("installed_exe = {}", exe.display());
        }
        // Hidden diagnostic: run the self-check against every profile and print the results.
        Some("selfcheck") => {
            let exe = platform::installed_executable();
            let dir = platform::install_dir();
            for p in platform::claude_profiles() {
                println!("profile: {}", p.name);
                for c in selfcheck::self_check(&p.dir, &exe, &dir) {
                    println!("  [{}] {} — {}", if c.ok { "ok" } else { "!!" }, c.name, c.status);
                }
            }
        }
        Some("bridge") => match args.get(1) {
            Some(url) => bridge::run_bridge(url, &platform::install_dir()),
            None => {
                util::log("bridge", "usage: bridge <url>");
                std::process::exit(2);
            }
        },
        _ => {
            manager::run_manager();
        }
    }
}
