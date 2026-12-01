## 1. Local files for marked parameters

- [x] 1.1 `localfile.rs`: scan `tools/list`, resolve paths, refuse hidden, non-document and oversized files, encode; unit tests
- [x] 1.2 Bridge records marked parameters from `tools/list` and fills them on `tools/call`
- [x] 1.3 End-to-end test against the built binary with a fake server that marks a parameter
- [x] 1.4 README, FILELIST, CHANGELOG
- [x] 1.5 Review fixes: real location after following links, no network paths, 50 MB cap, tools/list pages, two parameters on one name
- [x] 1.6 Read files from any folder the user names (Google Drive, Dropbox, own folders); keep the dot-folder, type, size and network-path limits
