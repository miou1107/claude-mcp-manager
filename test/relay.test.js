import { test } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { handler, issueFor, allow, resetLimits, assignees, screenshotsOf } from "../relay/server.mjs";

const sample = {
  message: "After installing a server it shows a problem",
  app: { version: "0.1.9", os: "windows", osVersion: "10.0.26100", arch: "x86_64" },
  profiles: [{ name: "Claude", accountDomain: "example.com", entries: [{ name: "Notion", type: "url" }] }],
  checks: { Claude: [{ name: "installed program", ok: true, state: "ok", status: "in place" }, { name: "Notion", ok: true, state: "needs_signin", status: "needs sign-in" }] },
  log: "2026-12-02T00:00:00Z [bridge] ``` closing fence attempt",
  reportedAt: "2026-12-02T00:01:00Z",
  claudeLogs: [{ profile: "Claude", server: "Notion", log: "2026-12-02T00:00:30Z [Notion] [error] Request timed out" }],
};
const env = { REPO: "owner-name/reports" };

test("the issue carries the message, versions, servers and log", () => {
  const i = issueFor(sample);
  assert.match(i.title, /v0\.1\.9 windows/);
  assert.match(i.body, /After installing a server/);
  assert.match(i.body, /10\.0\.26100/);
  assert.match(i.body, /Notion \(url\)/);
  // The log contains three backticks; the fence around it must be longer.
  assert.match(i.body, /````\n2026-12-02/);
  assert.deepEqual(i.labels, ["user-report"]);
});

