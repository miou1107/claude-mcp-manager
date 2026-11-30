## Why

People with several Claude accounts on one computer (an account switcher keeps one data folder per
account) see folder names such as `Claude_Profile2` in the profile picker and cannot tell which
account they are about to change.

## What Changes

- The profile picker shows the email the profile is signed in with, read locally from Claude's own
  Local Storage in that folder. Profiles without sign-in data keep showing the folder name.
- No plan is shown: Claude keeps no reliable local record of the plan of the organization currently
  selected (the stored traits describe the account's personal organization), so a plan label would
  be wrong for Team members. Decided with the owner on 2026-11-30.

## Capabilities

### New Capabilities
(none)

### Modified Capabilities
- `manager-page`: the profile picker labels profiles by sign-in email.

## Impact

- New `src/leveldb.js` (read-only LevelDB reader: .log and snappy-compressed .ldb) and `src/account.js`.
- `/api/state` returns `account: { email } | null` per profile. Nothing is sent off the computer.
