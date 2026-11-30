// Blocks a push that would publish personal or company data. The list of terms is computed from
// this machine (user name, home folder, host name, git identity) plus an optional private list kept
// outside the repo (~/.config/claude-mcp-manager/private-terms.txt, one term per line).
// Prints only where a term was found, never the term itself.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";

const git = (...a) => {
  try { return execFileSync("git", a, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim(); } catch { return ""; }
};

const terms = new Set();
const add = (t) => { t = String(t || "").trim(); if (t.length >= 4) terms.add(t.toLowerCase()); };
add(os.userInfo().username);
add(os.homedir());
add(os.hostname().replace(/\.local$/, ""));
// The global identity is the personal one; this repo commits with a GitHub noreply address.
for (const email of [git("config", "--global", "user.email"), git("config", "user.email")]) {
  if (email.endsWith("@users.noreply.github.com")) continue;
  add(email);
  if (email.includes("@")) add(email.split("@")[1]);
}
add(git("config", "--global", "user.name").length >= 4 ? git("config", "--global", "user.name") : "");
const extra = path.join(os.homedir(), ".config", "claude-mcp-manager", "private-terms.txt");
if (fs.existsSync(extra)) for (const line of fs.readFileSync(extra, "utf8").split(/\r?\n/)) if (!line.startsWith("#")) add(line);

const files = git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0").filter(Boolean);
const hits = [];
for (const f of files) {
  let text;
  try { text = fs.readFileSync(f, "utf8"); } catch { continue; }
  if (text.includes("\u0000")) continue; // binary
  const lines = text.toLowerCase().split("\n");
  lines.forEach((line, i) => {
    let n = 0;
    for (const t of terms) { n++; if (line.includes(t)) hits.push(`${f}:${i + 1} (term #${n})`); }
  });
}
// Commit messages that are about to be pushed.
const upstream = git("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}");
const log = git("log", "--format=%H%n%an%n%ae%n%B%n--END--", upstream ? `${upstream}..HEAD` : "HEAD").toLowerCase();
let n = 0;
for (const t of terms) { n++; if (log.includes(t)) hits.push(`commit messages or authors (term #${n})`); }

if (hits.length) {
  process.stderr.write(`Privacy scan: ${hits.length} hit(s), push blocked:\n  ${hits.join("\n  ")}\n`);
  process.exit(1);
}
process.stdout.write(`Privacy scan: ${files.length} files and pending commits clean (${terms.size} terms).\n`);
