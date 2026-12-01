## Why

On 2026-12-01 the owner published v0.1.2 and asked which version his Mac had. It was still 0.1.1:
the app checks for updates at most once a day, and the page showed no version, so there was no way to
see the version or to update now. The owner asked for "a version number and an update button".

## What Changes

- The manager page shows the version under the title (`for Claude Desktop · v0.1.1`).
- When a newer signed release exists, an update button sits next to the version
  (zh `版本更新`, en `Update`; the owner chose `版本更新` for the same button in another app on 2026-10-15).
  Pressing it shows `更新中…` / `Updating…` until the update is installed, then the banner reads
  `已更新至 v0.1.2，重新啟動 Claude 後生效` / `Updated to v0.1.2. Restart Claude to apply.` with the
  existing Restart Claude button. A failed update shows the existing generic error.
- With no newer release, only the version is shown.
- Opening the manager page no longer installs an update silently: the page offers the button instead.
  Bridges started by Claude still update silently once a day, as before.
- Prototype approved by the owner on 2026-12-01 (four states: update available, updating, updated, latest).

## Capabilities

### Modified Capabilities
- `manager-page`: shows the running version and lets the user install a newer release.

## Impact

- `rust/updater.rs`: `latest_tag()`, `current_version()`, `update_available()`.
- `rust/server.rs`: `GET /api/version`, `POST /api/update`; the check and the install run on a worker
  thread so the page stays responsive.
- `rust/manager.rs`: the startup thread only looks up the latest release.
- `src/ui/index.html`: version line, button, strings.
