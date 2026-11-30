import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import http from "node:http";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import { checkForUpdate, newer, cleanupOld, shouldCheck } from "../src/updater.js";

const sha = (buf) => crypto.createHash("sha256").update(buf).digest("hex");
// A throwaway signing key for tests; the real public key is compiled into the program.
const KEYS = crypto.generateKeyPairSync("ed25519");
const PUB = KEYS.publicKey.export({ type: "spki", format: "pem" });
const sign = (text, key = KEYS.privateKey) => crypto.sign(null, Buffer.from(text), key).toString("base64");
const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), "cmm-upd-"));

// A fake GitHub: /releases/latest plus the asset downloads.
async function fakeGitHub({ tag, assets, sums: body, version = String(tag).replace(/^v/, ""), sig }) {
  const sums = version === null ? body : `version ${version}\n${body}`;
  if (sig === undefined) sig = sign(sums);
  let downloads = 0;
  const srv = http.createServer((req, res) => {
    const base = `http://127.0.0.1:${srv.address().port}`;
    if (req.url === "/repos/demo/app/releases/latest") {
      const list = Object.keys(assets).map((name) => ({ name, browser_download_url: `${base}/dl/${name}` }));
      list.push({ name: "SHA256SUMS", browser_download_url: `${base}/dl/SHA256SUMS` });
      if (sig !== null) list.push({ name: "SHA256SUMS.sig", browser_download_url: `${base}/dl/SHA256SUMS.sig` });
      res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ tag_name: tag, assets: list }));
      return;
    }
    const m = /^\/dl\/(.+)$/.exec(req.url);
    if (m) {
      const name = decodeURIComponent(m[1]);
      if (name === "SHA256SUMS") { res.writeHead(200).end(sums); return; }
      if (name === "SHA256SUMS.sig") { res.writeHead(200).end(sig); return; }
      downloads++;
      res.writeHead(200).end(assets[name]);
      return;
    }
    res.writeHead(404).end();
  });
  await new Promise((r) => srv.listen(0, "127.0.0.1", r));
  return { api: `http://127.0.0.1:${srv.address().port}`, downloads: () => downloads, close: () => srv.close() };
}

test("version comparison", () => {
  assert.equal(newer("v0.2.0", "0.1.9"), true);
  assert.equal(newer("v0.1.10", "0.1.9"), true);
  assert.equal(newer("v0.1.0", "0.1.0"), false);
  assert.equal(newer("v0.0.9", "0.1.0"), false);
  assert.equal(newer("garbage", "0.1.0"), false);
});

test("bridge mode checks at most once a day", () => {
  const dir = tmp();
  assert.equal(shouldCheck(dir, Date.now()), true);
  fs.writeFileSync(path.join(dir, "last-update-check.json"), JSON.stringify({ at: Date.now() - 3600e3 }));
  assert.equal(shouldCheck(dir, Date.now()), false);
  fs.writeFileSync(path.join(dir, "last-update-check.json"), JSON.stringify({ at: Date.now() - 25 * 3600e3 }));
  assert.equal(shouldCheck(dir, Date.now()), true);
});

test("Windows: a newer verified exe replaces the running one at the same path", async () => {
  const dir = tmp();
  const exe = path.join(dir, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "OLD");
  const asset = Buffer.from("NEW-EXE");
  const gh = await fakeGitHub({
    tag: "v0.2.0",
    assets: { "claude-mcp-manager-win-x64.exe": asset },
    sums: `${sha(asset)}  claude-mcp-manager-win-x64.exe\n`,
  });
  try {
    const r = await checkForUpdate({ currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: dir, exe, apiBase: gh.api, repo: "demo/app", publicKey: PUB });
    assert.equal(r.updated, "0.2.0");
    assert.equal(fs.readFileSync(exe, "utf8"), "NEW-EXE");
    assert.ok(fs.readdirSync(dir).some((n) => n.endsWith(".old")), "old exe kept aside until next start");
    cleanupOld(dir);
    assert.ok(!fs.readdirSync(dir).some((n) => n.endsWith(".old")));
  } finally { gh.close(); }
});

