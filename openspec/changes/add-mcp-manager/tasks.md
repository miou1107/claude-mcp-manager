## 1. Project setup

- [x] 1.1 package.json, MIT license, privacy scan script and pre-push hook
- [x] 1.2 README, FILELIST, CHANGELOG

## 2. Config management

- [x] 2.1 Profile discovery (macOS, Windows) with tests on fake folders
- [x] 2.2 Entry classification and safe writes with tests (backup, preferences kept, invalid JSON, twice)
- [x] 2.3 Name and URL validation, name from URL
- [x] 2.4 Extension list

## 3. Manager page

- [x] 3.1 i18n string table (approved en and zh-Hant) and page from the prototype
- [x] 3.2 HTTP server: token, Host check, API, heartbeat exit, single instance
- [x] 3.3 Restart Claude (quit and reopen, Windows desktop-only)

## 4. URL bridge

- [x] 4.1 Stdio to Streamable HTTP proxy, SSE fallback
- [x] 4.2 OAuth provider with loopback callback and token storage
- [x] 4.3 Test against a public MCP server (no OAuth) and an OAuth server

## 5. Self-update

- [x] 5.1 Release check, download, SHA-256 verify, lock
- [x] 5.2 Swap (macOS .app, Windows .old) and cleanup on start

## 6. Packaging and release

- [x] 6.1 Build script: darwin-arm64 .app (ad-hoc signed, LSUIElement), windows-x64 exe
- [x] 6.2 Release script: SHA256SUMS, GitHub Release upload
- [ ] 6.3 Install on the owner's Mac, add a public MCP URL, use its tools in Claude
