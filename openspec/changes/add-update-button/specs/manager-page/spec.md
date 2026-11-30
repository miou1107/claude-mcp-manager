## ADDED Requirements

### Requirement: The page shows the version and offers a newer release
The manager page SHALL show the installed version (the newer of the running program's version and
the version recorded by the last update). When the latest GitHub release is newer and this platform
has a release asset, the page SHALL show an update button. Pressing it SHALL install the release with
the same signature and checksum checks as the automatic update, and SHALL NOT install anything that
fails them. Opening the page SHALL NOT install an update by itself.

#### Scenario: Newer release available
- **WHEN** v0.1.1 is installed and the latest release is v0.1.2
- **THEN** the page shows `v0.1.1` and the `版本更新` / `Update` button

#### Scenario: Update pressed
- **WHEN** the user presses the update button and v0.1.2 installs
- **THEN** the button reads `更新中…` while it runs, then the page shows `v0.1.2`, no button, and the
  banner `已更新至 v0.1.2，重新啟動 Claude 後生效` with the Restart Claude button

#### Scenario: Update fails
- **WHEN** the download or the signature check fails
- **THEN** nothing is replaced, the button comes back, and the banner shows the generic error

#### Scenario: Already latest
- **WHEN** the installed version equals the latest release
- **THEN** the page shows only the version
