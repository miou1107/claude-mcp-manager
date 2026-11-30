import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  readProfile,
  addEntry,
  editEntry,
  deleteEntry,
  nameFromUrl,
  ConfigError,
} from "../src/config.js";

const EXE = "/fake/install/claude-mcp-manager";

function tmpProfile(config) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-config-"));
  if (config !== undefined) {
    const raw = typeof config === "string" ? config : JSON.stringify(config, null, 2) + "\n";
    fs.writeFileSync(path.join(dir, "claude_desktop_config.json"), raw);
  }
  return dir;
}
const file = (dir) => path.join(dir, "claude_desktop_config.json");
const readJson = (dir) => JSON.parse(fs.readFileSync(file(dir), "utf8"));
const backups = (dir) => fs.readdirSync(dir).filter((n) => n.startsWith("claude_desktop_config.backup-"));

const SAMPLE = {
  preferences: { theme: "dark", sidebarMode: "chat" },
  mcpServers: {
    notes: { command: "python", args: ["/home/demo/notes/server.py"] },
    demo: { command: EXE, args: ["bridge", "https://demo.example/mcp"] },
  },
};

test("classifies bridge entries as url and others as local without their command", () => {
  const p = readProfile(tmpProfile(SAMPLE), EXE);
  assert.deepEqual(p.entries, [
    { name: "notes", type: "local" },
    { name: "demo", type: "url", source: "https://demo.example/mcp" },
  ]);
});

test("missing config file reads as an empty profile", () => {
  assert.deepEqual(readProfile(tmpProfile(), EXE).entries, []);
});

test("add writes a bridge entry, keeps preferences and makes a backup", () => {
  const dir = tmpProfile(SAMPLE);
  const r = addEntry(dir, { name: "weather", url: "https://weather.example/mcp" }, EXE);
  assert.equal(r.name, "weather");
  const after = readJson(dir);
  assert.deepEqual(after.preferences, SAMPLE.preferences);
  assert.deepEqual(after.mcpServers.notes, SAMPLE.mcpServers.notes);
  assert.deepEqual(after.mcpServers.weather, { command: EXE, args: ["bridge", "https://weather.example/mcp"] });
  assert.equal(backups(dir).length, 1);
});

test("add creates the config file when there is none", () => {
  const dir = tmpProfile();
  addEntry(dir, { name: "a", url: "https://a.example/mcp" }, EXE);
  assert.deepEqual(readJson(dir), { mcpServers: { a: { command: EXE, args: ["bridge", "https://a.example/mcp"] } } });
});

test("the same add twice is refused the second time and leaves the file as after the first", () => {
  const dir = tmpProfile(SAMPLE);
  addEntry(dir, { name: "weather", url: "https://weather.example/mcp" }, EXE);
  const once = fs.readFileSync(file(dir), "utf8");
  assert.throws(() => addEntry(dir, { name: "weather", url: "https://weather.example/mcp" }, EXE),
    (e) => e instanceof ConfigError && e.code === "duplicate_name");
  assert.equal(fs.readFileSync(file(dir), "utf8"), once);
});

test("invalid JSON is never overwritten", () => {
  const raw = '{ "preferences": { "theme": "dark" }, ';
  const dir = tmpProfile(raw);
  assert.throws(() => addEntry(dir, { name: "a", url: "https://a.example/mcp" }, EXE),
    (e) => e instanceof ConfigError && e.code === "invalid_json");
  assert.equal(fs.readFileSync(file(dir), "utf8"), raw);
  assert.equal(backups(dir).length, 0);
});

test("original indentation is kept", () => {
  const dir = tmpProfile(JSON.stringify(SAMPLE, null, 4) + "\n");
  addEntry(dir, { name: "a", url: "https://a.example/mcp" }, EXE);
  const raw = fs.readFileSync(file(dir), "utf8");
  assert.match(raw, /\n {4}"preferences"/);
  assert.ok(raw.endsWith("}\n"));
});

test("only https URLs with a host are accepted", () => {
  const dir = tmpProfile(SAMPLE);
  for (const url of ["http://a.example/mcp", "https://", "ftp://a.example", "https://nohost", "a.example/mcp"]) {
    assert.throws(() => addEntry(dir, { name: "x", url }, EXE),
      (e) => e instanceof ConfigError && e.code === "invalid_url", url);
  }
});

test("an empty name comes from the URL host and avoids duplicates", () => {
  const dir = tmpProfile(SAMPLE);
  assert.equal(addEntry(dir, { name: "", url: "https://www.demo.example/mcp" }, EXE).name, "demo-2");
  assert.equal(addEntry(dir, { name: "  ", url: "https://demo.example/other" }, EXE).name, "demo-3");
  assert.equal(nameFromUrl("https://www.weather.example/mcp"), "weather");
  assert.equal(nameFromUrl("not a url"), "");
});

test("edit renames in place and changes the URL", () => {
  const dir = tmpProfile(SAMPLE);
  editEntry(dir, "demo", { name: "demo2", url: "https://demo.example/v2" }, EXE);
  const after = readJson(dir);
  assert.deepEqual(Object.keys(after.mcpServers), ["notes", "demo2"]);
  assert.deepEqual(after.mcpServers.demo2.args, ["bridge", "https://demo.example/v2"]);
});