test("a checksum mismatch leaves the installed program alone", async () => {
  const dir = tmp();
  const exe = path.join(dir, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "OLD");
  const gh = await fakeGitHub({
    tag: "v0.2.0",
    assets: { "claude-mcp-manager-win-x64.exe": Buffer.from("EVIL") },
    sums: `${sha(Buffer.from("NEW-EXE"))}  claude-mcp-manager-win-x64.exe\n`,
  });
  try {
    const r = await checkForUpdate({ currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: dir, exe, apiBase: gh.api, repo: "demo/app", publicKey: PUB });
    assert.equal(r.updated, undefined);
    assert.equal(r.error, "checksum_mismatch");
    assert.equal(fs.readFileSync(exe, "utf8"), "OLD");
  } finally { gh.close(); }
});

test("no download when already up to date", async () => {
  const dir = tmp();
  const gh = await fakeGitHub({ tag: "v0.1.0", assets: { "claude-mcp-manager-win-x64.exe": Buffer.from("X") }, sums: "" });
  try {
    const r = await checkForUpdate({ currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: dir, exe: path.join(dir, "a.exe"), apiBase: gh.api, repo: "demo/app", publicKey: PUB });
    assert.equal(r.upToDate, true);
    assert.equal(gh.downloads(), 0);
  } finally { gh.close(); }
});

test("two checks at the same moment download only once", async () => {
  const dir = tmp();
  const exe = path.join(dir, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "OLD");
  const asset = Buffer.from("NEW-EXE");
  const gh = await fakeGitHub({
    tag: "v0.2.0",
    assets: { "claude-mcp-manager-win-x64.exe": asset },
    sums: `${sha(asset)}  claude-mcp-manager-win-x64.exe\n`,
  });
  try {
    const opts = { currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: dir, exe, apiBase: gh.api, repo: "demo/app", publicKey: PUB };
    const [a, b] = await Promise.all([checkForUpdate(opts), checkForUpdate(opts)]);
    assert.equal(gh.downloads(), 1);
    assert.ok([a, b].some((r) => r.locked), "one of them saw the lock");
  } finally { gh.close(); }
});

test("an unreachable GitHub is swallowed", async () => {
  const r = await checkForUpdate({ currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: tmp(), exe: "/x", apiBase: "http://127.0.0.1:9", repo: "demo/app", publicKey: PUB });
  assert.ok(r.error);
});

test("macOS: the whole .app is replaced from the zip", { skip: process.platform !== "darwin" }, async () => {
  const dir = tmp();
  const bundle = path.join(dir, "Claude MCP Manager.app");
  fs.mkdirSync(path.join(bundle, "Contents", "MacOS"), { recursive: true });
  fs.writeFileSync(path.join(bundle, "Contents", "MacOS", "claude-mcp-manager"), "OLD");
  const src = tmp();
  const newBundle = path.join(src, "Claude MCP Manager.app");
  fs.mkdirSync(path.join(newBundle, "Contents", "MacOS"), { recursive: true });
  fs.writeFileSync(path.join(newBundle, "Contents", "MacOS", "claude-mcp-manager"), "NEW");
  const zip = path.join(src, "app.zip");
  spawnSync("ditto", ["-c", "-k", "--keepParent", newBundle, zip]);
  const asset = fs.readFileSync(zip);
  const gh = await fakeGitHub({
    tag: "v0.3.0",
    assets: { "claude-mcp-manager-mac-arm64.zip": asset },
    sums: `${sha(asset)}  claude-mcp-manager-mac-arm64.zip\n`,
  });
  try {
    const r = await checkForUpdate({ currentVersion: "0.1.0", platform: "darwin", arch: "arm64", installDir: dir, bundle, apiBase: gh.api, repo: "demo/app", publicKey: PUB });
    assert.equal(r.updated, "0.3.0");
    assert.equal(fs.readFileSync(path.join(bundle, "Contents", "MacOS", "claude-mcp-manager"), "utf8"), "NEW");
    assert.deepEqual(fs.readdirSync(dir).filter((n) => n.endsWith(".app")), ["Claude MCP Manager.app"]);
  } finally { gh.close(); }
});

