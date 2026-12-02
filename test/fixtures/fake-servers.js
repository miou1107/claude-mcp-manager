// Small remote MCP servers for bridge tests: Streamable HTTP, SSE only, and Streamable HTTP behind OAuth.
import http from "node:http";
import crypto from "node:crypto";
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/streamableHttp.js";
import { SSEServerTransport } from "@modelcontextprotocol/sdk/server/sse.js";
import { z } from "zod";

function mcp() {
  const server = new McpServer({ name: "fake-remote", version: "1.0.0" });
  server.registerTool("echo", { description: "Echo text", inputSchema: { text: z.string() } },
    async ({ text }) => ({ content: [{ type: "text", text: `echo: ${text}` }] }));
  return server;
}

function readBody(req) {
  return new Promise((resolve) => {
    let data = "";
    req.on("data", (c) => (data += c));
    req.on("end", () => resolve(data));
  });
}

function listen(server) {
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve(server.address().port)));
}

async function streamable(req, res) {
  const body = await readBody(req);
  const transport = new StreamableHTTPServerTransport({ sessionIdGenerator: undefined, enableJsonResponse: true });
  const server = mcp();
  res.on("close", () => { transport.close(); server.close(); });
  await server.connect(transport);
  await transport.handleRequest(req, res, body ? JSON.parse(body) : undefined);
}

export async function startStreamable() {
  const srv = http.createServer((req, res) => {
    if (req.url.startsWith("/mcp") && req.method === "POST") return streamable(req, res);
    res.writeHead(405).end();
  });
  const port = await listen(srv);
  return { url: `http://127.0.0.1:${port}/mcp`, close: () => srv.close() };
}

// Streamable HTTP that keeps a session, like OPS: any request other than initialize that arrives
// without a session id is refused with HTTP 400.
export async function startStatefulStreamable() {
  const sessions = new Map();
  const srv = http.createServer(async (req, res) => {
    if (!(req.url.startsWith("/mcp") && req.method === "POST")) return res.writeHead(405).end();
    const body = await readBody(req);
    const msg = body ? JSON.parse(body) : undefined;
    const sid = req.headers["mcp-session-id"];
    let t = sid && sessions.get(sid);
    if (!t && msg?.method !== "initialize") {
      return res.writeHead(400, { "content-type": "application/json" })
        .end(JSON.stringify({ jsonrpc: "2.0", id: null, error: { code: -32600, message: "Bad Request: Missing session ID" } }));
    }
    if (!t) {
      t = new StreamableHTTPServerTransport({
        sessionIdGenerator: () => crypto.randomUUID(),
        enableJsonResponse: true,
        onsessioninitialized: (id) => sessions.set(id, t),
      });
      await mcp().connect(t);
    }
    await t.handleRequest(req, res, msg);
  });
  const port = await listen(srv);
  return { url: `http://127.0.0.1:${port}/mcp`, close: () => { srv.closeAllConnections(); srv.close(); } };
}

export async function startSseOnly() {
  const sessions = new Map();
  const srv = http.createServer(async (req, res) => {
    const u = new URL(req.url, "http://x");
    if (u.pathname === "/sse" && req.method === "GET") {
      const transport = new SSEServerTransport("/messages", res);
      sessions.set(transport.sessionId, transport);
      await mcp().connect(transport);
      return;
    }
    if (u.pathname === "/messages" && req.method === "POST") {
      const t = sessions.get(u.searchParams.get("sessionId"));
      if (!t) return res.writeHead(404).end();
      return t.handlePostMessage(req, res);
    }
    res.writeHead(404).end();
  });
  const port = await listen(srv);
  return { url: `http://127.0.0.1:${port}/sse`, close: () => { srv.closeAllConnections(); srv.close(); } };
}

