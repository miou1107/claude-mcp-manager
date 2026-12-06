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

// A stand-in relay that records every ping it gets.
function fakeRelay() {
  const pings = [];
  return new Promise((resolve) => {
    const srv = http.createServer((req, res) => {
      let body = "";
      req.on("data", (c) => (body += c));
      req.on("end", () => {
        if (req.method === "POST" && req.url === "/ping") pings.push({ body: JSON.parse(body), version: req.headers["x-cmm-version"] });
        res.setHeader("content-type", "application/json");
        res.end('{"ok":true}');
      });
    });
    srv.listen(0, "127.0.0.1", () => resolve({ srv, pings, url: `http://127.0.0.1:${srv.address().port}/report` }));
  });
}

// Opens the manager page in `dir`, waits for it to start, then gives the count time to go out.
async function openManager(dir, extraEnv) {
  const env = { ...process.env, CMM_TEST_INSTALL_DIR: dir, CMM_TEST_CONFIG_DIR: path.join(dir, "Claude"),
    CMM_NO_BROWSER: "1", CMM_NO_UPDATE: "1", CMM_CATALOG_URL: "http://127.0.0.1:9/catalog.json", ...extraEnv };
  for (const k of ["CMM_NO_COUNT", "CMM_REPORT_URL"]) if (!(k in extraEnv)) delete env[k];
  const child = spawn(BIN, [], { env, stdio: "ignore" });
  try {
    let started = false;
    for (let i = 0; i < 50 && !started; i++) {
      await new Promise((ok) => setTimeout(ok, 100));
      started = fs.existsSync(path.join(dir, "manager-session.json"));
    }
    assert.ok(started, "manager page did not start");
    await new Promise((ok) => setTimeout(ok, 1000));
  } finally {
    child.kill();
    await new Promise((ok) => setTimeout(ok, 200));
  }
}

test("the manager counts this computer once a day with a random ID, version and OS", { skip }, async (t) => {
  const relay = await fakeRelay();
  t.after(() => relay.srv.close());
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-count-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));

  await openManager(dir, { CMM_REPORT_URL: relay.url });
  assert.equal(relay.pings.length, 1);
  const { body, version } = relay.pings[0];
  assert.match(body.id, /^[0-9a-f]{32}$/);
  assert.deepEqual(Object.keys(body).sort(), ["id", "os", "version"], "nothing else is sent");
  assert.ok(["macos", "windows", "linux"].includes(body.os));
  assert.equal(body.version, version);
  assert.equal(fs.readFileSync(path.join(dir, "install-id"), "utf8").trim(), body.id);

  await openManager(dir, { CMM_REPORT_URL: relay.url });
  assert.equal(relay.pings.length, 1, "a second open on the same day sends nothing");
});

test("a no-count file or CMM_NO_COUNT turns the count off", { skip }, async (t) => {
  const relay = await fakeRelay();
  t.after(() => relay.srv.close());
  const a = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-count-"));
  const b = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-count-"));
  t.after(() => { fs.rmSync(a, { recursive: true, force: true }); fs.rmSync(b, { recursive: true, force: true }); });

  fs.writeFileSync(path.join(a, "no-count"), "");
  await openManager(a, { CMM_REPORT_URL: relay.url });
  await openManager(b, { CMM_REPORT_URL: relay.url, CMM_NO_COUNT: "1" });
  assert.equal(relay.pings.length, 0);
  assert.equal(fs.existsSync(path.join(a, "install-id")), false, "no ID is made when the count is off");
});

test("a test install without a relay address of its own is not counted", { skip }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-count-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  await openManager(dir, {});
  assert.equal(fs.existsSync(path.join(dir, "install-id")), false);
});