test("a check after another process already updated does not download again", async () => {
  const dir = tmp();
  const exe = path.join(dir, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "OLD");
  const asset = Buffer.from("NEW-EXE");
  const gh = await fakeGitHub({
    tag: "v0.2.0",
    assets: { "claude-mcp-manager-win-x64.exe": asset },
    sums: `${sha(asset)}  claude-mcp-manager-win-x64.exe\n`,
  });
  try {
    const opts = { currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: dir, exe, apiBase: gh.api, repo: "demo/app", publicKey: PUB };
    assert.equal((await checkForUpdate(opts)).updated, "0.2.0");
    assert.equal((await checkForUpdate(opts)).upToDate, true);
    assert.equal(gh.downloads(), 1);
  } finally { gh.close(); }
});

test("a checksum list signed by another key is refused", async () => {
  const dir = tmp();
  const exe = path.join(dir, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "OLD");
  const asset = Buffer.from("NEW-EXE");
  const sums = `${sha(asset)}  claude-mcp-manager-win-x64.exe\n`;
  const other = crypto.generateKeyPairSync("ed25519").privateKey;
  const gh = await fakeGitHub({ tag: "v0.2.0", assets: { "claude-mcp-manager-win-x64.exe": asset }, sums, sig: sign(`version 0.2.0\n${sums}`, other) });
  try {
    const r = await checkForUpdate({ currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: dir, exe, apiBase: gh.api, repo: "demo/app", publicKey: PUB });
    assert.equal(r.error, "signature_invalid");
    assert.equal(fs.readFileSync(exe, "utf8"), "OLD");
    assert.equal(gh.downloads(), 0, "the program itself is not even downloaded");
  } finally { gh.close(); }
});

test("a release without a signature is refused", async () => {
  const dir = tmp();
  const exe = path.join(dir, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "OLD");
  const asset = Buffer.from("NEW-EXE");
  const gh = await fakeGitHub({ tag: "v0.2.0", assets: { "claude-mcp-manager-win-x64.exe": asset }, sums: `${sha(asset)}  claude-mcp-manager-win-x64.exe\n`, sig: null });
  try {
    const r = await checkForUpdate({ currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: dir, exe, apiBase: gh.api, repo: "demo/app", publicKey: PUB });
    assert.equal(r.error, "signature_missing");
    assert.equal(fs.readFileSync(exe, "utf8"), "OLD");
  } finally { gh.close(); }
});

test("an old signed release re-tagged as a newer version is refused", async () => {
  const dir = tmp();
  const exe = path.join(dir, "claude-mcp-manager.exe");
  fs.writeFileSync(exe, "OLD");
  const asset = Buffer.from("OLD-RELEASE");
  // A valid signed list from 0.1.5, published again under the tag v9.9.9.
  const gh = await fakeGitHub({ tag: "v9.9.9", version: "0.1.5", assets: { "claude-mcp-manager-win-x64.exe": asset }, sums: `${sha(asset)}  claude-mcp-manager-win-x64.exe\n` });
  try {
    const r = await checkForUpdate({ currentVersion: "0.1.0", platform: "win32", arch: "x64", installDir: dir, exe, apiBase: gh.api, repo: "demo/app", publicKey: PUB });
    assert.equal(r.error, "version_mismatch");
    assert.equal(fs.readFileSync(exe, "utf8"), "OLD");
  } finally { gh.close(); }
});

test("startup cleanup restores the old copy when a swap was interrupted", () => {
  const dir = tmp();
  fs.writeFileSync(path.join(dir, "claude-mcp-manager.exe.1700000000000.old"), "ONLY-COPY");
  cleanupOld(dir);
  assert.equal(fs.readFileSync(path.join(dir, "claude-mcp-manager.exe"), "utf8"), "ONLY-COPY");
});
