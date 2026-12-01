import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";

// Runs against the compiled program only: CMM_BRIDGE_BIN=<path to claude-mcp-manager>.
const BIN = process.env.CMM_BRIDGE_BIN;
const skip = !BIN ? "set CMM_BRIDGE_BIN to the compiled program" : process.platform === "win32" ? "stubs are scripts" : false;

function installedPath(dir) {
  return process.platform === "darwin"
    ? path.join(dir, "Claude MCP Manager.app", "Contents", "MacOS", "claude-mcp-manager")
    : path.join(dir, "claude-mcp-manager");
}

// Puts a fake "installed copy" in a fresh install folder, recorded as the given version.
function setup(version, stubBody) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-handoff-"));
  const stub = installedPath(dir);
  fs.mkdirSync(path.dirname(stub), { recursive: true });
  fs.writeFileSync(stub, stubBody(dir));
  fs.chmodSync(stub, 0o755);
  fs.writeFileSync(path.join(dir, "installed-version.json"), JSON.stringify({ version }));
  return dir;
}

// An installed copy that opens a page: answers /api/ping and records itself in manager-session.json.
const pageStub = (dir) => `#!/usr/bin/env node
const fs = require("fs"), http = require("http"), path = require("path");
const dir = ${JSON.stringify(dir)};
fs.writeFileSync(path.join(dir, "installed-copy-started"), JSON.stringify({ noBrowser: process.env.CMM_NO_BROWSER, handedOff: process.env.CMM_HANDED_OFF }));
const server = http.createServer((req, res) => { res.setHeader("content-type", "application/json"); res.end(JSON.stringify({ app: "claude-mcp-manager" })); });
server.listen(0, "127.0.0.1", () => {
  fs.writeFileSync(path.join(dir, "manager-session.json"), JSON.stringify({ port: server.address().port, token: "t", pid: process.pid }));
});
setTimeout(() => process.exit(0), 15000);
`;

function runManager(dir, { timeoutMs = 15000, env = {} } = {}) {
  return new Promise((resolve) => {
    const child = spawn(BIN, [], {
      env: { ...process.env, CMM_TEST_INSTALL_DIR: dir, CMM_NO_BROWSER: "1", CMM_NO_UPDATE: "1", ...env },
      stdio: ["ignore", "ignore", "pipe"],
    });
    let stderr = "";
    child.stderr.on("data", (d) => (stderr += d));
    const timer = setTimeout(() => {
      child.kill();
      resolve({ exited: false, stderr });
    }, timeoutMs);
    child.on("exit", (code) => {
      clearTimeout(timer);
      resolve({ exited: true, code, stderr });
    });
  });
}

function session(dir) {
  try {
    return JSON.parse(fs.readFileSync(path.join(dir, "manager-session.json"), "utf8"));
  } catch {
    return null;
  }
}

test("opening an older copy hands over to the newer installed copy", { skip }, async (t) => {
  const dir = setup("99.0.0", pageStub);
  t.after(() => {
    const s = session(dir);
    if (s) try { process.kill(s.pid); } catch {}
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const r = await runManager(dir);
  assert.equal(r.exited, true, `older copy kept serving its own page:\n${r.stderr}`);
  assert.equal(r.code, 0);
  const started = JSON.parse(fs.readFileSync(path.join(dir, "installed-copy-started"), "utf8"));
  assert.equal(started.noBrowser, "1", "installed copy did not get the same environment");
  assert.equal(started.handedOff, "1", "installed copy was not told it was handed over to");
  assert.equal(session(dir).token, "t", "the page should be the installed copy's, not the older copy's");
});

test("an installed copy that stops at once leaves the older copy to open its own page", { skip }, async (t) => {
  const dir = setup("99.0.0", () => "#!/bin/sh\nexit 1\n");
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const r = await runManager(dir, { timeoutMs: 5000 });
  assert.equal(r.exited, false, `older copy gave up without a page:\n${r.stderr}`);
  assert.match(r.stderr, /stopped/);
  assert.ok(session(dir)?.token && session(dir).token !== "t", "older copy should serve its own page");
});

test("a copy that was handed over to never hands over again", { skip }, async (t) => {
  const dir = setup("99.0.0", pageStub);
  t.after(() => {
    const s = session(dir);
    if (s && s.token === "t") try { process.kill(s.pid); } catch {}
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const r = await runManager(dir, { timeoutMs: 4000, env: { CMM_HANDED_OFF: "1" } });
  assert.equal(r.exited, false, `copy handed over again:\n${r.stderr}`);
  assert.ok(!fs.existsSync(path.join(dir, "installed-copy-started")), "installed copy must not be started again");
});

test("an older installed copy does not take over from a newer download", { skip }, async (t) => {
  const dir = setup("0.0.1", pageStub);
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const r = await runManager(dir, { timeoutMs: 4000 });
  assert.equal(r.exited, false, `download stopped instead of serving its page:\n${r.stderr}`);
  assert.ok(!fs.existsSync(path.join(dir, "installed-copy-started")), "older installed copy must not be started");
});
