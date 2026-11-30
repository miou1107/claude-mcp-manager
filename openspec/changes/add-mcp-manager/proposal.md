## Why

Some Claude Team plans block custom connectors and desktop extensions, so members cannot add a remote
MCP server from Claude's settings. Claude Desktop still loads `mcpServers` from
`claude_desktop_config.json`. A small tool that edits that file, and bridges a remote URL to the local
stdio entry Claude expects, lets anyone add a remote MCP server by typing a name and a URL.

## What Changes

- New standalone program (one file per OS) with two modes:
  - No arguments: copies itself to a stable install folder, starts a local page on 127.0.0.1 and opens
    the browser. The page lists, adds, edits and deletes MCP entries for one Claude profile.
  - `bridge <url>`: stdio MCP server that forwards every message to a remote MCP server (Streamable
    HTTP, falling back to SSE, with OAuth when the server requires it).
- Silent self-update from the repository's GitHub Releases, verified before replacing anything.
- Packaging: macOS `.app` bundle (no Terminal window), Windows single `.exe`.
- UI in English, with Traditional Chinese when the browser language is Chinese.

## Capabilities

### New Capabilities
- `config-management`: find Claude profiles, read and change `mcpServers` entries safely, list installed
  desktop extensions read-only.
- `manager-page`: the local web page and its HTTP API, restart of Claude with confirmation.
- `url-bridge`: stdio-to-remote MCP proxy with transport fallback and OAuth.
- `self-update`: version check against GitHub Releases, verified download, in-place swap.
- `packaging`: self-install, macOS `.app`, Windows `.exe`, release build.

### Modified Capabilities
(none)

## Impact

- New repository, no existing code.
- Writes only to `claude_desktop_config.json` (one key per change, backup first) and the tool's own
  install folder.
- Dependency: `@modelcontextprotocol/sdk`. Build tool: Bun (`bun build --compile`).
