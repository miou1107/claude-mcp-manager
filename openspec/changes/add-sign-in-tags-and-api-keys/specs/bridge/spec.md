## ADDED Requirements

### Requirement: The bridge opens the sign-in page only when the user agrees
The bridge SHALL NOT open the browser on its own. When a server needs a sign-in that the bridge
cannot renew without the browser, the bridge SHALL offer Claude a single local tool, `sign_in`,
whose description tells Claude to ask the user whether to sign in again and to call it only if they
agree. Calling `sign_in` SHALL open the sign-in page, and the server's own tools SHALL appear once
the sign-in finishes.

#### Scenario: Sign-in expired during a chat
- **WHEN** the user asks Claude to use OPS and the OPS sign-in can no longer be renewed
- **THEN** Claude asks whether to sign in again, and the sign-in page opens only after the user says yes

### Requirement: The bridge renews a sign-in before it runs out
When a saved sign-in is close to its end, the bridge SHALL renew it with the renewal token, without
opening the browser.

#### Scenario: Sign-in about to end
- **WHEN** the saved sign-in ends within the renewal margin and the server accepts the renewal token
- **THEN** the bridge keeps working with the renewed sign-in and no page opens

### Requirement: The bridge sends a Key kept in the password store
When its arguments carry `--key=<place>`, the bridge SHALL read the Key for that server address and
profile from the macOS Keychain or the Windows Credential Manager and send it as a bearer token, a
named header or a query parameter. Without a Key it SHALL offer Claude one tool that says the Key is
missing and that the user should enter it in the MCP manager. When the server refuses the Key, the
bridge SHALL say so the same way and read the Key again on the next call.

#### Scenario: No Key yet
- **WHEN** Claude starts a server installed with `--key=bearer` and no Key has been entered
- **THEN** Claude's only tool for it answers that the Key has not been entered and names the MCP manager
