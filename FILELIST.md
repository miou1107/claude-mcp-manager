# File list

| Path | What it is |
|---|---|
| `src/main.js` | Entry point: manager page (no arguments) or `bridge <url>` |
| `src/manager.js` | Manager mode: self-install, local server, browser, idle exit, update check |
| `src/server.js` | HTTP server and API behind the page (token and Host checks) |
| `src/ui/index.html` | The manager page (approved marketplace prototype layout, English and Chinese strings) |
| `src/generated/ui.js` | Page embedded as a module (built by `scripts/embed-ui.mjs`, not committed) |
| `src/account.js` | Sign-in email of a Claude profile, read from its Local Storage |
| `src/leveldb.js` | Read-only LevelDB reader (log and snappy-compressed table files) |
| `src/config.js` | Read, add, edit, delete `mcpServers` entries; backups; extension list |
| `src/platform.js` | Claude profile folders and install paths on macOS and Windows |
| `src/bridge.js` | Stdio-to-remote MCP proxy (Streamable HTTP, SSE fallback) |
| `src/oauth.js` | OAuth client provider: token storage and 127.0.0.1 callback |
| `src/pages.js` | Page shown in the browser after signing in |
| `src/claudeApp.js` | Quit and reopen Claude Desktop |
| `src/install.js` | Copy the program into the install folder |
| `src/updater.js` | GitHub Releases check, signature and checksum verification, in-place swap |
| `src/release-key.js` | Public key that release checksum lists must be signed with |
| `src/version.js` | Running version (baked in at build time) |
| `src/util.js` | Logging to stderr, private file writes, opening the browser |
| `test/*.test.js` | Tests (`npm test`) |
| `relay/server.mjs`, `relay/Dockerfile`, `relay/compose.yaml` | Problem-report relay: receives reports from the page and files them as English GitHub issues, assigned to the maintainer, with the maintainer's token; stores attached screenshots in the reports repository; keeps the anonymous install count and shows it on a private stats page |
| `test/fixtures/` | Fake remote MCP servers (including one with a local-file tool), fake OAuth server, fake browser, LevelDB file writer |
| `scripts/build.mjs` | Builds `dist/`: macOS `.app` zip, Windows `.exe`, `SHA256SUMS` |
| `scripts/release.mjs` | Signs and publishes a GitHub Release |
| `scripts/release-keygen.mjs` | Creates the release signing key (once) |
| `scripts/embed-ui.mjs` | Embeds the page and logo into `src/generated/ui.js` |
| `scripts/make-icons.mjs` | Regenerates `assets/AppIcon.icns` and `assets/icon.ico` from the logo SVGs (macOS) |
| `assets/logo.svg`, `assets/logo-macos.svg` | App logo (full tile, and with the macOS icon margin) |
| `assets/AppIcon.icns`, `assets/icon.ico` | Generated app icons for macOS and Windows |
| `scripts/update-third-party.mjs` | Rebuilds the third-party list from the open-source remote MCP list, keeping servers people can use from the manager |
| `scripts/third-party-overrides.json` | Categories, Chinese and English descriptions, address fixes, extra entries and exclusions for the third-party list |
| `docs/catalog/third-party.json` | The third-party list the page shows, served on GitHub Pages (rebuilt weekly) |
| `scripts/privacy-scan.mjs` | Blocks pushes that contain personal or company details |
| `.githooks/pre-push` | Runs the privacy scan before every push |
| `docs/prototype/index.html` | First approved screen prototype (fake sample data) |
| `docs/prototype/marketplace.html` | Approved marketplace prototype the page follows (example sample data) |
| `docs/prototype/sign-in.html` | Approved prototype for the sign-in tags and when the sign-in page opens |
| `docs/prototype/api-key.html` | Approved prototype for the Key tags and the Key dialog |
| `docs/prototype/report-screenshot.html` | Approved prototype for screenshots in a problem report and in the issue |
| `docs/prototype/third-party-categories.html` | Approved prototype for the third-party categories, with Custom install at the bottom |
| `docs/prototype/error-reasons.html` | Approved prototype for showing why a server connection failed |
| `docs/prototype/recommended-cards.html` | Approved prototype for recommended cards with a logo, a longer description, sample questions and a guide link (example data) |
| `docs/index.html`, `docs/zh-tw/index.html` | GitHub Pages homepage, English and Traditional Chinese |
| `docs/assets/` | Homepage logo and screenshots (fake sample data) |
| `docs/install.sh`, `docs/install.ps1` | One-line installers for macOS and Windows, served from GitHub Pages; CI runs both against the latest release |
| `docs/.nojekyll` | Tells GitHub Pages to serve the folder as plain files |
| `openspec/` | OpenSpec changes `add-mcp-manager`, `show-profile-account`, `add-update-button`, `add-local-file-params`, `add-sign-in-tags-and-api-keys`, `add-report-screenshots`, `add-install-count`: proposals, specs, tasks |
| `README.md`, `CHANGELOG.md`, `LICENSE` | Documentation and license |

## Rust rewrite (`rust/`, in progress)

Same behaviour as the JavaScript files above, reimplemented so each platform ships one small native binary.

