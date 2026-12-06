## ADDED Requirements

### Requirement: Daily anonymous count

The manager SHALL, at most once per day, send its random install ID, version and OS to the relay's
`/ping`, and SHALL send nothing when there is no report address, `CMM_NO_COUNT` is set, or a
`no-count` file exists in its folder.

#### Scenario: First open of the day
- **WHEN** the manager opens and has not been counted today
- **THEN** it sends one ping in the background and, after a 200 answer, marks today as sent

#### Scenario: Turned off
- **WHEN** a file named `no-count` exists in the manager's folder
- **THEN** the manager sends nothing and creates no install ID