test("the address the person typed goes into the issue as typed, inside a fence", () => {
  const typed = issueFor({ ...sample, reporterEmail: "tester@example.com" });
  assert.match(typed.body, /## Reporter email\n```\ntester@example\.com\n```/);
  assert.match(issueFor({ ...sample, reporterEmail: "x <b>@y" }).body, /```\nx <b>@y\n```/);
  assert.doesNotMatch(issueFor(sample).body, /Reporter email/);
});

test("a report without a description still files, with a stand-in title", () => {
  const blank = issueFor({ ...sample, message: "" });
  assert.match(blank.title, /: \(no description\)$/);
  assert.match(blank.body, /## What the user wrote\n```\n\(empty\)\n```/);
  assert.match(issueFor({ ...sample, message: "\u200B" }).title, /: \(no description\)$/);
  assert.doesNotMatch(issueFor({ ...sample, reporterEmail: {} }).body, /Reporter email/);
});

test("the issue is written in English and carries what is needed to debug", () => {
  const i = issueFor(sample, env);
  assert.match(i.title, /^\[Report\] v0\.1\.9 windows: After installing/);
  for (const h of ["## What the user wrote", "## Environment", "## Installed MCP servers", "## Self-check", "## Logs"]) {
    assert.ok(i.body.includes(h), h);
  }
  assert.doesNotMatch(i.body.replace(sample.message, ""), /[\u4e00-\u9fff]/, "no Chinese outside the user's own words");
  assert.match(i.body, /\| Claude \| Notion \| needs\\_signin \| needs sign-in \|/);
  assert.match(i.body, /Reported at: 2026-12-02T00:01:00Z/);
  assert.match(i.body, /Claude's log for Claude \/ Notion/);
  assert.match(i.body, /Request timed out/);
});

test("the issue is assigned to the repository owner unless ASSIGNEES says otherwise", () => {
  assert.deepEqual(issueFor(sample, env).assignees, ["owner-name"]);
  assert.deepEqual(assignees({ REPO: "o/r", ASSIGNEES: "a-one, b2 ,bad name" }), ["a-one", "b2"]);
  assert.deepEqual(assignees({}), []);
});

test("one address is limited per hour", () => {
  resetLimits();
  const now = Date.now();
  for (let k = 0; k < 5; k++) assert.equal(allow("1.2.3.4", now), true);
  assert.equal(allow("1.2.3.4", now), false);
  assert.equal(allow("5.6.7.8", now), true);
  assert.equal(allow("1.2.3.4", now + 3_600_001), true);
});

async function post(server, body, headers = { "x-cmm-version": "0.1.9" }) {
  const { port } = server.address();
  const r = await fetch(`http://127.0.0.1:${port}/report`, { method: "POST", headers, body });
  return { status: r.status, body: await r.json() };
}

test("the relay files a report, with or without a description, and refuses unsigned ones", async () => {
  resetLimits();
  const filed = [];
  // A smaller limit than the real 19 MB, so the refused body still fits in the socket buffers.
  const server = http.createServer(handler(async (issue) => { filed.push(issue); }, undefined, 256 * 1024));
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  try {
    assert.equal((await post(server, JSON.stringify(sample))).status, 200);
    assert.equal(filed.length, 1);
    assert.equal((await post(server, JSON.stringify({ ...sample, message: " " }))).status, 200);
    assert.equal((await post(server, JSON.stringify({ ...sample, message: 1 }))).status, 400);
    assert.equal((await post(server, JSON.stringify(sample), {})).status, 400);
    assert.equal((await post(server, "x".repeat(300 * 1024))).status, 413);
    assert.equal(filed.length, 2);
  } finally { server.close(); }
});

test("a GitHub failure is reported as send_failed", async () => {
  resetLimits();
  const server = http.createServer(handler(async () => { throw new Error("github 500"); }));
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  try {
    const r = await post(server, JSON.stringify(sample));
    assert.equal(r.status, 502);
    assert.equal(r.body.error, "send_failed");
  } finally { server.close(); }
});

test("names from the computer cannot add mentions, links or table rows", () => {
  const i = issueFor({
    ...sample,
    profiles: [{ name: "a | b\n| x | y |", accountDomain: "@octocat", entries: [{ name: "[x](https://evil.example)", type: "url" }] }],
  });
  const row = i.body.split("\n").find((l) => l.includes("octocat"));
  assert.ok(row, "the profile row is present");
  assert.equal(row.split(/(?<!\\)\|/).length, 5, "the row keeps exactly three cells");
  assert.match(row, /@​octocat/);
  assert.match(row, /\\\[x\\\]\(https:\/\/evil\.example\)/);
});

test("long logs are cut so the issue stays under GitHub's limit", () => {
  const log = "old line\n".repeat(8_000) + "newest line";
  const claudeLogs = [1, 2, 3].map((n) => ({ profile: "Claude", server: "S" + n, log: "old claude line\n".repeat(3_000) + "newest claude " + n }));
  const i = issueFor({ ...sample, log, claudeLogs }, env);
  assert.ok(i.body.length <= 60_000, `body is ${i.body.length} characters`);
  assert.match(i.body, /newest line/);
  for (const n of [1, 2, 3]) assert.match(i.body, new RegExp("newest claude " + n));
  assert.match(i.body, /<\/details>$/);
});

const PNG = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]).toString("base64");

test("screenshots are checked by their bytes", () => {
  assert.deepEqual(screenshotsOf(sample), []);
  const [s] = screenshotsOf({ screenshots: [{ type: "png", data: PNG }] });
  assert.equal(s.type, "png");
  const bad = [
    [{ type: "png", data: Buffer.from("hello world").toString("base64") }],
    [{ type: "png", data: "not base64!" }],
    [{ type: "png", data: PNG }, { type: "png", data: PNG }, { type: "png", data: PNG }, { type: "png", data: PNG }],
    [{ type: "png", data: Buffer.concat([Buffer.from(PNG, "base64"), Buffer.alloc(4 * 1024 * 1024)]).toString("base64") }],
    "x",
  ];
  for (const screenshots of bad) assert.throws(() => screenshotsOf({ screenshots }), /bad_screenshot/);
});

test("stored screenshots show in the issue; one that fails to store still opens the issue", async () => {
  resetLimits();
  const filed = [];
  const stored = [];
  const store = async (img, n) => {
    if (n === 2) throw new Error("GitHub answered 403 (the relay token needs Contents: read and write)");
    stored.push(img);
    return `https://github.com/owner-name/reports/blob/main/screenshots/x-${n}.png?raw=true`;
  };
  const server = http.createServer(handler(async (issue) => { filed.push(issue); }, store));
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  try {
    const shots = [{ type: "png", data: PNG }, { type: "png", data: PNG }];
    assert.equal((await post(server, JSON.stringify({ ...sample, screenshots: shots }))).status, 200);
    assert.equal(stored.length, 1);
    assert.match(filed[0].body, /## Screenshots\n!\[Screenshot 1\]\(https:\/\/github\.com\/owner-name\/reports\/blob\/main\/screenshots\/x-1\.png\?raw=true\)/);
    assert.match(filed[0].body, /- Screenshot 2 not stored: GitHub answered 403/);
    // A bad screenshot is refused before anything is stored or filed.
    const fake = [{ type: "png", data: Buffer.from("hello").toString("base64") }];
    assert.equal((await post(server, JSON.stringify({ ...sample, screenshots: fake }))).status, 400);
    assert.equal(filed.length, 1);
    // A report without screenshots has no Screenshots section.
    assert.equal((await post(server, JSON.stringify(sample))).status, 200);
    assert.doesNotMatch(filed[1].body, /## Screenshots/);
  } finally { server.close(); }
});

test("a body that says it is too large is refused before it is read, and every attempt counts", async () => {
  resetLimits();
  const server = http.createServer(handler(async () => {}, undefined, 1024));
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  try {
    const { port } = server.address();
    const status = await new Promise((ok, fail) => {
      const r = http.request({ port, host: "127.0.0.1", method: "POST", path: "/report",
        headers: { "x-cmm-version": "0.1.19", "content-length": 5000 } }, (res) => ok(res.statusCode));
      r.on("error", fail);
      r.end();
    });
    assert.equal(status, 413);
    for (let n = 0; n < 5; n++) await post(server, "not json");
    assert.equal((await post(server, JSON.stringify(sample))).status, 429);
  } finally { server.close(); }
});
