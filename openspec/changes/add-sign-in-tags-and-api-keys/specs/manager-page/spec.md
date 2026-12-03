## ADDED Requirements

### Requirement: Installing a server that needs a sign-in opens its sign-in page once
When the user installs a recommended server marked `needsSignIn`, the page SHALL open its sign-in
page once and show the server as signing in.

#### Scenario: Install OPS
- **WHEN** the user clicks Install next to OPS
- **THEN** the banner says to finish signing in in the browser, and the OPS sign-in page opens once

### Requirement: Sign-in tags
For each server that needs a sign-in, the page SHALL show "Sign in" (a button that opens the
sign-in page), "Signing in" while a sign-in page is open, or "Signed in". Servers without a sign-in
SHALL show no sign-in tag.

#### Scenario: Not signed in
- **WHEN** the self-check finds no saved sign-in for OPS
- **THEN** OPS shows "Sign in", and clicking it opens the sign-in page and shows "Signing in"

### Requirement: Key tags and the Key dialog
For each server installed with a Key place, the page SHALL show "Enter Key" when no Key is stored and
"Key invalid" when the server refuses the stored Key; both open a dialog with the Key field, the
sign-up link from the catalog, Cancel and OK. OK SHALL check the Key against the server first, store
it only if the server accepts it, and otherwise show that the Key is invalid without storing it. A
server whose Key works SHALL show no Key tag.

#### Scenario: Wrong Key
- **WHEN** the user pastes a Key the server refuses and clicks OK
- **THEN** the dialog says the Key is invalid, nothing is stored, and the tag still reads "Enter Key"