| Path | What it is |
|---|---|
| `Cargo.toml` | Crate manifest and size-optimized release profile |
| `build.rs` | Puts `assets/icon.ico` into the Windows program as its icon (writes a resource object for the linker; no extra crates); turns on the window for macOS and Windows MSVC builds |
| `tests/windows_icon.rs` | Windows only: fails when the built program carries no icon |
| `rust/main.rs` | Entry point: manager page (no arguments), `bridge <url> [--profile=<id>]`, or `restart-claude` (used by an older page after an update) |
| `rust/manager.rs` | Manager mode: self-install, local server, shows the page in its window (browser if the window cannot start), brings a running window to the front, idle exit for the browser page, latest-release lookup; reopens itself with the installed copy after an update |
| `rust/window.rs` | The page's own window (WebView2 on Windows, WKWebView on macOS); other addresses open in the browser; macOS menu bar for copy, paste and quit |
| `rust/server.rs` | HTTP server and API behind the page (token and Host checks), version and update endpoints (including whether a newer copy is installed), reopen endpoint, focus endpoint for a second launch, sign-in (2-minute limit), sign-in cancel and Key endpoints, embeds the page; logs every change made from the page |
| `rust/account.rs` | Sign-in email of a Claude profile, read from its Local Storage, then IndexedDB |
| `rust/leveldb.rs` | Read-only LevelDB reader (log and snappy-compressed table files) |
| `rust/config.rs` | Read, add, edit, delete `mcpServers` entries, preserving other text; where an entry's Key goes (`--key=`); backups |
| `rust/count.rs` | Anonymous install count: random install ID, once a day on the first open, turned off by `CMM_NO_COUNT` or a `no-count` file |
| `rust/platform.rs` | Claude profile folders and install paths on macOS and Windows; hides helper windows on Windows |
| `rust/bridge.rs` | Stdio-to-remote MCP proxy (Streamable HTTP, JSON and SSE); answers Claude while a browser sign-in is still open and brings the tools in when it finishes; opens the sign-in page only through a `sign_in` tool Claude calls after asking; renews a sign-in before it ends; sends the server's Key |
| `rust/catalog.rs` | Fetches and checks the recommended-servers list (address from `CMM_CATALOG_URL`) and the public third-party list, including where a server's Key goes, its category, and a recommended card's logo, guide page and sample questions |
| `rust/apikey.rs` | API Keys: where a server expects one, and storing it in the macOS Keychain or the Windows Credential Manager |
| `rust/localfile.rs` | Reads a file on this computer for a tool parameter marked `x-local-file` and sends its contents |
| `rust/oauth.rs` | OAuth client: discovery (asks the server where its sign-in settings are, then the well-known addresses), dynamic registration, PKCE, 127.0.0.1 callback on one port per server address; one sign-in shared by every bridge for a server; refresh-token renewal without the browser (the callback port is held with a plain listener and becomes a web server only for a browser sign-in); when a sign-in ends |
| `rust/claude_app.rs` | Quit and reopen Claude Desktop; after an update the newer installed copy does the restart; Windows test that "no Claude running" counts as closed; on Windows only this sign-in session's Claude is closed, and the log says what kept a restart from closing |
| `rust/install.rs` | Copy the program into the install folder; Windows swap; once per version, repairs the Start menu shortcut icon only when it is wrong |
| `rust/updater.rs` | GitHub Releases check (at most hourly per computer), Ed25519 signature and checksum verification, in-place swap |
| `rust/selfcheck.rs` | After-install checks: installed, config found, each server reachable, signed in or needs sign-in, Key missing or refused, and why a connection failed; checks a Key before it is stored |
| `rust/release_key.rs` | Public key that release checksum lists must be signed with |
| `rust/version.rs` | Running version (from Cargo.toml at build time) |
| `rust/util.rs` | Logging to stderr and to `logs/` in the install folder, private file writes, opening the browser, HTTPS agent (OS TLS) |
| `rust/notice.rs` | The "Installed" window shown once after self-install (macOS dialog, Windows message box) |
| `rust/report.rs` | Builds a problem report (optional message and email, versions, servers, self-check, log tail, the end of Claude's own log for each server without the messages), checks attached screenshots by their bytes, and posts it to the relay |
| `rust/route.rs` | Connection resolver every HTTPS agent uses: for servers in `CMM_ALT_PORT_HOSTS` (OPS), when no secure connection can be set up on port 443 and one can on 8443, connects on 8443 with the address unchanged |
| `.cargo/config.toml` | Windows-GNU build flags |
| `.github/workflows/ci.yml` | Builds and tests on Windows, macOS and Linux; uploads each binary |
| `.github/workflows/third-party-list.yml` | Weekly (or by hand): rebuilds `docs/catalog/third-party.json` and commits it when it changed |
| `.github/workflows/release.yml` | On a `v*` tag, builds the binaries, packages the macOS `.app`, and opens a draft release with `SHA256SUMS` |
| `assets/Info.plist.template` | macOS `.app` Info.plist, version filled in at release time |
| `scripts/sign-release.mjs` | Signs a draft release's `SHA256SUMS` locally with the release key and publishes it |
| `RELEASING.md` | Maintainer handoff: how to sign and publish a release on the key machine |
