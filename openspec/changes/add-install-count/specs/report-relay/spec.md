## ADDED Requirements

### Requirement: Anonymous install count

The relay SHALL accept `POST /ping` with `{ id, version, os }`, where `id` is 32 lowercase hex
characters, and record the hashed ID with its first and last day seen, version and OS. It SHALL NOT
store the sender's IP address. It SHALL limit pings per address per hour and the number of distinct
IDs it keeps.

#### Scenario: First ping from a computer
- **WHEN** a ping arrives with an ID the relay has not seen
- **THEN** the relay answers 200 and the computer is counted once in "ever" and in "last 7 days"

#### Scenario: Same computer the next day
- **WHEN** the same ID pings again on a later day with a newer version
- **THEN** it is still counted once, and its last day and version are updated

#### Scenario: Bad ping
- **WHEN** the ID is not 32 hex characters or the body is not JSON
- **THEN** the relay answers 400 and records nothing

### Requirement: Count page for the maintainer

The relay SHALL serve `GET /stats?key=…` only when `STATS_KEY` is set and the key matches, showing
the number of computers ever counted, the number seen in the last 7 days, and both by OS and version.

#### Scenario: Wrong key
- **WHEN** the key is missing or wrong, or `STATS_KEY` is not set
- **THEN** the relay answers 404
