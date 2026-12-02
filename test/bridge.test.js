import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import crypto from "node:crypto";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { startStreamable, startStatefulStreamable, startSseOnly, startOAuth, startLocalFileServer } from "./fixtures/fake-servers.js";
import { spawn } from "node:child_process";

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const MAIN = path.join(ROOT, "src", "main.js");
const BROWSER = path.join(ROOT, "test", "fixtures", "fake-browser.mjs");
// CMM_BRIDGE_BIN=<compiled program> runs the same tests against a built binary.
const BIN = process.env.CMM_BRIDGE_BIN;
const cmd = (url) => (BIN ? { command: BIN, args: ["bridge", url] } : { command: process.execPath, args: [MAIN, "bridge", url] });

// Starts the bridge the way Claude does (stdio) and talks MCP to it.
async function viaBridge(url, installDir, extraEnv = {}) {
  const transport = new StdioClientTransport({
    ...cmd(url),
    env: {
      ...process.env,
      CMM_TEST_INSTALL_DIR: installDir,
      CMM_TEST_BROWSER: `${process.execPath} ${BROWSER}`,
      CMM_NO_UPDATE: "1",
      ...extraEnv,
    },
    stderr: "pipe",
  });
  let stderr = "";
  transport.stderr?.on("data", (d) => (stderr += d));
  const client = new Client({ name: "test-claude", version: "1.0.0" });
  await client.connect(transport);
  return { client, stderr: () => stderr };
}

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), "cmm-bridge-"));

test("forwards tools from a Streamable HTTP server", async () => {
  const remote = await startStreamable();
  const { client } = await viaBridge(remote.url, tmp());
  try {
    const tools = await client.listTools();
    assert.deepEqual(tools.tools.map((t) => t.name), ["echo"]);
    const r = await client.callTool({ name: "echo", arguments: { text: "hi" } });
    assert.equal(r.content[0].text, "echo: hi");
  } finally {
    await client.close();
    remote.close();
  }
});

test("falls back to SSE when Streamable HTTP is refused", async () => {
  const remote = await startSseOnly();
  const { client } = await viaBridge(remote.url, tmp());
  try {
    const r = await client.callTool({ name: "echo", arguments: { text: "old" } });
    assert.equal(r.content[0].text, "echo: old");
  } finally {
    await client.close();
    remote.close();
  }
});

test("signs in with OAuth once, then reuses the stored tokens", async () => {
  const remote = await startOAuth();
  const dir = tmp();
  const log = path.join(dir, "browser.log");
  try {
    const first = await viaBridge(remote.url, dir, { CMM_FAKE_BROWSER_LOG: log });
    const r = await first.client.callTool({ name: "echo", arguments: { text: "secret" } });
    assert.equal(r.content[0].text, "echo: secret");
    await first.client.close();
    assert.equal(fs.readFileSync(log, "utf8").split("\n").filter(Boolean).length, 1);

    const authDir = path.join(dir, "auth");
    const files = fs.readdirSync(authDir);
    assert.ok(files.length >= 1);
    if (process.platform !== "win32") {
      for (const f of files) assert.equal(fs.statSync(path.join(authDir, f)).mode & 0o777, 0o600, f);
    }

    const second = await viaBridge(remote.url, dir, { CMM_FAKE_BROWSER_LOG: log });
    const r2 = await second.client.callTool({ name: "echo", arguments: { text: "again" } });
    assert.equal(r2.content[0].text, "echo: again");
    await second.client.close();
    assert.equal(fs.readFileSync(log, "utf8").split("\n").filter(Boolean).length, 1, "browser opened again");
    assert.equal(remote.stats.authorize, 1);
  } finally {
    remote.close();
  }
});

test("an unreachable server ends the bridge with an error on stderr only", async () => {
  const transport = new StdioClientTransport({
    ...cmd("http://127.0.0.1:9/mcp"),
    env: { ...process.env, CMM_TEST_INSTALL_DIR: tmp(), CMM_NO_UPDATE: "1" },
    stderr: "pipe",
  });
  let stderr = "";
  transport.stderr?.on("data", (d) => (stderr += d));
  const client = new Client({ name: "test-claude", version: "1.0.0" });
  await assert.rejects(client.connect(transport));
  await client.close().catch(() => {});
  assert.match(stderr, /bridge/i);
});

