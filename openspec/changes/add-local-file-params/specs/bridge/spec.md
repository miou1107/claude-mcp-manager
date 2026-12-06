## ADDED Requirements

### Requirement: The bridge sends local files for marked parameters
When a tool's input schema marks a string parameter with `"x-local-file": true`, the bridge SHALL,
on each call of that tool, read the file the argument names and send
`{name, mime_type, size, content_base64}` instead. A parameter named `<x>_path` SHALL be sent as `<x>`,
and the path SHALL NOT be sent to the server. A bare file name SHALL be looked up in Downloads, Desktop
and Documents; a full path MAY name any folder. The bridge SHALL read only document and image files
whose real location has no folder whose name starts with a dot, SHALL NOT look up network paths, and SHALL NOT read a file
larger than `x-max-bytes` (default 20 MB, never above 50 MB). When it cannot
send the file it SHALL answer Claude with a tool error and SHALL NOT call the server.

#### Scenario: Bare file name
- **WHEN** Claude calls `check_file` with `file_path: "quote.xlsx"` and `~/Downloads/quote.xlsx` exists
- **THEN** the server receives `file` with name `quote.xlsx` and the file's bytes, and no `file_path`

#### Scenario: File dragged into Claude
- **WHEN** Claude calls `check_file` with `file_path: "/mnt/user-data/uploads/a40db368-quote.xlsx"`,
  no such file exists, and `~/Downloads/quote.xlsx` exists
- **THEN** the server receives `file` with name `quote.xlsx` and the file's bytes

#### Scenario: Missing file
- **WHEN** the named file does not exist in any of the looked-up places
- **THEN** Claude receives a tool error starting `File not found` and the server receives nothing

#### Scenario: Refused file
- **WHEN** the file is in a folder whose name starts with a dot, is not a document or image, or is over the limit
- **THEN** Claude receives a tool error saying why and the server receives nothing

#### Scenario: File in another folder
- **WHEN** the argument is the full path of a document in a Google Drive folder
- **THEN** the server receives that file

#### Scenario: Folder whose name starts with a dot
- **WHEN** the argument names `~/.ssh/key.txt`, or a link in Downloads that points into `~/.ssh`
- **THEN** Claude receives a tool error and the server receives nothing

#### Scenario: Tools listed over several pages
- **WHEN** the marked tool is on the first `tools/list` page and Claude then asks for the next page
- **THEN** calls to the marked tool still have their file read in

#### Scenario: Unmarked tool
- **WHEN** Claude calls a tool with no marked parameters
- **THEN** the call is forwarded unchanged
