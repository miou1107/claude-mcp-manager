// Publishes a release: node scripts/release.mjs
// Builds dist/, signs SHA256SUMS with the release key (kept outside the repo), runs the privacy
// scan, tags v<package version> and uploads the files to GitHub Releases. Installed copies pick the
// release up on their next check (manager start, or the first Claude start of the day).
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import { spawnSync, execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const dist = path.join(root, "dist");
const version = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")).version;
const tag = `v${version}`;
const keyFile = process.env.CMM_RELEASE_KEY || path.join(os.homedir(), ".config", "claude-mcp-manager", "release-signing-key.pem");

function run(cmd, args) {
  const r = spawnSync(cmd, args, { stdio: "inherit", cwd: root });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} failed`);
}

if (execFileSync("git", ["status", "--porcelain"], { cwd: root, encoding: "utf8" }).trim()) {
  throw new Error("Working tree is not clean; commit first.");
}
if (!fs.existsSync(keyFile)) throw new Error(`Release signing key not found at ${keyFile}`);

run("npm", ["test"]);
run("node", ["scripts/privacy-scan.mjs"]);
run("node", ["scripts/build.mjs"]);

const sums = fs.readFileSync(path.join(dist, "SHA256SUMS"));
const key = crypto.createPrivateKey(fs.readFileSync(keyFile));
fs.writeFileSync(path.join(dist, "SHA256SUMS.sig"), crypto.sign(null, sums, key).toString("base64") + "\n");

run("git", ["tag", "-a", tag, "-m", tag]);
run("git", ["push", "origin", tag]);
// Release notes: this version's section of CHANGELOG.md.
const changelog = fs.readFileSync(path.join(root, "CHANGELOG.md"), "utf8");
const section = changelog.split(/^## /m).find((s) => s.startsWith(`[${version}]`)) || "";
const notes = section.split("\n").slice(1).join("\n").trim() || tag;
run("gh", ["release", "create", tag, "--title", tag, "--notes", notes,
  path.join(dist, "claude-mcp-manager-mac-arm64.zip"),
  path.join(dist, "claude-mcp-manager-win-x64.exe"),
  path.join(dist, "SHA256SUMS"),
  path.join(dist, "SHA256SUMS.sig")]);
