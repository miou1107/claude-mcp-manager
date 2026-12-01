## ADDED Requirements

### Requirement: The bridge sends local files for marked parameters
When a tool's input schema marks a string parameter with `"x-local-file": true`, the bridge SHALL,
on each call of that tool, read the file the argument names and send
`{name, mime_type, size, content_base64}` instead. A parameter named `<x>_path` SHALL be sent as `<x>`,
and the path SHALL NOT be sent to the server. The bridge SHALL read only document and image files,
nothing inside a hidden folder, and no file larger than `x-max-bytes` (default 20 MB). When it cannot
send the file it SHALL answer Claude with a tool error and SHALL NOT call the server.

#### Scenario: Bare file name
- **WHEN** Claude calls `check_file` with `file_path: "quote.xlsx"` and `~/Downloads/quote.xlsx` exists
- **THEN** the server receives `file` with name `quote.xlsx` and the file's bytes, and no `file_path`

#### Scenario: Missing file
- **WHEN** the named file does not exist in any of the looked-up places
- **THEN** Claude receives a tool error starting `File not found` and the server receives nothing

#### Scenario: Refused file
- **WHEN** the file is in a hidden folder, is not a document or image, or is over the limit
- **THEN** Claude receives a tool error saying why and the server receives nothing

#### Scenario: Unmarked tool
- **WHEN** Claude calls a tool with no marked parameters
- **THEN** the call is forwarded unchanged
