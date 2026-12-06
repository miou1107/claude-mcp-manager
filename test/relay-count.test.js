import { test } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import net from "node:net";
import { handler, makeStore, resetLimits, allowPing, pingSource } from "../relay/server.mjs";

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
  assert.ok(fs.readdirSync(dir).some((f) => f.startsWith("installs.json.bad-")), "the unreadable file is kept aside");
});

test("a damaged record in the file is skipped instead of breaking the stats", () => {
  const dir = tmp();
  fs.writeFileSync(path.join(dir, "installs.json"), JSON.stringify({ version: 1, installs: { a: null, b: { first: "2026-12-06", last: "2026-12-06", v: "1.0.4", os: "macos" } } }));
  assert.equal(makeStore(dir).stats(T0).ever, 1);
});

test("the store takes a limited number of new computers a day", () => {
  const s = makeStore(tmp(), 100, 1);
  assert.equal(s.ping(ID_A, "1.0.4", "macos", T0), true);
  assert.equal(s.ping(ID_B, "1.0.4", "macos", T0), false);
  assert.equal(s.ping(ID_A, "1.0.4", "macos", T0), true, "a known computer is still updated");
  assert.equal(s.ping(ID_B, "1.0.4", "macos", T0 + DAY), true, "the next day takes new ones again");
});

test("a full count makes room by dropping computers not seen for 90 days", () => {
  const s = makeStore(tmp(), 1);
  s.ping(ID_A, "1.0.4", "macos", T0);
  assert.equal(s.ping(ID_B, "1.0.4", "macos", T0 + 30 * DAY), false);
  assert.equal(s.ping(ID_B, "1.0.4", "macos", T0 + 91 * DAY), true);
  assert.equal(s.stats(T0 + 91 * DAY).ever, 1);
});

test("pings are limited per address, and per /64 for IPv6", () => {
  resetLimits();
  assert.equal(pingSource("2001:db8:1:2:aaaa::1"), "2001:db8:1:2::/64");
  assert.equal(pingSource("2001:0db8:0001:0002:ffff:1:2:3"), "2001:db8:1:2::/64");
  assert.equal(pingSource("192.0.2.7"), "192.0.2.7");
  assert.equal(pingSource("::ffff:192.0.2.7"), "::ffff:192.0.2.7");
  let ok = 0;
  for (let i = 0; i < 40; i++) if (allowPing(`2001:db8:1:2::${i.toString(16)}`, T0)) ok++;
  assert.equal(ok, 30, "one /64 gets 30 an hour");
  assert.equal(allowPing("2001:db8:1:3::1", T0), true, "another /64 is separate");
  assert.equal(allowPing("2001:db8:1:2::1", T0 + 3_600_001), true, "the limit resets after an hour");
  resetLimits();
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
    resetLimits();
    const codes = [];
    for (let i = 0; i < 31; i++) codes.push((await ping(JSON.stringify({ id: ID_A, version: "1.0.4", os: "macos" }))).status);
    assert.equal(codes.at(-1), 429, "the 31st ping in an hour is refused");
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

test("a request target that is not a URL gets 400 and the relay keeps running", async () => {
  resetLimits();
  const { server, base } = await serve(makeStore(tmp()));
  try {
    const port = server.address().port;
    const reply = await new Promise((ok, fail) => {
      const sock = net.connect(port, "127.0.0.1", () => sock.write("GET http://[ HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"));
      let data = "";
      sock.on("data", (d) => (data += d));
      sock.on("end", () => ok(data));
      sock.on("error", fail);
    });
    assert.match(reply, /^HTTP\/1\.1 400/);
    assert.equal((await fetch(`${base}/stats`)).status, 404, "still answering");
  } finally {
    server.close();
  }
});
