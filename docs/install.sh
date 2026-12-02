#!/bin/bash
# One-line installer for macOS (Apple Silicon):
#   curl -fsSL https://miou1107.github.io/claude-mcp-manager/install.sh | bash
#
# It downloads the latest release, checks it against the release's SHA256SUMS, puts
# "Claude MCP Manager.app" in ~/Applications and opens it once (the app then copies itself to its
# fixed folder and opens the manager page). A file downloaded by curl is not marked as coming from
# the internet, so macOS opens it without the "cannot verify the developer" prompt.
#
# Test-only environment variables:
#   CMM_INSTALL_BASE  release download base (default: GitHub latest release)
#   CMM_INSTALL_DEST  folder that receives the .app (default: ~/Applications)
#   CMM_INSTALL_NO_OPEN=1  do not open the app at the end
set -euo pipefail

APP="Claude MCP Manager"
ASSET="claude-mcp-manager-mac-arm64.zip"
BASE="${CMM_INSTALL_BASE:-https://github.com/miou1107/claude-mcp-manager/releases/latest/download}"
DEST="${CMM_INSTALL_DEST:-$HOME/Applications}"

fail() { echo "Claude MCP Manager: $*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || fail "this installer is for macOS. On Windows, use install.ps1."
[ "$(uname -m)" = "arm64" ] || fail "only Apple Silicon Macs are supported for now."

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Downloading $APP..."
curl -fsSL -o "$TMP/$ASSET" "$BASE/$ASSET" || fail "download failed. Check the network and try again."
curl -fsSL -o "$TMP/SHA256SUMS" "$BASE/SHA256SUMS" || fail "could not download SHA256SUMS."

want="$(awk -v f="$ASSET" '$2 == f { print $1 }' "$TMP/SHA256SUMS")"
have="$(shasum -a 256 "$TMP/$ASSET" | awk '{ print $1 }')"
[ -n "$want" ] && [ "$want" = "$have" ] || fail "the download does not match SHA256SUMS; nothing was installed."

mkdir -p "$TMP/unzip" "$DEST"
ditto -x -k "$TMP/$ASSET" "$TMP/unzip"
[ -d "$TMP/unzip/$APP.app" ] || fail "the download has no $APP.app."
rm -rf "$DEST/$APP.app"
ditto "$TMP/unzip/$APP.app" "$DEST/$APP.app"

echo "Installed to $DEST/$APP.app"
if [ "${CMM_INSTALL_NO_OPEN:-}" != "1" ]; then
  open "$DEST/$APP.app"
  echo "Opening $APP. The manager page will open in your browser."

  echo ""
  echo "All done. You can close this window."
  echo "To add MCP servers or change settings later, open $APP from your Applications folder or Launchpad."
fi