test("edit keeps the name when the name field is empty", () => {
  const dir = tmpProfile(SAMPLE);
  editEntry(dir, "demo", { name: "", url: "https://demo.example/v2" }, EXE);
  assert.ok(readJson(dir).mcpServers.demo);
});

test("edit refuses local program entries and names taken by another entry", () => {
  const dir = tmpProfile(SAMPLE);
  assert.throws(() => editEntry(dir, "notes", { name: "notes", url: "https://a.example/mcp" }, EXE),
    (e) => e.code === "not_editable");
  assert.throws(() => editEntry(dir, "demo", { name: "notes", url: "https://a.example/mcp" }, EXE),
    (e) => e.code === "duplicate_name");
});

test("delete removes one entry of any type and keeps the rest", () => {
  const dir = tmpProfile(SAMPLE);
  deleteEntry(dir, "notes");
  const after = readJson(dir);
  assert.deepEqual(Object.keys(after.mcpServers), ["demo"]);
  assert.deepEqual(after.preferences, SAMPLE.preferences);
  assert.throws(() => deleteEntry(dir, "notes"), (e) => e.code === "not_found");
});

test("extensions are listed by display name from the registry", () => {
  const dir = tmpProfile(SAMPLE);
  fs.writeFileSync(path.join(dir, "extensions-installations.json"), JSON.stringify({
    extensions: {
      "ant.dir.a": { manifest: { display_name: "Filesystem", name: "fs" } },
      "ant.dir.b": { manifest: { name: "pdf-server" } },
    },
  }));
  assert.deepEqual(readProfile(dir, EXE).extensions, ["Filesystem", "pdf-server"]);
});

test("extensions fall back to folder names without a registry", () => {
  const dir = tmpProfile(SAMPLE);
  fs.mkdirSync(path.join(dir, "Claude Extensions", "ant.dir.word"), { recursive: true });
  assert.deepEqual(readProfile(dir, EXE).extensions, ["ant.dir.word"]);
});

test("entries other than the one changed keep their exact text", () => {
  const raw = `{
  "preferences": {"theme": "dark", "nested": [1, 2]},
  "mcpServers": {
    "notes": { "command": "python", "args": ["/home/demo/notes.py"] },
    "demo": { "command": "${EXE}", "args": ["bridge", "https://demo.example/mcp"] }
  }
}
`;
  const dir = tmpProfile(raw);
  addEntry(dir, { name: "a", url: "https://a.example/mcp" }, EXE);
  editEntry(dir, "demo", { name: "demo2", url: "https://demo.example/v2" }, EXE);
  deleteEntry(dir, "a");
  const after = fs.readFileSync(file(dir), "utf8");
  assert.ok(after.includes(`"preferences": {"theme": "dark", "nested": [1, 2]},`), after);
  assert.ok(after.includes(`"notes": { "command": "python", "args": ["/home/demo/notes.py"] },`), after);
  assert.deepEqual(Object.keys(JSON.parse(after).mcpServers), ["notes", "demo2"]);
});

test("names from URLs skip generic first labels such as mcp and api", () => {
  assert.equal(nameFromUrl("https://mcp.deepwiki.example/mcp"), "deepwiki");
  assert.equal(nameFromUrl("https://api.weather.example/mcp"), "weather");
  assert.equal(nameFromUrl("https://mcp.example/mcp"), "mcp");
});

test("a private config stays private and a symlinked config stays a symlink", { skip: process.platform === "win32" }, () => {
  const dir = tmpProfile();
  const real = path.join(dir, "real-config.json");
  fs.writeFileSync(real, JSON.stringify(SAMPLE, null, 2) + "\n", { mode: 0o600 });
  fs.chmodSync(real, 0o600);
  fs.symlinkSync(real, file(dir));
  addEntry(dir, { name: "a", url: "https://a.example/mcp" }, EXE);
  assert.ok(fs.lstatSync(file(dir)).isSymbolicLink());
  assert.equal(fs.statSync(real).mode & 0o777, 0o600);
  assert.ok(JSON.parse(fs.readFileSync(real, "utf8")).mcpServers.a);
});

test("a config saved with a byte-order mark is read and keeps it", () => {
  const dir = tmpProfile("\ufeff" + JSON.stringify(SAMPLE, null, 2) + "\n");
  assert.equal(readProfile(dir, EXE).entries.length, 2);
  addEntry(dir, { name: "a", url: "https://a.example/mcp" }, EXE);
  assert.equal(fs.readFileSync(file(dir), "utf8").charCodeAt(0), 0xfeff);
});

test("only the newest ten backups are kept", () => {
  const dir = tmpProfile(SAMPLE);
  for (let i = 0; i < 12; i++) {
    addEntry(dir, { name: `n${i}`, url: "https://a.example/mcp" }, EXE);
  }
  assert.equal(backups(dir).length, 10);
});
