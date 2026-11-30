## ADDED Requirements

### Requirement: Local page
Launching without arguments SHALL start an HTTP server on 127.0.0.1, open the default browser on the
page, and serve the approved UI with English text, switching to the approved Traditional Chinese text
when the browser language starts with `zh`.

#### Scenario: Chinese browser
- **WHEN** `navigator.language` is `zh-TW`
- **THEN** the page title reads `MCP 管理`

#### Scenario: Other language
- **WHEN** `navigator.language` is `ja-JP`
- **THEN** the page title reads `MCP Manager`

### Requirement: Protected API
Every `/api/*` request SHALL carry the session token and a `Host` header of `127.0.0.1:<port>` or
`localhost:<port>`; other requests SHALL get 403.

#### Scenario: Missing token
- **WHEN** a request to `/api/profiles` has no token
- **THEN** the response is 403 and nothing changes

#### Scenario: DNS rebinding
- **WHEN** a request carries a valid token but `Host: evil.example:<port>`
- **THEN** the response is 403

### Requirement: Single instance
A second launch SHALL reuse a running manager by opening the browser on it and exiting.

#### Scenario: Already running
- **WHEN** the manager is running and the program is launched again
- **THEN** the browser opens the existing page and the second process exits

### Requirement: Exit when the page is closed
The server SHALL exit 3 minutes after the last page heartbeat, or 3 minutes after start when no page
ever connected.

#### Scenario: Page closed
- **WHEN** no heartbeat arrives for 3 minutes
- **THEN** the process exits

### Requirement: Restart Claude with confirmation
Restarting Claude SHALL only happen after the user confirms in an in-page dialog, then quit Claude
Desktop (Windows: only processes of the desktop app, never the Claude Code CLI) and reopen it.

#### Scenario: Confirmed restart
- **WHEN** the user confirms the restart dialog
- **THEN** Claude quits and reopens and the banner shows the restarted message
