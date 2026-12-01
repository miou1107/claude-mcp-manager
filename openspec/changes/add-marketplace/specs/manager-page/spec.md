## ADDED Requirements

### Requirement: Browse and install listed MCP servers
The manager page SHALL list recommended servers and public services, each with an install control, and
SHALL install a listed server into the selected profile with its listed name and URL.

#### Scenario: Install a listed server
- **WHEN** the user clicks Install next to a listed server that is not installed
- **THEN** an entry with that name and URL is added to the selected profile
- **AND** the banner says it was installed and offers to restart Claude

#### Scenario: Already installed
- **WHEN** an entry in the profile has the same URL as a listed server
- **THEN** the listing shows "Installed" and a Remove button instead of Install

### Requirement: Recommended list comes from outside the repository
The program SHALL fetch the recommended list from the address given at build time, or at run time for
tests, and SHALL show only items with a name and an `https://` URL.

#### Scenario: No address or unreadable list
- **WHEN** the build has no list address, or the list cannot be fetched or parsed
- **THEN** the page shows no Recommended section and no error

#### Scenario: Item without a URL
- **WHEN** a list item has an empty URL
- **THEN** it is not shown

### Requirement: Status of installed servers
The page SHALL run the self-check when it opens and after an install, and SHALL show each installed URL
server as working, needing a sign-in, or having a problem.

#### Scenario: Server asks for sign-in
- **WHEN** a server answers the self-check with HTTP 401
- **THEN** its row shows "Needs sign-in" with the hint to sign in through the browser on first use
