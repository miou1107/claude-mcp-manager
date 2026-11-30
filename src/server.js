// HTTP server behind the manager page. Binds to 127.0.0.1 only; every /api call needs the
// session token and a local Host header, so other sites in the browser cannot reach it.
import http from "node:http";
import UI_HTML, { LOGO_SVG } from "./generated/ui.js";
import { readProfile, addEntry, editEntry, deleteEntry, ConfigError } from "./config.js";
import { readAccount } from "./account.js";
import { APP_ID } from "./platform.js";

const MAX_BODY = 64 * 1024;

function send(res, status, obj) {
  res.writeHead(status, { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" });
  res.end(JSON.stringify(obj));
}

function readJson(req) {
  return new Promise((resolve, reject) => {
    let size = 0;
    let data = "";
    req.on("data", (c) => {
      size += c.length;
      if (size > MAX_BODY) { reject(new Error("too_large")); req.destroy(); return; }
      data += c;
    });
    req.on("end", () => {
      try { resolve(data ? JSON.parse(data) : {}); } catch { reject(new Error("bad_json")); }
    });
    req.on("error", reject);
  });
}

function localHost(host, port) {
  return host === `127.0.0.1:${port}` || host === `localhost:${port}`;
}

export function createManagerServer({ token, exe, profiles, restartClaude, onActivity = () => {} }) {
  const server = http.createServer(async (req, res) => {
    const port = server.address() && server.address().port;
    const url = new URL(req.url || "/", "http://127.0.0.1");
    if (!localHost(req.headers.host, port)) { send(res, 403, { error: "forbidden" }); return; }

    if (url.pathname === "/api/ping") { send(res, 200, { app: APP_ID }); return; }
    if (url.pathname === "/favicon.svg" && req.method === "GET") {
      res.writeHead(200, { "content-type": "image/svg+xml", "cache-control": "max-age=86400" });
      res.end(LOGO_SVG);
      return;
    }

    if (url.pathname === "/" && req.method === "GET") {
      res.writeHead(200, {
        "content-type": "text/html; charset=utf-8",
        "cache-control": "no-store",
        "content-security-policy": "default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'",
        "x-frame-options": "DENY",
      });
      res.end(UI_HTML);
      return;
    }

    if (!url.pathname.startsWith("/api/")) { res.writeHead(404).end(); return; }
    if (req.headers["x-cmm-token"] !== token) { send(res, 403, { error: "forbidden" }); return; }
    onActivity();

    const findDir = (name) => {
      const p = profiles().find((x) => x.name === name);
      if (!p) throw new ConfigError("unknown_profile");
      return p.dir;
    };

    try {
      if (url.pathname === "/api/heartbeat" && req.method === "POST") { send(res, 200, { ok: true }); return; }
      if (url.pathname === "/api/state" && req.method === "GET") {
        const list = profiles().map((p) => {
          let account = null;
          try { account = readAccount(p.dir); } catch { /* the folder name is shown instead */ }
          try {
            return { name: p.name, account, ...readProfile(p.dir, exe) };
          } catch (e) {
            return { name: p.name, account, entries: [], extensions: [], error: e.code || "unreadable" };
          }
        });
        send(res, 200, { profiles: list });
        return;
      }
      if (url.pathname === "/api/entries") {
        const body = await readJson(req);
        if (req.method === "POST") { send(res, 200, addEntry(findDir(body.profile), body, exe)); return; }
        if (req.method === "PUT") { send(res, 200, editEntry(findDir(body.profile), body.oldName, body, exe)); return; }
        if (req.method === "DELETE") { send(res, 200, deleteEntry(findDir(body.profile), body.name)); return; }
      }
      if (url.pathname === "/api/restart" && req.method === "POST") {
        send(res, 200, await restartClaude());
        return;
      }
      send(res, 404, { error: "not_found" });
    } catch (e) {
      if (e instanceof ConfigError) { send(res, 400, { error: e.code }); return; }
      send(res, 500, { error: "internal" });
    }
  });
  return server;
}
