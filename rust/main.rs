// On Windows the program is built as a windowed app, so double-clicking it (or Claude starting the
// bridge) opens no terminal window. Claude still talks to the bridge through the pipes it hands over.
#![cfg_attr(windows, windows_subsystem = "windows")]
// Claude MCP Manager: one executable, two modes.
//   (no arguments)  the manager page: install self, start the local page, show it in a window
//   bridge <url>    stdio MCP server that forwards to a remote MCP server (started by Claude)
mod account;
mod apikey;
mod bridge;
mod catalog;
mod claude_app;
mod config;
mod count;
mod install;
mod leveldb;
mod localfile;
mod manager;
mod notice;
mod oauth;
mod platform;
mod release_key;
mod report;
mod route;
mod selfcheck;
mod server;
mod updater;
mod util;
mod version;
mod window;

// `bridge <url> [--profile=<id>] [--key=<place>]`: the id says which Claude profile the entry belongs
// to; the key place says where a server that takes an API key wants it.
fn bridge_args(args: &[String]) -> Option<(String, Option<String>, Option<String>)> {
    let url = args.first()?.clone();
    let flag = |prefix: &str| {
        args[1..]
            .iter()
            .filter_map(|a| a.strip_prefix(prefix))
            .find(|v| !v.is_empty())
            .map(String::from)
    };
    Some((url, flag("--profile="), flag(apikey::KEY_ARG)))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_")).collect();

    if matches!(args.first().map(|s| s.as_str()), Some("--version" | "-v" | "profiles" | "selfcheck")) {
        platform::attach_parent_console();
    }

    if matches!(args.first().map(|s| s.as_str()), None | Some("bridge")) {
        install::refresh_start_menu_icon_once(&platform::install_dir(), version::VERSION);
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
        // Used by an older manager page after an update: this newer copy does the restart and
        // prints the result as JSON.
        Some("restart-claude") => {
            println!("{}", claude_app::restart_claude());
        }
        Some("bridge") => match bridge_args(&args[1..]) {
            Some((url, profile, key)) => {
                bridge::run_bridge(&url, profile.as_deref(), key.as_deref(), &platform::install_dir())
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_arguments_carry_an_optional_profile_id() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(bridge_args(&a(&["https://h/mcp"])), Some(("https://h/mcp".into(), None, None)));
        assert_eq!(
            bridge_args(&a(&["https://h/mcp", "--profile=abc"])),
            Some(("https://h/mcp".into(), Some("abc".into()), None))
        );
        assert_eq!(
            bridge_args(&a(&["https://h/mcp", "--profile=abc", "--key=header:X-Key"])),
            Some(("https://h/mcp".into(), Some("abc".into()), Some("header:X-Key".into())))
        );
        assert_eq!(bridge_args(&a(&["https://h/mcp", "--profile="])), Some(("https://h/mcp".into(), None, None)));
        assert_eq!(bridge_args(&a(&[])), None);
    }
}
