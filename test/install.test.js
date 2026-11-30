import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { selfInstall, isCompiled } from "../src/install.js";

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), "cmm-inst-"));

test("running under node is not treated as the compiled program", () => {
  assert.equal(isCompiled("/usr/local/bin/node"), false);
  assert.equal(isCompiled("C:\\x\\claude-mcp-manager.exe"), true);
});

test("Windows-style install copies the exe into the install folder", () => {
  const dl = tmp();
  const exe = path.join(dl, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "V1");
  const inst = tmp();
  const ctx = { platform: "win32", home: dl, env: { CMM_TEST_INSTALL_DIR: inst } };
  const r = selfInstall({ version: "0.1.0", execPath: exe, ctx });
  assert.equal(fs.readFileSync(path.join(inst, "claude-mcp-manager.exe"), "utf8"), "V1");
  assert.ok(r.installed);
  // running it twice gives the same result
  selfInstall({ version: "0.1.0", execPath: exe, ctx });
  assert.equal(fs.readFileSync(path.join(inst, "claude-mcp-manager.exe"), "utf8"), "V1");
});

test("an older download never replaces a newer installed version", () => {
  const dl = tmp();
  const exe = path.join(dl, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "OLD-DOWNLOAD");
  const inst = tmp();
  fs.writeFileSync(path.join(inst, "claude-mcp-manager.exe"), "NEWER");
  fs.writeFileSync(path.join(inst, "installed-version.json"), JSON.stringify({ version: "0.5.0" }));
  const ctx = { platform: "win32", home: dl, env: { CMM_TEST_INSTALL_DIR: inst } };
  const r = selfInstall({ version: "0.1.0", execPath: exe, ctx });
  assert.equal(r.keptNewer, "0.5.0");
  assert.equal(fs.readFileSync(path.join(inst, "claude-mcp-manager.exe"), "utf8"), "NEWER");
});

test("macOS install copies the whole .app bundle", { skip: process.platform !== "darwin" }, () => {
  const dl = tmp();
  const app = path.join(dl, "Claude MCP Manager.app");
  fs.mkdirSync(path.join(app, "Contents", "MacOS"), { recursive: true });
  fs.writeFileSync(path.join(app, "Contents", "Info.plist"), "<plist/>");
  const bin = path.join(app, "Contents", "MacOS", "claude-mcp-manager");
  fs.writeFileSync(bin, "BIN");
  const inst = tmp();
  const ctx = { platform: "darwin", home: dl, env: { CMM_TEST_INSTALL_DIR: inst } };
  selfInstall({ version: "0.1.0", execPath: bin, ctx });
  assert.equal(fs.readFileSync(path.join(inst, "Claude MCP Manager.app", "Contents", "MacOS", "claude-mcp-manager"), "utf8"), "BIN");
  assert.ok(fs.existsSync(path.join(inst, "Claude MCP Manager.app", "Contents", "Info.plist")));
});
