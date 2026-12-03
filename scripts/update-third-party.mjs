// Rebuilds docs/catalog/third-party.json, the third-party list the manager page shows, from the
// open-source list of remote MCP servers (awesome-remote-mcp-servers, MIT). Keeps only servers a
// person can actually use from the manager:
//   - it answers over Streamable HTTP (the bridge does not speak the older SSE transport), and
//   - it needs no sign-in, or its sign-in server lets any program register (dynamic client
//     registration) and accepts this one.
// The registration is tried once, for servers not already in the list. Categories, Chinese text,
// address fixes, extra entries and exclusions live in scripts/third-party-overrides.json.
//
// Run: node scripts/update-third-party.mjs        (CI runs it weekly)
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const OUT = path.join(ROOT, "docs/catalog/third-party.json");
const OVERRIDES = JSON.parse(fs.readFileSync(path.join(ROOT, "scripts/third-party-overrides.json"), "utf8"));
const SOURCE = "https://raw.githubusercontent.com/jaw9c/awesome-remote-mcp-servers/main/README.md";
const TIMEOUT = 12000;

const previous = fs.existsSync(OUT) ? JSON.parse(fs.readFileSync(OUT, "utf8")).items || [] : [];
const known = new Set(previous.map((i) => i.url));

async function request(url, opt = {}) {
  const c = new AbortController();
  const t = setTimeout(() => c.abort(), TIMEOUT);
  try { return await fetch(url, { ...opt, signal: c.signal }); } finally { clearTimeout(t); }
}
async function json(url) {
  try { const r = await request(url, { headers: { accept: "application/json" } }); return r.ok ? await r.json() : null; } catch { return null; }
}

const INIT = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize",
  params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "claude-mcp-manager-list-check", version: "1" } } });

// "open", "signin" (with the response), or null when the address does not answer as MCP.
async function probe(url) {
  let r;
  try {
    r = await request(url, { method: "POST", headers: { "content-type": "application/json", accept: "application/json, text/event-stream" }, body: INIT });
  } catch { return null; }
  if (r.ok) {
    const type = r.headers.get("content-type") || "";
    return type.includes("json") || type.includes("event-stream") ? { kind: "open" } : null;
  }
  return r.status === 401 ? { kind: "signin", resp: r } : null;
}

async function signInServer(url, resp) {
  const m = (resp.headers.get("www-authenticate") || "").match(/resource_metadata="?([^",\s]+)/);
  const u = new URL(url);
  const prm = (m && await json(m[1])) || await json(u.origin + "/.well-known/oauth-protected-resource" + u.pathname) || await json(u.origin + "/.well-known/oauth-protected-resource");
  const base = new URL(prm?.authorization_servers?.[0] || u.origin);
  const p = base.pathname.replace(/\/$/, "");
  for (const wk of ["/.well-known/oauth-authorization-server", "/.well-known/openid-configuration"]) {
    for (const cand of [base.origin + wk + p, base.origin + wk, base.href.replace(/\/$/, "") + wk]) {
      const meta = await json(cand);
      if (meta?.authorization_endpoint) return meta;
    }
  }
  return null;
}

// Registers the way the app does on first sign-in; some servers only accept programs they know.
async function acceptsUs(meta) {
  const methods = meta.token_endpoint_auth_methods_supported || [];
  const method = methods.includes("none") ? "none" : methods.includes("client_secret_post") ? "client_secret_post" : methods[0] || "none";
  try {
    const r = await request(meta.registration_endpoint, { method: "POST", headers: { "content-type": "application/json" },
      body: JSON.stringify({ client_name: "Claude MCP Manager", redirect_uris: ["http://127.0.0.1:33400/callback"],
        grant_types: ["authorization_code", "refresh_token"], response_types: ["code"], token_endpoint_auth_method: method }) });
    return r.ok;
  } catch { return false; }
}

// The address to offer, or null. An /sse address is tried as /mcp, the usual Streamable HTTP path.
async function usable(item) {
  const urls = [item.url];
  if (/\/sse\/?$/.test(item.url)) urls.unshift(item.url.replace(/\/sse\/?$/, "/mcp"));
  for (const url of urls) {
    if (/\/sse\/?$/.test(url)) continue;
    const p = await probe(url);
    if (!p) continue;
    if (p.kind === "open") return { url, needsSignIn: false };
    const meta = await signInServer(url, p.resp);
    if (!meta?.registration_endpoint) return null;
    if (!known.has(url) && !(await acceptsUs(meta))) return null;
    return { url, needsSignIn: true };
  }
  return null;
}

function parse(md) {
  return md.split("\n").filter((l) => /^\| /.test(l) && !/^\| Name|^\|-/.test(l))
    .map((l) => l.split("|").map((s) => s.trim()))
    .map((c) => ({ name: c[1], category: c[2], url: (c[3].match(/https:\/\/[^`\s]+/) || [""])[0] }))
    .filter((i) => i.name && i.url);
}

function categoryOf(item) {
  const o = OVERRIDES.servers[item.name] || {};
  if (o.category) return o.category;
  const c = (item.category || "").toLowerCase();
  for (const [key, words] of Object.entries(OVERRIDES.categories)) if (words.includes(c)) return key;
  return "other";
}

async function main() {
  const md = await (await request(SOURCE)).text();
  const source = parse(md).filter((i) => !OVERRIDES.exclude.includes(i.name));
  const seen = new Set();
  const items = [];
  const results = await Promise.all(source.map(async (i) => {
    const fixed = OVERRIDES.servers[i.name]?.url;
    return [i, await usable(fixed ? { ...i, url: fixed } : i)];
  }));
  for (const [i, ok] of results) {
    if (!ok || seen.has(ok.url)) continue;
    seen.add(ok.url);
    const o = OVERRIDES.servers[i.name] || {};
    items.push({ id: i.name, name: i.name, url: ok.url, category: categoryOf(i), needsSignIn: ok.needsSignIn,
      ...(o.docs ? { docs: o.docs } : {}),
      desc: { zh: o.zh || "", en: o.en || i.category } });
  }
  for (const extra of OVERRIDES.extra) if (!seen.has(extra.url)) items.push(extra);
  const order = Object.keys(OVERRIDES.categories).concat("other");
  items.sort((a, b) => order.indexOf(a.category) - order.indexOf(b.category) || a.name.localeCompare(b.name));
  fs.mkdirSync(path.dirname(OUT), { recursive: true });
  const before = fs.existsSync(OUT) ? fs.readFileSync(OUT, "utf8") : "";
  const body = { source: SOURCE.replace("raw.githubusercontent.com", "github.com").replace("/main/README.md", ""), items };
  const text = JSON.stringify(body, null, 1) + "\n";
  if (text !== before) fs.writeFileSync(OUT, text);
  const dropped = previous.filter((p) => !items.some((i) => i.url === p.url)).map((p) => p.name);
  const added = items.filter((i) => !known.has(i.url)).map((i) => i.name);
  console.log(`${items.length} servers; added: ${added.join(", ") || "none"}; dropped: ${dropped.join(", ") || "none"}`);
  const noZh = items.filter((i) => !i.desc.zh).map((i) => i.name);
  if (noZh.length) console.log(`no Chinese description yet: ${noZh.join(", ")}`);
}

await main();
