## Why

On 2026-12-06 the owner asked how many people have installed the manager. GitHub only counts
downloads, and those include every automatic update and the maintainer's own release tests, so the
real number of computers is unknown. He approved an anonymous count: each computer is counted once,
nothing in it identifies a person.

## What Changes

- The first time the manager opens on a computer it creates a random install ID (32 hex characters)
  in its own folder. The ID is not derived from the account, email, computer name or hardware.
- Once a day, the first time the manager opens, it sends `{ id, version, os }` to the relay that
  already receives problem reports (the report address with `/report` replaced by `/ping`). The day
  is only marked as sent after the relay answers 200, so a failed send is tried again next time.
- Nothing is sent when the build has no report address, when `CMM_NO_COUNT` is set, or when a file
  named `no-count` exists in the manager's folder.
- The relay stores, per install ID (hashed), the first and last day seen, version and OS. It does not
  store IP addresses. A page at `/stats?key=STATS_KEY` shows the maintainer: computers ever counted,
  computers seen in the last 7 days, and both split by OS and by version. Without `STATS_KEY` the page
  does not exist.
- README (English and Chinese) and the home pages say the manager sends this count and how to turn
  it off.

## Impact

- `rust/count.rs` (new), `rust/manager.rs`, `rust/main.rs`
- `relay/server.mjs`, `test/relay.test.js`, Rust unit tests
- `README.md`, `docs/index.html`, `docs/zh-tw/index.html`, CHANGELOG, FILELIST
- Older managers keep working: they never call `/ping`, and the relay's `/report` is unchanged.
- The count starts with the release that carries it; computers on older versions are counted after
  they update and open the manager.
