import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import http from "node:http";
import { spawn } from "node:child_process";

// Runs against the compiled program only: CMM_BRIDGE_BIN=<path to claude-mcp-manager>.
const BIN = process.env.CMM_BRIDGE_BIN;
const skip = !BIN ? "set CMM_BRIDGE_BIN to the compiled program" : false;

const LIST = {
  version: 1,
  items: [
    { id: "OPS", name: "Ops", url: "https://ops.example.com/mcp", docs: "https://ops.example.com/", icon: "chart",
      needsSignIn: true, desc: { zh: "營運資料", en: "Business data" },
      guide: "https://ops.example.com/guide", logo: "data:image/png;base64,iVBORw0KGgo=",
      ask: { zh: ["上個月的營收？"], en: ["Revenue last month?"] } },
    { id: "Later", name: "Later", url: "", desc: { zh: "即將推出", en: "Coming soon" } },
  ],
};

function serveList(body) {
  return new Promise((resolve) => {
    const srv = http.createServer((req, res) => {
      res.setHeader("content-type", "application/json");
      res.end(typeof body === "string" ? body : JSON.stringify(body));
    });
    srv.listen(0, "127.0.0.1", () => resolve(srv));
  });
}

// Starts the manager page, then asks /api/catalog until the program has fetched the list.
async function catalogFromManager(listUrl) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-catalog-"));
  const env = { ...process.env, CMM_TEST_INSTALL_DIR: dir, CMM_TEST_CONFIG_DIR: path.join(dir, "Claude"), CMM_NO_BROWSER: "1", CMM_NO_UPDATE: "1" };
  if (listUrl === null) delete env.CMM_CATALOG_URL;
  else env.CMM_CATALOG_URL = listUrl;
  const child = spawn(BIN, [], { env, stdio: "ignore" });
  try {
    let session;
    for (let i = 0; i < 50 && !session; i++) {
      await new Promise((ok) => setTimeout(ok, 100));
      try { session = JSON.parse(fs.readFileSync(path.join(dir, "manager-session.json"), "utf8")); } catch {}
    }
    assert.ok(session, "manager page did not start");
    for (let i = 0; i < 50; i++) {
      const r = await fetch(`http://127.0.0.1:${session.port}/api/catalog`, { headers: { "x-cmm-token": session.token } });
      const d = await r.json();
      if (d.checked) return d;
      await new Promise((ok) => setTimeout(ok, 100));
    }
    throw new Error("catalog never checked");
  } finally {
    child.kill();
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

test("the page gets the installable items of the recommended list", { skip }, async (t) => {
  const srv = await serveList(LIST);
  t.after(() => srv.close());
  const d = await catalogFromManager(`http://127.0.0.1:${srv.address().port}/catalog.json`);
  assert.deepEqual(d.items.map((i) => i.id), ["OPS"], "an item without an address is left out");
  assert.equal(d.items[0].needsSignIn, true);
  assert.equal(d.items[0].desc.en, "Business data");
  assert.equal(d.items[0].guide, "https://ops.example.com/guide");
  assert.equal(d.items[0].logo, "data:image/png;base64,iVBORw0KGgo=");
  assert.deepEqual(d.items[0].ask, { zh: ["上個月的營收？"], en: ["Revenue last month?"] });
});

test("a list that cannot be read gives no recommendations and no error", { skip }, async (t) => {
  const srv = await serveList("not json");
  t.after(() => srv.close());
  const d = await catalogFromManager(`http://127.0.0.1:${srv.address().port}/catalog.json`);
  assert.deepEqual(d.items, []);
});

test("an unreachable list gives no recommendations", { skip }, async () => {
  const d = await catalogFromManager("http://127.0.0.1:9/catalog.json");
  assert.deepEqual(d.items, []);
});

// Self-check probes each installed server; a slow one must not freeze the rest of the page.
test("a slow server in the self-check does not hold up other requests", { skip }, async (t) => {
  const slow = http.createServer(() => { /* never answers */ });
  await new Promise((ok) => slow.listen(0, "127.0.0.1", ok));
  t.after(() => slow.close());
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-check-"));
  const inst = path.join(dir, "inst");
  const conf = path.join(dir, "Claude");
  fs.mkdirSync(inst); fs.mkdirSync(conf);
  const exe = process.platform === "darwin"
    ? path.join(inst, "Claude MCP Manager.app", "Contents", "MacOS", "claude-mcp-manager")
    : path.join(inst, process.platform === "win32" ? "claude-mcp-manager.exe" : "claude-mcp-manager");
  fs.writeFileSync(path.join(conf, "claude_desktop_config.json"), JSON.stringify({ mcpServers: {
    slow: { command: exe, args: ["bridge", `http://127.0.0.1:${slow.address().port}/mcp`] },
  } }));
  const env = { ...process.env, CMM_TEST_INSTALL_DIR: inst, CMM_TEST_CONFIG_DIR: conf, CMM_NO_BROWSER: "1", CMM_NO_UPDATE: "1" };
  delete env.CMM_CATALOG_URL;
  const child = spawn(BIN, [], { env, stdio: "ignore" });
  t.after(() => { child.kill(); fs.rmSync(dir, { recursive: true, force: true }); });
  let session;
  for (let i = 0; i < 50 && !session; i++) {
    await new Promise((ok) => setTimeout(ok, 100));
    try { session = JSON.parse(fs.readFileSync(path.join(inst, "manager-session.json"), "utf8")); } catch {}
  }
  assert.ok(session, "manager page did not start");
  const get = (p) => fetch(`http://127.0.0.1:${session.port}${p}`, { headers: { "x-cmm-token": session.token } }).then((r) => r.json());
  const started = await get("/api/selfcheck?profile=Claude&start=1");
  assert.equal(started.running, true);
  const t0 = Date.now();
  const st = await get("/api/state");
  assert.ok(Date.now() - t0 < 2000, "the page waited for the self-check");
  assert.equal(st.profiles[0].entries[0].name, "slow");
  assert.equal((await get("/api/selfcheck?profile=Claude")).running, true);
});
