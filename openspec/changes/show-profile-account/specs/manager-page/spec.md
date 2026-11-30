## ADDED Requirements

### Requirement: Profiles are labelled by sign-in email
The profile picker SHALL show, for each profile, the email found in that folder's claude.ai Local
Storage (`ajs_user_traits`, newest write wins), and the folder name when no email is found. Storage
of other sites in the same folder SHALL be ignored, and the email SHALL NOT leave the computer.

#### Scenario: Signed-in profile
- **WHEN** the `Claude_Profile2` folder holds sign-in data for `alex@example.com`
- **THEN** the picker option reads `alex@example.com`

#### Scenario: Profile without sign-in data
- **WHEN** the `Claude-3p` folder has no claude.ai sign-in data
- **THEN** the picker option reads `Claude-3p`
