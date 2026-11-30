// Signs a draft release's SHA256SUMS with the local release private key and publishes the release.
// Run this on the machine that holds the signing key (the key never goes to GitHub).
//
//   node scripts/sign-release.mjs v0.1.2
//
// Requires: the GitHub CLI `gh` (logged in) and the private key at
// ~/.config/claude-mcp-manager/release-signing-key.pem (or $CMM_RELEASE_KEY).
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";

const REPO = "miou1107/claude-mcp-manager";
const tag = process.argv[2];
if (!tag) {
  process.stderr.write("usage: node scripts/sign-release.mjs <tag>   e.g. v0.1.2\n");
  process.exit(1);
}
const keyFile =
  process.env.CMM_RELEASE_KEY ||
  path.join(os.homedir(), ".config", "claude-mcp-manager", "release-signing-key.pem");
if (!fs.existsSync(keyFile)) {
  process.stderr.write(
    `Signing key not found at ${keyFile}\n` +
      "Run this on the machine that holds the key, or set CMM_RELEASE_KEY to its path.\n",
  );
  process.exit(1);
}

const gh = (...args) => execFileSync("gh", args, { stdio: ["ignore", "pipe", "inherit"] });
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-sign-"));

// Download the exact SHA256SUMS that is attached to the draft release, then sign those bytes.
gh("release", "download", tag, "--repo", REPO, "--pattern", "SHA256SUMS", "--dir", tmp, "--clobber");
const sums = fs.readFileSync(path.join(tmp, "SHA256SUMS"));
const key = crypto.createPrivateKey(fs.readFileSync(keyFile));
const sig = crypto.sign(null, sums, key).toString("base64") + "\n";
const sigFile = path.join(tmp, "SHA256SUMS.sig");
fs.writeFileSync(sigFile, sig);

gh("release", "upload", tag, sigFile, "--repo", REPO, "--clobber");
gh("release", "edit", tag, "--draft=false", "--repo", REPO);
fs.rmSync(tmp, { recursive: true, force: true });
process.stdout.write(`Signed and published ${tag}.\n`);
