## Context

Claude Desktop reads `mcpServers` from `claude_desktop_config.json` in each Claude data folder. Entries
there launch a local program over stdio; a remote URL cannot be listed directly. The same file also
holds Claude's own `preferences`, which must survive every change.

## Goals / Non-Goals

**Goals:** add a remote MCP server with only a name and a URL; list, edit, delete; macOS and Windows
(including the Microsoft Store build); silent self-update.

**Non-Goals:** account connectors (stored server-side), editing or removing desktop extensions, editing
local-program entries (delete only), code signing in v1.

## Decisions

1. **One executable, two modes.** The program is its own bridge: a URL entry is
   `{"command": "<installed executable>", "args": ["bridge", "<url>"]}`. An entry is "ours" (editable)
   when `command` resolves to the installed executable and `args[0] === "bridge"`. Everything else is a
   "local program": shown without its command, delete only.
2. **Own proxy on `@modelcontextprotocol/sdk`** rather than bundling `mcp-remote`: raw JSON-RPC
   pass-through between `StdioServerTransport` and `StreamableHTTPClientTransport` (fallback
   `SSEClientTransport`), with an `OAuthClientProvider` that opens the browser and receives the code on
   a 127.0.0.1 callback. Tokens, client registration and PKCE verifier live under the install folder,
   one file per server URL hash, mode 600. Smaller binary and no CLI argument parsing to keep in sync.
3. **Minimal-diff config writes.** Parse, change one key under `mcpServers`, serialise with the indent
   detected from the original file (default 2), keep key order, trailing newline as before. Back up to
   `claude_desktop_config.backup-<timestamp>.json` before each write. Refuse to write when the file is
   not valid JSON.
4. **Local page security.** Server binds 127.0.0.1 only, checks the `Host` header (blocks DNS
   rebinding), and every `/api/*` call needs a random session token that is passed in the page URL and
   kept in a mode-600 file so a second launch can reopen the same page. Second launch: if the preferred
   port answers as this app, open the browser there and exit.
5. **Lifetime.** The page sends a heartbeat every 5 s and when it becomes visible; the server exits
   3 minutes after the last one (browsers slow background-tab timers to about once a minute), or
   3 minutes after start if the page never connects.
6. **i18n.** Strings live in one table with `en` and `zh-Hant`; Chinese is chosen when
   `navigator.language` starts with `zh`, otherwise English. Chinese strings are the approved prototype
   text verbatim.
7. **Self-update.** `GET https://api.github.com/repos/<owner>/<repo>/releases/latest` (unauthenticated,
   5 s timeout). Assets: `claude-mcp-manager-mac-arm64.zip` (the `.app`), `claude-mcp-manager-win-x64.exe`,
   and `SHA256SUMS`. Download to the install folder, verify SHA-256, then swap: Windows renames the
   running exe to `.old` (deleted on next start); macOS replaces the whole `.app` folder. Manager mode
   checks on every start; bridge mode at most once a day, in the background after the stdio transport
   is connected, errors swallowed and logged to `update.log`. A lock file prevents several bridge
   processes from updating at once.
8. **Packaging.** `bun build --compile` for `bun-darwin-arm64` and `bun-windows-x64` from one Mac. The
   macOS binary goes into `Claude MCP Manager.app/Contents/MacOS/claude-mcp-manager` with
   `LSUIElement` (no Dock icon; the browser page is the UI) and an ad-hoc bundle signature. Windows uses
   `--windows-hide-console` so double-clicking does not open a console window.

## Risks / Trade-offs

- Silent updates from a public repo: a stolen GitHub token could ship code to every user. Decided
  2026-11-30 (owner): `SHA256SUMS` starts with a `version X.Y.Z` line and is signed with an Ed25519 key
  whose public half is compiled in; the private key stays on the release machine (backed up in the
  owner's secret store). Releases are published from that machine with `scripts/release.mjs`.
- A first OAuth sign-in can outlast Claude's initialize timeout; the bridge keeps running until the
  browser returns, saves the tokens, and the next Claude start connects without asking.
- Known gaps for a later change: a remote server that forgets its session (404) is not re-initialized
  until Claude restarts; OAuth tokens are shared per URL across Claude profiles on the same computer.
- `--windows-hide-console` and stdio pipes from Claude: must be verified on Windows.
- Unsigned app: first launch shows the OS warning on both platforms; documented in the README.

## Open Questions

(none)
