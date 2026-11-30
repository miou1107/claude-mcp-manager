## ADDED Requirements

### Requirement: Forward messages
`bridge <url>` SHALL run a stdio MCP server that forwards every JSON-RPC message unchanged to the remote
server and every reply back, so the remote server's tools appear in Claude.

#### Scenario: Tools listed
- **WHEN** Claude sends `initialize` then `tools/list` to the bridge for a public MCP server
- **THEN** the reply lists the remote server's tools

### Requirement: Transport fallback
The bridge SHALL try Streamable HTTP first and fall back to SSE when the server rejects it.

#### Scenario: SSE-only server
- **WHEN** the remote server answers Streamable HTTP with 404 or 405
- **THEN** the bridge connects over SSE and forwarding works

### Requirement: OAuth
When the remote server answers 401 with OAuth metadata, the bridge SHALL register a client, open the
browser for authorization, receive the code on a 127.0.0.1 callback, store tokens in the install folder
with mode 600 and reuse and refresh them on later starts.

#### Scenario: First authorization
- **WHEN** the server requires OAuth and no tokens are stored
- **THEN** the browser opens, the callback completes the flow and forwarding works

#### Scenario: Stored tokens
- **WHEN** valid tokens are stored for the URL
- **THEN** the bridge connects without opening the browser

### Requirement: Clean stdout
The bridge SHALL write nothing but JSON-RPC to stdout; logs go to stderr.

#### Scenario: Logging
- **WHEN** the bridge logs a connection error
- **THEN** stdout carries no log text
