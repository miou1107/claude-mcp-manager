## Why

On 2026-12-03 a Windows user reported the OPS sign-in page opening every two minutes. Fixing that
showed the sign-in had no place on the manager page: the page said "needs sign-in" but clicking it
did nothing, the browser opened whenever Claude happened to start the server, and an expired sign-in
opened the browser without asking. The owner approved a prototype (`docs/prototype/sign-in.html`)
that moves the sign-in to two moments the user chooses: right after installing, and when Claude asks.

The same day the owner asked for servers that take an API Key instead of a sign-in, and approved
`docs/prototype/api-key.html`: the Key is pasted on the page, checked against the server, and kept
in the system's password store, never in Claude's config file.

## What Changes

- Installing a server marked `needsSignIn` from the page opens its sign-in page once.
- The bridge never opens the browser by itself. When the sign-in is missing or the server refuses
  it, Claude sees one tool, `sign_in`, whose description tells Claude to ask the user first; calling
  it opens the sign-in page.
- A sign-in is renewed in the background before it runs out, without the browser.
- The page tags each server that needs a sign-in: "Sign in" (click to sign in), "Signing in",
  "Signed in". Servers without a sign-in get no tag.
- Catalog items may carry `"apiKey": {"in": "bearer" | "header" | "query", "name": "<header or parameter name>", "signup": "https://…"}`.
  Installing one writes `--key=<place>` into the bridge arguments, no Key.
- The page tags such a server "Enter Key" or "Key invalid"; clicking opens a dialog that checks the
  Key against the server and stores it only if the server accepts it. A Key the server cannot even
  read (GitHub answers 400) counts as invalid when the same request without a Key is turned away.
- Keys live in the macOS Keychain or the Windows Credential Manager, one per server address and
  Claude profile, and are removed with the server.
- Without a Key, the bridge offers one tool that tells Claude to send the user to the manager.

## Capabilities

### Modified Capabilities
- `bridge`: no browser without the user's yes; background renewal; Keys from the password store
- `manager-page`: sign-in and Key tags, Key dialog, sign-in on install
