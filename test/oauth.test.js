import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { FileOAuthProvider } from "../src/oauth.js";

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), "cmm-oauth-"));

test("only web sign-in addresses are opened", async () => {
  const p = new FileOAuthProvider("https://demo.example/mcp", tmp());
  for (const bad of ["file:///etc/passwd", "ms-msdt:/id", "search-ms:query=x", "http://evil.example/authorize"]) {
    await assert.rejects(p.redirectToAuthorization(new URL(bad)), /Refusing/, bad);
  }
});

test("a busy callback port does not crash the process", async () => {
  const p = new FileOAuthProvider("https://demo.example/mcp", tmp());
  const http = await import("node:http");
  const blocker = http.createServer().listen(p.port, "127.0.0.1");
  await new Promise((r) => blocker.once("listening", r));
  try {
    process.env.CMM_TEST_BROWSER = "true";
    await assert.rejects(p.redirectToAuthorization(new URL("https://auth.demo.example/authorize")));
    await assert.rejects(p.waitForCode());
  } finally {
    delete process.env.CMM_TEST_BROWSER;
    blocker.close();
  }
});

test("token files are written with mode 600", { skip: process.platform === "win32" }, () => {
  const dir = tmp();
  const p = new FileOAuthProvider("https://demo.example/mcp", dir);
  p.saveTokens({ access_token: "fake-access", token_type: "Bearer" });
  assert.equal(fs.statSync(p.file).mode & 0o777, 0o600);
  assert.equal(p.tokens().access_token, "fake-access");
});
