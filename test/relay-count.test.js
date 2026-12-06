import { test } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { handler, makeStore, resetLimits } from "../relay/server.mjs";

const ID_A = "0123456789abcdef0123456789abcdef";
const ID_B = "fedcba9876543210fedcba9876543210";
const DAY = 86_400_000;
const T0 = Date.UTC(2026, 11, 6, 12);
const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), "cmm-count-"));

test("a computer is counted once, and its version follows its latest ping", () => {
  const s = makeStore(tmp());
  assert.equal(s.ping(ID_A, "1.0.4", "macos", T0), true);
  assert.equal(s.ping(ID_A, "1.0.5", "macos", T0 + DAY), true);
  assert.equal(s.ping(ID_B, "1.0.4", "windows", T0), true);
  const st = s.stats(T0 + DAY);
  assert.equal(st.ever, 2);
  assert.equal(st.last7, 2);
  assert.deepEqual(st.byVersion, { "1.0.5": 1, "1.0.4": 1 });
  assert.deepEqual(st.byOs, { macos: 1, windows: 1 });
});

test("a computer not seen for more than 7 days drops out of the 7-day count only", () => {
  const s = makeStore(tmp());
  s.ping(ID_A, "1.0.4", "macos", T0);
  s.ping(ID_B, "1.0.4", "windows", T0 + 8 * DAY);
  const st = s.stats(T0 + 8 * DAY);
  assert.equal(st.ever, 2);
  assert.equal(st.last7, 1);
  assert.deepEqual(st.last7ByOs, { windows: 1 });
});

test("bad IDs are refused and nothing is recorded", () => {
  const s = makeStore(tmp());
  for (const id of ["", "xyz", ID_A.toUpperCase(), ID_A + "0", 42, null]) assert.equal(s.ping(id, "1.0.4", "macos", T0), false);
  assert.equal(s.stats(T0).ever, 0);
});

test("counts survive a restart, the file holds no raw ID, and a corrupt file starts empty", () => {
  const dir = tmp();
  const s = makeStore(dir);
  s.ping(ID_A, "1.0.4", "macos", T0);
  s.save();
  const text = fs.readFileSync(path.join(dir, "installs.json"), "utf8");
  assert.ok(!text.includes(ID_A), "only the hash is stored");
  assert.equal(makeStore(dir).stats(T0).ever, 1);
  fs.writeFileSync(path.join(dir, "installs.json"), "{not json");
  assert.equal(makeStore(dir).stats(T0).ever, 0);
});

test("the store stops taking new computers at its limit but keeps updating known ones", () => {
  const s = makeStore(tmp(), 1);
  assert.equal(s.ping(ID_A, "1.0.4", "macos", T0), true);
  assert.equal(s.ping(ID_B, "1.0.4", "macos", T0), false);
  assert.equal(s.ping(ID_A, "1.0.5", "macos", T0 + DAY), true);
  assert.equal(s.stats(T0 + DAY).ever, 1);
});

async function serve(counts) {
  const server = http.createServer(handler(async () => {}, undefined, undefined, counts));
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  return { server, base: `http://127.0.0.1:${server.address().port}` };
}

test("POST /ping counts a computer; bad bodies get 400", async () => {
  resetLimits();
  const counts = makeStore(tmp());
  const { server, base } = await serve(counts);
  try {
    const ping = (body, headers = { "x-cmm-version": "1.0.4" }) => fetch(`${base}/ping`, { method: "POST", headers, body });
    assert.equal((await ping(JSON.stringify({ id: ID_A, version: "1.0.4", os: "macos" }))).status, 200);
    assert.equal((await ping("{oops")).status, 400);
    assert.equal((await ping(JSON.stringify({ id: "short", version: "1.0.4", os: "macos" }))).status, 400);
    assert.equal((await ping(JSON.stringify({ id: ID_B, version: "1.0.4", os: "macos" }), {})).status, 400);
    assert.equal((await ping("x".repeat(5000))).status, 413);
    assert.equal(counts.stats(Date.now()).ever, 1);
  } finally {
    server.close();
  }
});

test("GET /stats needs the key", async () => {
  resetLimits();
  const counts = makeStore(tmp());
  counts.ping(ID_A, "1.0.4", "macos", Date.now());
  const { server, base } = await serve(counts);
  const old = process.env.STATS_KEY;
  try {
    delete process.env.STATS_KEY;
    assert.equal((await fetch(`${base}/stats?key=anything`)).status, 404);
    process.env.STATS_KEY = "test-key-123";
    assert.equal((await fetch(`${base}/stats`)).status, 404);
    assert.equal((await fetch(`${base}/stats?key=wrong`)).status, 404);
    const ok = await fetch(`${base}/stats?key=test-key-123`);
    assert.equal(ok.status, 200);
    assert.match(ok.headers.get("content-type"), /text\/html/);
    const html = await ok.text();
    assert.match(html, /1\.0\.4/);
    assert.match(html, /macos/);
  } finally {
    if (old === undefined) delete process.env.STATS_KEY; else process.env.STATS_KEY = old;
    server.close();
  }
});
