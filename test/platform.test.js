import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { claudeProfiles, installDir, installedExecutable } from "../src/platform.js";

function tree(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-plat-"));
  for (const f of files) {
    const p = path.join(root, f);
    if (f.endsWith("/")) fs.mkdirSync(p, { recursive: true });
    else {
      fs.mkdirSync(path.dirname(p), { recursive: true });
      fs.writeFileSync(p, "{}");
    }
  }
  return root;
}

test("macOS lists Claude and every Claude_* folder Claude has run in", () => {
  const home = tree([
    "Library/Application Support/Claude/claude_desktop_config.json",
    "Library/Application Support/Claude_Profile2/claude_desktop_config.json",
    "Library/Application Support/Claude_Profile2/Local State",
    "Library/Application Support/Claude-3p/claude_desktop_config.json",
    "Library/Application Support/Claude-Other/",
    "Library/Application Support/ClaudeBar/claude_desktop_config.json",
  ]);
  const got = claudeProfiles({ platform: "darwin", home, env: {} });
  assert.deepEqual(got.map((p) => p.name), ["Claude", "Claude_Profile2"]);
  assert.equal(got[0].dir, path.join(home, "Library/Application Support/Claude"));
});

test("macOS offers the Claude folder even before it has a config", () => {
  const home = tree(["Library/Application Support/"]);
  assert.deepEqual(claudeProfiles({ platform: "darwin", home, env: {} }).map((p) => p.name), ["Claude"]);
});

test("Windows skips folders Claude left and lists Claude-Data folders", () => {
  const root = tree([
    "Roaming/Claude/claude_desktop_config.json",
    "Roaming/Claude/.user-data-left.claude_abc",
    "Local/Claude-Data/claude_abc/claude_desktop_config.json",
    "Local/Claude-Data/not-a-data-folder/",
  ]);
  const env = { APPDATA: path.join(root, "Roaming"), LOCALAPPDATA: path.join(root, "Local") };
  const got = claudeProfiles({ platform: "win32", home: root, env });
  assert.deepEqual(got.map((p) => p.name), ["claude_abc"]);
});

test("Windows finds the old Microsoft Store folder", () => {
  const root = tree([
    "Local/Packages/Claude_pub123/LocalCache/Roaming/Claude/claude_desktop_config.json",
  ]);
  const env = { APPDATA: path.join(root, "Roaming"), LOCALAPPDATA: path.join(root, "Local") };
  const got = claudeProfiles({ platform: "win32", home: root, env });
  assert.equal(got.length, 1);
  assert.equal(got[0].dir, path.join(root, "Local/Packages/Claude_pub123/LocalCache/Roaming/Claude"));
});

test("install folder and executable per platform", () => {
  assert.equal(installDir({ platform: "darwin", home: "/Users/demo", env: {} }),
    "/Users/demo/Library/Application Support/claude-mcp-manager");
  assert.equal(installedExecutable({ platform: "darwin", home: "/Users/demo", env: {} }),
    "/Users/demo/Library/Application Support/claude-mcp-manager/Claude MCP Manager.app/Contents/MacOS/claude-mcp-manager");
  assert.equal(installedExecutable({ platform: "win32", home: "C:\\Users\\demo", env: { LOCALAPPDATA: "C:\\Users\\demo\\AppData\\Local" } }),
    path.join("C:\\Users\\demo\\AppData\\Local", "claude-mcp-manager", "claude-mcp-manager.exe"));
});

test("test override points everything at one folder", () => {
  const got = claudeProfiles({ platform: "darwin", home: "/nowhere", env: { CMM_TEST_CONFIG_DIR: "/tmp/fake-claude" } });
  assert.deepEqual(got, [{ name: "fake-claude", dir: "/tmp/fake-claude" }]);
});
