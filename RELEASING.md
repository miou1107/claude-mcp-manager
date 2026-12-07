# Releasing (maintainer handoff)

How to finish and publish a release. The build runs in GitHub Actions; the final signing and
publishing happen on **the machine that holds the release private key** (your Mac).

## Where things stand for v0.1.2

- The `Release` workflow has already built the binaries and opened a **draft** GitHub Release
  `v0.1.2` with three files: `claude-mcp-manager-mac-arm64.zip`, `claude-mcp-manager-win-x64.exe`,
  and `SHA256SUMS`.
- A draft is invisible to users and to the auto-updater, so nothing has been released yet.
- The only remaining step is: sign `SHA256SUMS` with the release key and publish the draft.

## Do this on the Mac (where the signing key lives)

```sh
cd <your clone of claude-mcp-manager>
git pull
node scripts/sign-release.mjs v0.1.2
```

`sign-release.mjs` downloads the draft's `SHA256SUMS`, signs it with the private key, uploads
`SHA256SUMS.sig`, and flips the draft to a published release. After it prints
`Signed and published v0.1.2.`, users on older versions will auto-update, and the homepage download
buttons serve the new build (the links point at the latest release).

### Requirements on the Mac

- **Node.js** and the **GitHub CLI** `gh`, logged in: check with `gh auth status`.
- The **release private key** at `~/.config/claude-mcp-manager/release-signing-key.pem`
  (or set `CMM_RELEASE_KEY=/path/to/key.pem`). This must be the **same key** used for v0.1.0 / v0.1.1,
  because its public half is compiled into every build and the auto-updater only trusts that key.
- The repository secret **`CMM_CATALOG_URL`** (address of the recommended-servers list). The release
  workflow passes it to `cargo build`; without it the build works but the page shows no
  recommendations. Check it with `gh secret list --repo miou1107/claude-mcp-manager`.
- The repository secret **`CMM_ALT_PORT_HOSTS`** (comma-separated servers that answer on port 8443 as on
  443). Without it the build works but no server is moved to 8443 when a network blocks 443.

### Check it worked

```sh
gh release view v0.1.2 --repo miou1107/claude-mcp-manager
```

It should show the release is no longer a draft and lists four files (the three above plus
`SHA256SUMS.sig`).

## If you can't find the old signing key

Without the original key, existing users cannot auto-update to this release (their app only trusts
the old key). Options:

1. **Find it**: `find ~ -name 'release-signing-key.pem' 2>/dev/null` on the Mac, and check any
   backup of `~/.config/claude-mcp-manager/`.
2. **Make a new key** (`node scripts/release-keygen.mjs`), which rewrites `src/release-key.js` with
   the new public key. Then this and future releases are signed with the new key — but current users
   must download v0.1.2 by hand once (their old app won't trust the new key); auto-update works again
   from v0.1.2 onward. If you go this route, tell me and I'll rebuild so the published binaries carry
   the new public key.

## Cutting future releases

1. Bump `version` in `Cargo.toml`, add a dated section to `CHANGELOG.md`, commit to `main`.
2. Push a tag `vX.Y.Z` (or run the `Release` workflow manually from the Actions tab). If a macOS
   runner is unavailable the macOS job cancels and the draft is not created — just re-run the
   workflow's failed jobs until macOS gets a runner.
3. Run `node scripts/sign-release.mjs vX.Y.Z` on the key machine.
