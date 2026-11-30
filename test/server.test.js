import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import http from "node:http";
import { createManagerServer } from "../src/server.js";

const EXE = "/fake/install/claude-mcp-manager";
const TOKEN = "test-token-123";

async function start(extra = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-srv-"));
  fs.writeFileSync(path.join(dir, "claude_desktop_config.json"), JSON.stringify({
    preferences: { theme: "light" },
    mcpServers: { notes: { command: "node", args: ["/home/demo/notes.js"] } },
  }, null, 2));
  const calls = { restart: 0, activity: 0 };
  const server = createManagerServer({
    token: TOKEN,
    exe: EXE,
    profiles: () => [{ name: "Claude", dir }],
    restartClaude: async () => { calls.restart++; return { reopened: true }; },
    onActivity: () => calls.activity++,
    ...extra,
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const port = server.address().port;
  return { dir, calls, port, close: () => server.close() };
}

// Raw request so tests can set any Host header.
function req(port, method, p, { token = TOKEN, host, body } = {}) {
  return new Promise((resolve, reject) => {
    const data = body === undefined ? undefined : JSON.stringify(body);
    const headers = { host: host || `127.0.0.1:${port}` };
    if (token) headers["x-cmm-token"] = token;
    if (data) { headers["content-type"] = "application/json"; headers["content-length"] = Buffer.byteLength(data); }
    const r = http.request({ host: "127.0.0.1", port, method, path: p, headers }, (res) => {
      let text = "";
      res.on("data", (c) => (text += c));
      res.on("end", () => {
        let json = null;
        try { json = JSON.parse(text); } catch { /* html */ }
        resolve({ status: res.statusCode, text, json, type: res.headers["content-type"] });
      });
    });
    r.on("error", reject);
    if (data) r.write(data);
    r.end();
  });
}

test("api refuses requests without the token", async () => {
  const s = await start();
  try {
    const r = await req(s.port, "GET", "/api/state", { token: null });
    assert.equal(r.status, 403);
  } finally { s.close(); }
});

test("api refuses a foreign Host header even with the token", async () => {
  const s = await start();
  try {
    const r = await req(s.port, "GET", "/api/state", { host: `evil.example:${s.port}` });
    assert.equal(r.status, 403);
    const page = await req(s.port, "GET", "/", { host: "evil.example" });
    assert.equal(page.status, 403);
  } finally { s.close(); }
});

test("state lists profiles with entries and extensions, never local commands", async () => {
  const s = await start();
  try {
    const r = await req(s.port, "GET", "/api/state");
    assert.equal(r.status, 200);
    assert.deepEqual(r.json.profiles, [{ name: "Claude", account: null, entries: [{ name: "notes", type: "local" }], extensions: [] }]);
    assert.ok(!r.text.includes("notes.js"));
  } finally { s.close(); }
});

test("add, edit and delete change the config file", async () => {
  const s = await start();
  const cfg = () => JSON.parse(fs.readFileSync(path.join(s.dir, "claude_desktop_config.json"), "utf8"));
  try {
    let r = await req(s.port, "POST", "/api/entries", { body: { profile: "Claude", name: "", url: "https://www.demo.example/mcp" } });
    assert.equal(r.status, 200);
    assert.equal(r.json.name, "demo");
    assert.deepEqual(cfg().mcpServers.demo, { command: EXE, args: ["bridge", "https://www.demo.example/mcp"] });

    r = await req(s.port, "PUT", "/api/entries", { body: { profile: "Claude", oldName: "demo", name: "demo2", url: "https://demo.example/v2" } });
    assert.equal(r.status, 200);
    assert.deepEqual(cfg().mcpServers.demo2.args, ["bridge", "https://demo.example/v2"]);

    r = await req(s.port, "DELETE", "/api/entries", { body: { profile: "Claude", name: "demo2" } });
    assert.equal(r.status, 200);
    assert.equal(cfg().mcpServers.demo2, undefined);
    assert.deepEqual(cfg().preferences, { theme: "light" });
  } finally { s.close(); }
});

test("validation errors come back as codes", async () => {
  const s = await start();
  try {
    let r = await req(s.port, "POST", "/api/entries", { body: { profile: "Claude", name: "x", url: "http://a.example/mcp" } });
    assert.equal(r.status, 400);
    assert.equal(r.json.error, "invalid_url");
    r = await req(s.port, "POST", "/api/entries", { body: { profile: "Claude", name: "notes", url: "https://a.example/mcp" } });
    assert.equal(r.json.error, "duplicate_name");
    r = await req(s.port, "POST", "/api/entries", { body: { profile: "Nope", name: "x", url: "https://a.example/mcp" } });
    assert.equal(r.json.error, "unknown_profile");
  } finally { s.close(); }
});

test("restart and heartbeat", async () => {
  const s = await start();
  try {
    const r = await req(s.port, "POST", "/api/restart");
    assert.equal(r.status, 200);
    assert.equal(r.json.reopened, true);
    assert.equal(s.calls.restart, 1);
    await req(s.port, "POST", "/api/heartbeat");
    assert.ok(s.calls.activity >= 1);
  } finally { s.close(); }
});

test("ping answers without the token so a second launch can find this one", async () => {
  const s = await start();
  try {
    const r = await req(s.port, "GET", "/api/ping", { token: null });
    assert.equal(r.status, 200);
    assert.equal(r.json.app, "claude-mcp-manager");
  } finally { s.close(); }
});

test("the page is served as HTML", async () => {
  const s = await start();
  try {
    const r = await req(s.port, "GET", "/?t=" + TOKEN, { token: null });
    assert.equal(r.status, 200);
    assert.match(r.type, /text\/html/);
    assert.match(r.text, /MCP Manager/);
  } finally { s.close(); }
});

test("the page has the app logo as its tab icon", async () => {
  const s = await start();
  try {
    const page = await req(s.port, "GET", "/", { token: null });
    assert.match(page.text, /<link rel="icon" href="\/favicon.svg"/);
    const icon = await req(s.port, "GET", "/favicon.svg", { token: null });
    assert.equal(icon.status, 200);
    assert.match(icon.type, /image\/svg\+xml/);
    assert.match(icon.text, /#2f5bd3/);
  } finally { s.close(); }
});

test("state includes the sign-in email of each profile", async () => {
  const { writeTable, chromeKey, chromeValue, localStorageDir } = await import("./fixtures/leveldb-writer.js");
  const s = await start();
  try {
    writeTable(path.join(localStorageDir(s.dir), "000005.ldb"),
      [[chromeKey("https://claude.ai", "ajs_user_traits"), chromeValue(JSON.stringify({ email: "alex@example.com" })), 5]]);
    const r = await req(s.port, "GET", "/api/state");
    assert.equal(r.json.profiles[0].account.email, "alex@example.com");
  } finally { s.close(); }
});
