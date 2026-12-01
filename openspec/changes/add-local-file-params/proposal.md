## Why

On 2026-12-01 the owner decided that a company tool turned into a remote MCP server must still be
able to check a file on the user's computer (an Excel quote in Downloads). A remote server cannot
read local files. The options were an upload link the user opens in a browser, or keeping a separate
local installer. The owner asked whether Claude could read the file without either, and chose to have
the bridge read it, since the bridge already runs on the user's computer for every entry this tool
installs.

## What Changes

- A remote tool marks a string parameter in its input schema with `"x-local-file": true` (and an
  optional `"x-max-bytes"`).
- The bridge learns the marked parameters from the server's `tools/list` responses. When Claude calls
  such a tool, the bridge resolves the path, reads the file and sends
  `{name, mime_type, size, content_base64}` in its place. A parameter named `<x>_path` is sent as
  `<x>`; the path is never sent.
- A bare file name is looked up in Downloads, Desktop and Documents.
- Only document and image types are read, nothing inside a hidden folder, and at most 20 MB unless
  the tool sets `x-max-bytes`. Refusals are answered to Claude as a tool error and nothing is sent.

## Capabilities

### Modified Capabilities
- `bridge`: fills marked tool parameters with local file contents.

## Impact

- `rust/localfile.rs` (new): schema scan, path resolution, checks, encoding; unit tests.
- `rust/bridge.rs`: records marked parameters from `tools/list`, fills them on `tools/call`.
- `rust/platform.rs`: `home()` is public.
- `test/bridge.test.js`, `test/fixtures/fake-servers.js`: end-to-end test against the built binary.
