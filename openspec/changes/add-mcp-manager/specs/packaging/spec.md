## ADDED Requirements

### Requirement: Self-install
On manager start the program SHALL copy itself to the install folder (macOS
`~/Library/Application Support/claude-mcp-manager/`, Windows `%LOCALAPPDATA%\claude-mcp-manager\`) when
it is not already running from there, so entries keep working after the downloaded file is deleted.

#### Scenario: Run from Downloads
- **WHEN** the program runs from a downloads folder
- **THEN** the install folder holds a copy and new entries point at that copy

### Requirement: Platform packages
The release SHALL contain a macOS `.app` (zipped) that opens no Terminal window and a single Windows
`.exe` that opens no console window, plus `SHA256SUMS`.

#### Scenario: Release build
- **WHEN** the release script runs
- **THEN** `dist/` holds the zip, the exe and `SHA256SUMS` matching both
