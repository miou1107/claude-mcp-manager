## ADDED Requirements

### Requirement: Check for a newer release
The system SHALL compare the baked-in version with the latest GitHub Release tag `vX.Y.Z` of the
repository on every manager start, and in bridge mode at most once every 24 hours, without delaying the
MCP connection and swallowing all errors.

#### Scenario: Newer version
- **WHEN** the running version is 0.1.0 and the latest release is v0.2.0
- **THEN** the update is downloaded

#### Scenario: Offline
- **WHEN** GitHub cannot be reached
- **THEN** nothing changes and the bridge keeps forwarding

### Requirement: Verify before replacing
The release's `SHA256SUMS` SHALL carry a valid Ed25519 signature (`SHA256SUMS.sig`) from the compiled-in
release key and a `version X.Y.Z` line equal to the release tag, and the downloaded asset SHALL match its
SHA-256 in that list; otherwise the old version stays.

#### Scenario: Unsigned or foreign-signed list
- **WHEN** `SHA256SUMS.sig` is missing or made with another key
- **THEN** nothing is downloaded or replaced

#### Scenario: Old release re-tagged
- **WHEN** a correctly signed list for 0.1.5 is published under tag v9.9.9
- **THEN** the update is refused

#### Scenario: Checksum mismatch
- **WHEN** the asset's SHA-256 differs from `SHA256SUMS`
- **THEN** the installed program is unchanged and the failure is logged

### Requirement: Swap in place
The install path SHALL never change. Windows renames the running exe to `.old` before moving the new
one in and deletes `.old` on the next start; macOS replaces the whole `.app` folder.

#### Scenario: Windows swap
- **WHEN** an update is applied while the exe runs
- **THEN** the new exe is at the same path and the `.old` file is removed on the next start

### Requirement: One updater at a time
Concurrent processes SHALL use a lock file so only one downloads and swaps.

#### Scenario: Two bridges start together
- **WHEN** two bridge processes check at the same moment
- **THEN** only one of them downloads
