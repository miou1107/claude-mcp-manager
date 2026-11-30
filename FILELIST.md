# File list

| Path | What it is |
|---|---|
| `src/main.js` | Entry point: manager page (no arguments) or `bridge <url>` |
| `src/manager.js` | Manager mode: self-install, local server, browser, idle exit, update check |
| `src/server.js` | HTTP server and API behind the page (token and Host checks) |
| `src/ui/index.html` | The manager page (approved prototype layout, English and Chinese strings) |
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
| `test/fixtures/` | Fake remote MCP servers, fake OAuth server, fake browser, LevelDB file writer |
| `scripts/build.mjs` | Builds `dist/`: macOS `.app` zip, Windows `.exe`, `SHA256SUMS` |
| `scripts/release.mjs` | Signs and publishes a GitHub Release |
| `scripts/release-keygen.mjs` | Creates the release signing key (once) |
| `scripts/embed-ui.mjs` | Embeds the page and logo into `src/generated/ui.js` |
| `scripts/make-icons.mjs` | Regenerates `assets/AppIcon.icns` and `assets/icon.ico` from the logo SVGs (macOS) |
| `assets/logo.svg`, `assets/logo-macos.svg` | App logo (full tile, and with the macOS icon margin) |
| `assets/AppIcon.icns`, `assets/icon.ico` | Generated app icons for macOS and Windows |
| `scripts/privacy-scan.mjs` | Blocks pushes that contain personal or company details |
| `.githooks/pre-push` | Runs the privacy scan before every push |
| `docs/prototype/index.html` | Approved screen prototype (fake sample data) |
| `docs/index.html`, `docs/zh-tw/index.html` | GitHub Pages homepage, English and Traditional Chinese |
| `docs/assets/` | Homepage logo and screenshots (fake sample data) |
| `docs/.nojekyll` | Tells GitHub Pages to serve the folder as plain files |
| `openspec/` | OpenSpec change `add-mcp-manager`: proposal, design, specs, tasks |
| `README.md`, `CHANGELOG.md`, `LICENSE` | Documentation and license |