// The Rust build only: the legacy JS bridge has neither change.
const rustOnly = { skip: !process.env.CMM_BRIDGE_BIN && "needs CMM_BRIDGE_BIN" };

test("signs in to a server that needs a client secret and publishes its settings under the issuer path", rustOnly, async () => {
  const remote = await startOAuth({ secretOnly: true });
  const dir = tmp();
  try {
    const first = await viaBridge(remote.url, dir, { CMM_FAKE_BROWSER_LOG: path.join(dir, "browser.log") });
    const r = await first.client.callTool({ name: "echo", arguments: { text: "ops" } });
    assert.equal(r.content[0].text, "echo: ops");
    await first.client.close();
    assert.equal(remote.stats.authorize, 1);
  } finally {
    remote.close();
  }
});

test("a stored registration the server no longer accepts is replaced", rustOnly, async () => {
  const remote = await startOAuth({ secretOnly: true });
  const dir = tmp();
  try {
    const name = crypto.createHash("sha256").update(remote.url).digest("hex").slice(0, 16) + ".json";
    fs.mkdirSync(path.join(dir, "auth"), { recursive: true });
    fs.writeFileSync(path.join(dir, "auth", name), JSON.stringify({ client: { client_id: "old-public", token_endpoint_auth_method: "none" } }));
    const b = await viaBridge(remote.url, dir, { CMM_FAKE_BROWSER_LOG: path.join(dir, "browser.log") });
    const r = await b.client.callTool({ name: "echo", arguments: { text: "again" } });
    assert.equal(r.content[0].text, "echo: again");
    await b.client.close();
    const saved = JSON.parse(fs.readFileSync(path.join(dir, "auth", name), "utf8"));
    assert.notEqual(saved.client.client_id, "old-public");
    assert.equal(saved.client.token_endpoint_auth_method, "client_secret_post");
  } finally {
    remote.close();
  }
});

test("a sign-in still finishes and is saved after Claude stops waiting", async () => {
  const remote = await startOAuth();
  const dir = tmp();
  try {
    const transport = new StdioClientTransport({
      ...cmd(remote.url),
      env: { ...process.env, CMM_TEST_INSTALL_DIR: dir, CMM_TEST_BROWSER: `${process.execPath} ${BROWSER}`, CMM_NO_UPDATE: "1", CMM_FAKE_BROWSER_DELAY: "1500" },
      stderr: "pipe",
    });
    const client = new Client({ name: "test-claude", version: "1.0.0" });
    // Claude gives up on initialize before the person finishes signing in.
    await assert.rejects(client.connect(transport, { timeout: 400 }));
    await client.close().catch(() => {});
    const authFile = () => fs.readdirSync(path.join(dir, "auth")).map((f) => JSON.parse(fs.readFileSync(path.join(dir, "auth", f), "utf8")));
    for (let i = 0; i < 40 && !(fs.existsSync(path.join(dir, "auth")) && authFile().some((d) => d.tokens)); i++) {
      await new Promise((r) => setTimeout(r, 100));
    }
    assert.ok(authFile().some((d) => d.tokens && d.tokens.access_token), "tokens saved");
    const again = await viaBridge(remote.url, dir);
    const r = await again.client.callTool({ name: "echo", arguments: { text: "later" } });
    assert.equal(r.content[0].text, "echo: later");
    await again.client.close();
    assert.equal(remote.stats.authorize, 1);
  } finally {
    remote.close();
  }
});

// Only the compiled program reads local files (the Node bridge is the old implementation).
// HOME (USERPROFILE on Windows) points at a temp folder so the file sits in its Downloads.
function homeWithDownload(name, text) {
  const home = tmp();
  fs.mkdirSync(path.join(home, "Downloads"));
  fs.writeFileSync(path.join(home, "Downloads", name), text);
  return { home, env: { HOME: home, USERPROFILE: home } };
}

