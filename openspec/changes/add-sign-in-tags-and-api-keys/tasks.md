## 1. Sign-in on the user's terms

- [x] 1.1 `oauth.rs`: `authorize` (browser) and `renew` (no browser), expiry stamp, `due`
- [x] 1.2 Bridge: no browser by itself; `sign_in` tool that asks first; background renewal; tests
- [x] 1.3 Page: sign-in on install, "Sign in" / "Signing in" / "Signed in" tags; `/api/signin`

## 2. API Keys

- [x] 2.1 `apikey.rs`: Key place parsing, Keychain and Credential Manager store, tests
- [x] 2.2 Catalog `apiKey`, `--key=` in bridge arguments, Key removed with the server
- [x] 2.3 Bridge sends the Key; tool that sends the user to the manager when it is missing or refused
- [x] 2.4 Page: "Enter Key" / "Key invalid" tags, Key dialog, `/api/key` checks before storing
- [x] 2.5 A Key the server cannot read (HTTP 400) counts as invalid when the request without a Key is refused

## 3. Wrap-up

- [x] 3.1 End-to-end run on macOS with a test catalog; `cargo check` for Windows
- [x] 3.2 README, FILELIST, CHANGELOG
