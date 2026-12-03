## ADDED Requirements

### Requirement: Screenshots stored with the report

The relay SHALL accept up to 3 screenshots per report, store each in the private reports repository,
and link them in a "Screenshots" section of the issue. Storing a screenshot SHALL never stop the
issue from being opened.

#### Scenario: Report with screenshots
- **WHEN** a report arrives with two valid PNG screenshots
- **THEN** both are stored under `screenshots/<date>/` and the issue shows both images

#### Scenario: Storing fails
- **WHEN** GitHub refuses to store a screenshot
- **THEN** the issue is still opened and its "Screenshots" section says why the image is missing

#### Scenario: Not an image
- **WHEN** a screenshot's bytes are not PNG, JPEG, GIF or WebP, or there are more than 3
- **THEN** the relay answers 400 and opens no issue
