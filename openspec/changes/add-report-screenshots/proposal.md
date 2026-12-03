## Why

On 2026-12-03 the owner set the rule for problem reports: written in English, with enough detail
and logs to debug, assigned to him. The same day he asked for the screen as well, because a report
such as "OPS shows a problem after installing" says little without the page the user was looking at.
He approved `docs/prototype/report-screenshot.html`.

## What Changes

- The "Report a problem" dialog takes up to 3 screenshots: paste, drag, or choose an image file.
  Each one shows as a thumbnail that can be removed. Anything that is not an image is refused.
- The page shrinks each screenshot so its longer side is at most 1920 px before sending.
- The manager accepts report bodies up to 18 MB, checks each screenshot (PNG, JPEG, GIF or WebP,
  at most 4 MB) and adds them after the report is redacted.
- The relay stores each screenshot in the private reports repository under `screenshots/` and links
  them in a "Screenshots" section of the issue. If storing fails, the issue is still opened and says
  why the screenshots are missing.
- The relay token needs "Contents: read and write" on the reports repository.

## Impact

- `src/ui/index.html`, `rust/server.rs`, `rust/report.rs`, `relay/server.mjs`
- Older managers keep working with the new relay: a report without screenshots is unchanged.