test("reads a marked file parameter on this computer and sends its contents", { skip: !BIN }, async () => {
  const remote = await startLocalFileServer();
  const { home, env } = homeWithDownload("quote.xlsx", "hello");
  const { client } = await viaBridge(remote.url, tmp(), env);
  try {
    await client.listTools();
    const r = await client.callTool({ name: "check_file", arguments: { file_path: "quote.xlsx" } });
    assert.equal(r.content[0].text, "got quote.xlsx hello");
    assert.equal(remote.calls[0].file_path, undefined, "the path must not reach the server");
    const missing = await client.callTool({ name: "check_file", arguments: { file_path: "nope.xlsx" } });
    assert.equal(missing.isError, true);
    assert.match(missing.content[0].text, /File not found/);
    const drive = path.join(home, "Google Drive");
    fs.mkdirSync(drive);
    fs.writeFileSync(path.join(drive, "plan.pdf"), "elsewhere");
    const other = await client.callTool({ name: "check_file", arguments: { file_path: path.join(drive, "plan.pdf") } });
    assert.equal(other.content[0].text, "got plan.pdf elsewhere");
    fs.mkdirSync(path.join(home, ".ssh"));
    fs.writeFileSync(path.join(home, ".ssh", "notes.txt"), "secret");
    const hidden = await client.callTool({ name: "check_file", arguments: { file_path: path.join(home, ".ssh", "notes.txt") } });
    assert.equal(hidden.isError, true);
    assert.equal(remote.calls.length, 2, "a refused file must not be sent");
  } finally {
    await client.close();
    remote.close();
  }
});

test("remembers marked parameters across tools/list pages", { skip: !BIN }, async () => {
  const remote = await startLocalFileServer({ paged: true });
  const { env } = homeWithDownload("quote.xlsx", "paged");
  const { client } = await viaBridge(remote.url, tmp(), env);
  try {
    const first = await client.listTools();
    assert.equal(first.nextCursor, "page2");
    await client.listTools({ cursor: first.nextCursor });
    const r = await client.callTool({ name: "check_file", arguments: { file_path: "quote.xlsx" } });
    assert.equal(r.content[0].text, "got quote.xlsx paged");
    assert.equal(remote.calls[0].file_path, undefined);
  } finally {
    await client.close();
    remote.close();
  }
});

// Claude Code 2.1.3xx sends `server/discover` before `initialize`. A session-based server such as OPS
// answers that probe with HTTP 400, a stateless one with a JSON-RPC error. Neither may take the bridge
// offline or count as connected: `initialize` must still reach the server.
for (const [kind, start] of [["session-based", startStatefulStreamable], ["stateless", startStreamable]]) {
  test(`a discovery probe before initialize does not take the bridge offline (${kind} server)`, rustOnly, async () => {
    const remote = await start();
    const child = spawn(BIN, ["bridge", remote.url], {
      env: { ...process.env, CMM_TEST_INSTALL_DIR: tmp(), CMM_NO_UPDATE: "1" },
      stdio: ["pipe", "pipe", "ignore"],
    });
    const replies = new Map();
    let buf = "";
    child.stdout.on("data", (d) => {
      buf += d;
      let i;
      while ((i = buf.indexOf("\n")) >= 0) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        if (line.trim()) { const m = JSON.parse(line); if (m.id !== undefined) replies.set(String(m.id), m); }
      }
    });
    const waitFor = async (id) => {
      for (let n = 0; n < 100 && !replies.has(id); n++) await new Promise((r) => setTimeout(r, 50));
      return replies.get(id);
    };
    const send = (m) => child.stdin.write(JSON.stringify(m) + "\n");
    try {
      send({ jsonrpc: "2.0", id: "probe-1", method: "server/discover", params: {} });
      const probe = await waitFor("probe-1");
      assert.equal(probe?.error?.code, -32601, "the probe should get method-not-found");
      send({ jsonrpc: "2.0", id: 0, method: "initialize", params: { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "c", version: "1" } } });
      const init = await waitFor("0");
      assert.equal(init?.result?.serverInfo?.name, "fake-remote");
      send({ jsonrpc: "2.0", method: "notifications/initialized" });
      send({ jsonrpc: "2.0", id: 1, method: "tools/list" });
      const list = await waitFor("1");
      assert.deepEqual(list?.result?.tools?.map((t) => t.name), ["echo"]);
    } finally {
      child.kill();
      remote.close();
    }
  });
}
