## ADDED Requirements

### Requirement: Discover Claude profiles
The system SHALL list every Claude Desktop data folder that Claude reads: on macOS `Claude` plus every
`Claude[_-]*` folder holding a `claude_desktop_config.json` under `~/Library/Application Support`; on
Windows the `%APPDATA%\Claude*` folders, Microsoft Store `Packages\*Claude*\LocalCache\Roaming\Claude`
folders and `%LOCALAPPDATA%\Claude-Data\*` data folders, skipping any folder that holds a
`.user-data-left.*` marker.

#### Scenario: Several profiles on macOS
- **WHEN** `Claude`, `Claude_Profile2` (with a config) and `Claude-Other` (without a config) exist
- **THEN** the profiles are `Claude` and `Claude_Profile2`

#### Scenario: Windows folder Claude no longer reads
- **WHEN** `%APPDATA%\Claude` holds `.user-data-left.x` and `%LOCALAPPDATA%\Claude-Data\x` holds a config
- **THEN** only the `Claude-Data\x` folder is listed

### Requirement: Classify entries
The system SHALL classify each `mcpServers` entry as `url` when its `command` resolves to the installed
executable and `args[0]` is `bridge`, exposing the URL; otherwise as `local`, exposing only its name.

#### Scenario: Bridge entry
- **WHEN** an entry is `{command: <installed exe>, args: ["bridge", "https://a.example/mcp"]}`
- **THEN** it is listed as `url` with source `https://a.example/mcp`

#### Scenario: Local program entry
- **WHEN** an entry is `{command: "node", args: ["server.js"]}`
- **THEN** it is listed as `local` and its command is not returned

### Requirement: One sign-in per Claude profile
Entries the manager writes SHALL carry the profile id as a third argument,
`["bridge", <url>, "--profile=<id>"]`, where the id is the first 12 hex digits of the SHA-256 of the
profile folder path (its parent folder resolved, so the id is the same before and after Claude creates
the folder). The bridge SHALL key its sign-in storage and callback port on profile id plus
URL. Entries without the argument (written by earlier versions) SHALL keep the storage keyed on the
URL alone.

#### Scenario: Two profiles add the same server
- **WHEN** a work profile and a personal profile both install `https://ops.example/mcp`
- **THEN** each signs in on its own and keeps using its own sign-in afterwards

#### Scenario: Entry from an earlier version
- **WHEN** an entry has only `["bridge", <url>]`
- **THEN** it is still listed as `url` and keeps the sign-in it already had

### Requirement: Safe writes
Every add, edit or delete SHALL back up the config file with a timestamp first, change only the one
entry under `mcpServers`, keep every other key and the original indentation, and refuse to write when
the file is not valid JSON.

#### Scenario: Preferences survive
- **WHEN** an entry is added to a file that holds `preferences`
- **THEN** `preferences` is unchanged and a backup file exists

#### Scenario: Invalid JSON
- **WHEN** the config file is not valid JSON
- **THEN** the change is refused and the file is unchanged

#### Scenario: Applied twice
- **WHEN** the same add is applied twice
- **THEN** the second one is refused as a duplicate name and the file equals the result of the first

### Requirement: Validate input
The system SHALL accept only URLs starting with `https://` with a host, reject a name that already
exists in the profile, and derive an empty name from the first label of the URL host (skipping a leading `www`, `mcp` or `api` label),
adding `-2`, `-3` to avoid duplicates. Editing applies to `url` entries only.

#### Scenario: Empty name
- **WHEN** the name is empty, the URL is `https://www.demo.example/mcp` and `demo` exists
- **THEN** the entry is saved as `demo-2`

#### Scenario: Plain http
- **WHEN** the URL is `http://demo.example/mcp`
- **THEN** the change is refused with the URL error

### Requirement: List extensions read-only
The system SHALL list installed desktop extensions by `manifest.display_name` from
`extensions-installations.json`, falling back to folder names under `Claude Extensions/`, and SHALL
offer no way to change them.

#### Scenario: Registry present
- **WHEN** `extensions-installations.json` lists two extensions
- **THEN** their display names are returned in file order