// Minimal OAuth 2.1 authorization server + protected MCP endpoint.
// secretOnly: the server works like OPS staging. Its issuer has a path (/mcp-oauth), its settings are
// only at /.well-known/oauth-authorization-server/mcp-oauth (RFC 8414), and clients must register
// with a secret and send it when they exchange the code.
export async function startOAuth({ secretOnly = false } = {}) {
  const codes = new Map();
  const tokens = new Set();
  const secrets = new Map();
  const stats = { authorize: 0, token: 0 };
  let base = "";
  let as = "";
  const json = (res, status, obj) => res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(obj));
  const srv = http.createServer(async (req, res) => {
    const u = new URL(req.url, "http://x");
    const p = u.pathname.startsWith(as.slice(base.length)) ? u.pathname.slice(as.length - base.length) : u.pathname;
    if (u.pathname.startsWith("/.well-known/oauth-protected-resource")) {
      return json(res, 200, { resource: `${base}/mcp`, authorization_servers: [as] });
    }
    const settingsHere = secretOnly
      ? u.pathname === "/.well-known/oauth-authorization-server/mcp-oauth"
      : u.pathname.startsWith("/.well-known/oauth-authorization-server");
    if (settingsHere) {
      return json(res, 200, {
        issuer: as,
        authorization_endpoint: `${as}/authorize`,
        token_endpoint: `${as}/token`,
        registration_endpoint: `${as}/register`,
        response_types_supported: ["code"],
        code_challenge_methods_supported: ["S256"],
        grant_types_supported: ["authorization_code", "refresh_token"],
        token_endpoint_auth_methods_supported: secretOnly ? ["client_secret_post", "client_secret_basic"] : ["none"],
      });
    }
    if (p === "/register" && req.method === "POST") {
      const meta = JSON.parse(await readBody(req));
      const client = { ...meta, client_id: crypto.randomUUID(), client_id_issued_at: Math.floor(Date.now() / 1000) };
      if (secretOnly) {
        if (meta.token_endpoint_auth_method === "none") return json(res, 400, { error: "invalid_client_metadata" });
        client.client_secret = crypto.randomUUID();
        secrets.set(client.client_id, client.client_secret);
      }
      return json(res, 201, client);
    }
    if (p === "/authorize") {
      stats.authorize++;
      const code = crypto.randomUUID();
      codes.set(code, u.searchParams.get("code_challenge"));
      const back = new URL(u.searchParams.get("redirect_uri"));
      back.searchParams.set("code", code);
      if (u.searchParams.get("state")) back.searchParams.set("state", u.searchParams.get("state"));
      return res.writeHead(302, { location: back.toString() }).end();
    }
    if (p === "/token" && req.method === "POST") {
      stats.token++;
      const form = new URLSearchParams(await readBody(req));
      if (secretOnly && secrets.get(form.get("client_id")) !== form.get("client_secret")) {
        return json(res, 401, { error: "invalid_client" });
      }
      if (form.get("grant_type") === "authorization_code") {
        const challenge = codes.get(form.get("code"));
        const expected = crypto.createHash("sha256").update(form.get("code_verifier") || "").digest("base64url");
        if (!challenge || challenge !== expected) return json(res, 400, { error: "invalid_grant" });
        codes.delete(form.get("code"));
      }
      const access = crypto.randomUUID();
      tokens.add(access);
      return json(res, 200, { access_token: access, token_type: "Bearer", expires_in: 3600, refresh_token: crypto.randomUUID() });
    }
    if (u.pathname === "/mcp") {
      const auth = req.headers.authorization || "";
      if (!tokens.has(auth.replace(/^Bearer /, ""))) {
        return res.writeHead(401, {
          "WWW-Authenticate": `Bearer resource_metadata="${base}/.well-known/oauth-protected-resource/mcp"`,
        }).end();
      }
      if (req.method === "POST") return streamable(req, res);
      return res.writeHead(405).end();
    }
    res.writeHead(404).end();
  });
  const port = await listen(srv);
  base = `http://127.0.0.1:${port}`;
  as = secretOnly ? `${base}/mcp-oauth` : base;
  return { url: `${base}/mcp`, stats, forgetTokens: () => tokens.clear(), close: () => srv.close() };
}

// A raw JSON-RPC MCP server whose tool marks a parameter with "x-local-file", so the bridge reads
// the file on this computer and sends its contents. Records the arguments each call received.
export async function startLocalFileServer({ paged = false } = {}) {
  const calls = [];
  const srv = http.createServer(async (req, res) => {
    if (!(req.url.startsWith("/mcp") && req.method === "POST")) return res.writeHead(405).end();
    const msg = JSON.parse((await readBody(req)) || "{}");
    const reply = (result) => res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result }));
    if (msg.id === undefined) return res.writeHead(202).end();
    if (msg.method === "initialize") {
      return reply({ protocolVersion: msg.params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "fake-files", version: "1.0.0" } });
    }
    if (msg.method === "tools/list") {
      const checkFile = {
        name: "check_file",
        description: "Check a file",
        inputSchema: { type: "object", properties: { file_path: { type: "string", "x-local-file": true }, file: { type: "object" } } },
      };
      const echo = { name: "echo", description: "Echo", inputSchema: { type: "object", properties: { text: { type: "string" } } } };
      if (!paged) return reply({ tools: [checkFile, echo] });
      // Two pages: the marked tool on the first, so a second page must not make the bridge forget it.
      return msg.params?.cursor ? reply({ tools: [echo] }) : reply({ tools: [checkFile], nextCursor: "page2" });
    }
    if (msg.method === "tools/call") {
      const args = msg.params.arguments || {};
      calls.push(args);
      const f = args.file;
      const text = f ? `got ${f.name} ${Buffer.from(f.content_base64, "base64").toString()}` : "no file";
      return reply({ content: [{ type: "text", text }] });
    }
    return reply({});
  });
  const port = await listen(srv);
  return { url: `http://127.0.0.1:${port}/mcp`, calls, close: () => srv.close() };
}
