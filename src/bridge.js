// `bridge <url>`: Claude starts this as a stdio MCP server; every JSON-RPC message is passed
// unchanged to the remote server (Streamable HTTP, falling back to SSE) and every reply back.
import { StdioServerTransport } from "@modelcontextprotocol/sdk/server/stdio.js";
import { StreamableHTTPClientTransport, StreamableHTTPError } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { SSEClientTransport } from "@modelcontextprotocol/sdk/client/sse.js";
import { UnauthorizedError } from "@modelcontextprotocol/sdk/client/auth.js";
import { FileOAuthProvider } from "./oauth.js";
import { log } from "./util.js";

const SSE_START_TIMEOUT_MS = 15000;

// Only these answers mean "this server does not speak Streamable HTTP"; anything else is a real error.
function refusesStreamable(e) {
  return e instanceof StreamableHTTPError && [400, 404, 405].includes(e.code);
}

function withTimeout(promise, ms, what) {
  let timer;
  return Promise.race([
    promise.finally(() => clearTimeout(timer)),
    new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`${what} timed out`)), ms); }),
  ]);
}

export async function runBridge(url, { installDir, onConnected } = {}) {
  let target;
  try {
    target = new URL(url);
  } catch {
    log("bridge", "not a valid URL:", url);
    process.exit(2);
  }
  const provider = new FileOAuthProvider(target.toString(), installDir);
  const stdio = new StdioServerTransport();
  let remote = null;
  let connecting = null;
  let closing = false;
  let authInFlight = null; // finishing a browser sign-in; must outlive Claude giving up on us
  let chain = Promise.resolve(); // every message to the remote goes through here, in order

  const shutdown = async (code = 0) => {
    if (closing) return;
    closing = true;
    if (authInFlight) {
      // Claude stopped waiting, but the person may still be signing in. Finish and save the
      // tokens so the next Claude start connects without asking again.
      log("bridge", "waiting for the browser sign-in to finish before exiting");
      try { await authInFlight; log("bridge", "signed in; restart Claude to use this server"); } catch { /* gave up */ }
    }
    try { await remote?.close(); } catch { /* already closed */ }
    try { await stdio.close(); } catch { /* already closed */ }
    setTimeout(() => process.exit(code), 50).unref();
  };
  process.on("SIGTERM", () => shutdown(0));

  const replyError = (msg, message) => {
    if (closing) return;
    if (msg && msg.id !== undefined && msg.method) {
      stdio.send({ jsonrpc: "2.0", id: msg.id, error: { code: -32000, message } }).catch(() => {});
    }
  };

  function open(kind) {
    const t = kind === "sse"
      ? new SSEClientTransport(target, { authProvider: provider })
      : new StreamableHTTPClientTransport(target, { authProvider: provider });
    t.onmessage = (m) => {
      if (m && m.result && typeof m.result.protocolVersion === "string" && typeof t.setProtocolVersion === "function") {
        t.setProtocolVersion(m.result.protocolVersion);
      }
      if (!closing) stdio.send(m).catch((e) => log("bridge", "could not write to Claude:", e));
    };
    t.onerror = (e) => {
      if (closing && /abort/i.test(String(e && (e.name || e.message)))) return;
      log("bridge", `${kind} transport error:`, e);
    };
    t.onclose = () => {
      if (t === remote && !closing) {
        log("bridge", "remote server closed the connection");
        shutdown(0);
      }
    };
    return t;
  }

  // Waits for the browser, then hands the code to the transport so the tokens get saved.
  function finishSignIn(t) {
    authInFlight = provider.waitForCode().then((code) => t.finishAuth(code));
    return authInFlight.finally(() => { authInFlight = null; });
  }

  const start = (t, kind) => (kind === "sse" ? withTimeout(t.start(), SSE_START_TIMEOUT_MS, "SSE connection") : t.start());

  // Opens a transport and delivers the first message, signing in once if the server asks.
  async function deliverFirst(kind, first) {
    let t = open(kind);
    try {
      await start(t, kind);
      await t.send(first);
      return t;
    } catch (e) {
      if (!(e instanceof UnauthorizedError)) {
        await t.close().catch(() => {});
        throw e;
      }
      await finishSignIn(t);
      await t.close().catch(() => {});
      t = open(kind);
      await start(t, kind);
      await t.send(first);
      return t;
    }
  }

  async function connect(first) {
    try {
      remote = await deliverFirst("http", first);
      log("bridge", "connected over Streamable HTTP");
    } catch (httpError) {
      if (!refusesStreamable(httpError)) throw httpError;
      log("bridge", "server refused Streamable HTTP, trying SSE:", httpError);
      remote = await deliverFirst("sse", first);
      log("bridge", "connected over SSE");
    }
    onConnected?.();
  }

  async function forward(msg) {
    try {
      await remote.send(msg);
    } catch (e) {
      if (e instanceof UnauthorizedError) {
        try {
          await finishSignIn(remote);
          await remote.send(msg);
          return;
        } catch (e2) {
          log("bridge", "sign-in failed:", e2);
          replyError(msg, `Sign-in to ${target.host} failed`);
          return;
        }
      }
      log("bridge", "could not send to the remote server:", e);
      replyError(msg, `Cannot reach ${target.host}: ${e.message}`);
    }
  }

  stdio.onmessage = (msg) => {
    if (!connecting) {
      connecting = connect(msg).catch((e) => {
        log("bridge", `cannot connect to ${target.host}:`, e);
        replyError(msg, `Cannot connect to ${target.host}: ${e.message}`);
        throw e;
      });
      chain = connecting.catch(() => {});
      connecting.catch(() => setTimeout(() => shutdown(1), 200));
      return;
    }
    chain = chain.then(async () => {
      if (!remote) { replyError(msg, `Cannot connect to ${target.host}`); return; }
      await forward(msg);
    });
  };
  stdio.onclose = () => shutdown(0);
  process.stdin.on("end", () => shutdown(0));
  await stdio.start();
  log("bridge", `started for ${target.host}`);
}
