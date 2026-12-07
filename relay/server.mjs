// Problem-report relay. The manager page posts a report here; the relay files it as a GitHub issue
// with the maintainer's token, so the token never ships inside the app. No dependencies: Node 18+.
//
// Environment:
//   GITHUB_TOKEN  fine-grained token on REPO with Issues: read and write (required) and
//                 Contents: read and write (to store screenshots; without it the issue says so)
//   REPO          owner/name of the repository that receives the issues (required)
//   ASSIGNEES     GitHub logins the issues are assigned to, comma-separated; default the owner of REPO
//   PORT          listen port, default 8787
//   HOST          listen address, default 127.0.0.1 (the container sets 0.0.0.0)
//   TRUST_PROXY   "1" when a reverse proxy sets X-Forwarded-For
//   PER_IP_HOUR   reports one address may send per hour, default 5
//   PER_DAY       reports accepted per day in total, default 100
//   SHOT_MB_PER_DAY  megabytes of screenshots stored per day in total, default 200
//   DATA_DIR      folder for the install count (installs.json), default ./data
//   STATS_KEY     secret for GET /stats?key=…; without it the count page does not exist
//   PING_PER_IP_HOUR  pings one address may send per hour, default 30
//   MAX_INSTALLS  computers the count keeps at most, default 50000
//   NEW_INSTALLS_PER_DAY  new computers the count takes in one day, default 2000
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";

// Up to 3 screenshots of 4 MB each arrive as base64, beside a report of at most a few hundred KB.
const MAX_BODY = 19 * 1024 * 1024;
const MAX_SHOTS = 3;
const MAX_SHOT_BYTES = 4 * 1024 * 1024;
// GitHub refuses issue bodies over 65,536 characters; keep a margin for the headings.
const MAX_ISSUE_BODY = 60_000;
// A setting that is missing or not a positive number falls back to its default, so a typo never
// turns a limit off.
const num = (name, dflt) => { const n = Number(process.env[name]); return Number.isFinite(n) && n > 0 ? n : dflt; };
const PORT = Number(process.env.PORT || 8787);
const HOST = process.env.HOST || "127.0.0.1";
const PER_IP_HOUR = num("PER_IP_HOUR", 5);
const PER_DAY = num("PER_DAY", 100);
const SHOT_BYTES_PER_DAY = num("SHOT_MB_PER_DAY", 200) * 1024 * 1024;
// Reports read at the same time: each can hold up to 19 MB while it is parsed.
const MAX_IN_FLIGHT = 3;
let inFlight = 0;

const hits = new Map(); // ip -> timestamps in the last hour
let day = { start: Date.now(), count: 0, shotBytes: 0 };

export function allow(ip, now = Date.now()) {
  if (now - day.start >= 86_400_000) day = { start: now, count: 0, shotBytes: 0 };
  if (day.count >= PER_DAY) return false;
  const recent = (hits.get(ip) || []).filter((t) => now - t < 3_600_000);
  if (recent.length >= PER_IP_HOUR) { hits.set(ip, recent); return false; }
  recent.push(now);
  hits.set(ip, recent);
  day.count += 1;
  return true;
}

export function resetLimits() { hits.clear(); pingHits.clear(); day = { start: Date.now(), count: 0, shotBytes: 0 }; inFlight = 0; }

// ---- Anonymous install count ----
// Each manager sends a random install ID once a day. Only a hash of the ID is kept, with the first
// and last day it was seen, its version and its OS. No IP address is stored.
const PING_PER_IP_HOUR = num("PING_PER_IP_HOUR", 30);
const MAX_INSTALLS = num("MAX_INSTALLS", 50_000);
const NEW_PER_DAY = num("NEW_INSTALLS_PER_DAY", 2_000); // new computers the count takes in one day
const KEEP_DAYS = 90; // when the count is full, computers not seen for this long make room
const MAX_PING_BODY = 2048;
const pingHits = new Map(); // ip -> timestamps in the last hour; kept in memory only
const ID_RE = /^[0-9a-f]{32}$/;
const dayOf = (ms) => new Date(ms).toISOString().slice(0, 10);

// IPv6 users get a whole /64 from their provider, so the limit applies to the /64, not one address.
export function pingSource(ip) {
  const a = String(ip || "");
  if (!a.includes(":") || a.includes(".")) return a;
  const full = a.includes("::")
    ? (() => { const [h, t] = a.split("::"); const hs = h ? h.split(":") : [], ts = t ? t.split(":") : []; return [...hs, ...Array(8 - hs.length - ts.length).fill("0"), ...ts]; })()
    : a.split(":");
  return full.slice(0, 4).map((g) => g.toLowerCase().replace(/^0+(?=.)/, "")).join(":") + "::/64";
}

let lastSweep = 0;
export function allowPing(ip, now = Date.now()) {
  // Forget addresses with nothing in the last hour, so the table cannot grow without end.
  if (now - lastSweep > 600_000 || pingHits.size > 20_000) {
    lastSweep = now;
    for (const [k, ts] of pingHits) if (!ts.some((t) => now - t < 3_600_000)) pingHits.delete(k);
    if (pingHits.size > 20_000) pingHits.clear();
  }
  ip = pingSource(ip);
  const recent = (pingHits.get(ip) || []).filter((t) => now - t < 3_600_000);
  if (recent.length >= PING_PER_IP_HOUR) { pingHits.set(ip, recent); return false; }
  recent.push(now);
  pingHits.set(ip, recent);
  return true;
}

export function makeStore(dir, max = MAX_INSTALLS, newPerDay = NEW_PER_DAY) {
  const file = path.join(dir, "installs.json");
  let installs = {};
  let text = null;
  try { text = fs.readFileSync(file, "utf8"); } catch { /* no count yet */ }
  if (text !== null) {
    try {
      const data = JSON.parse(text);
      if (!data || typeof data.installs !== "object" || !data.installs || Array.isArray(data.installs)) throw new Error("no installs");
      for (const [k, r] of Object.entries(data.installs)) {
        if (r && typeof r.last === "string" && typeof r.first === "string") installs[k] = r;
      }
    } catch (e) {
      // Keep the unreadable file beside the new one instead of writing over it.
      const aside = `${file}.bad-${Date.now()}`;
      try { fs.renameSync(file, aside); } catch { /* ignore */ }
      console.error(`count file unreadable (${e.message}); kept as ${aside}`);
    }
  }
  let today = { day: "", added: 0 };
  let timer = null;
  const save = () => {
    if (timer) { clearTimeout(timer); timer = null; }
    fs.mkdirSync(dir, { recursive: true });
    const tmp = `${file}.${process.pid}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify({ version: 1, installs }));
    fs.renameSync(tmp, file);
  };
  const later = () => {
    if (timer) return;
    timer = setTimeout(() => { try { save(); } catch (e) { console.error("count not saved:", e.message); } }, 2000);
    timer.unref?.();
  };
  return {
    // true when the ping was recorded; false for a bad ID or a new computer past the limit.
    ping(id, version, osName, now = Date.now()) {
      if (typeof id !== "string" || !ID_RE.test(id)) return false;
      const key = crypto.createHash("sha256").update(id).digest("hex");
      const d0 = dayOf(now);
      if (!installs[key]) {
        if (today.day !== d0) today = { day: d0, added: 0 };
        if (today.added >= newPerDay) return false;
        if (Object.keys(installs).length >= max) {
          const old = dayOf(now - KEEP_DAYS * 86_400_000);
          for (const [k, r] of Object.entries(installs)) if (r.last < old) delete installs[k];
          if (Object.keys(installs).length >= max) return false;
        }
        today.added += 1;
      }
      const v = /^[0-9A-Za-z.+-]{1,20}$/.test(String(version ?? "")) ? String(version) : "unknown";
      const o = ["macos", "windows", "linux"].includes(osName) ? osName : "other";
      const d = dayOf(now);
      installs[key] = { first: installs[key]?.first || d, last: d, v, os: o };
      later();
      return true;
    },
    stats(now = Date.now()) {
      const since = dayOf(now - 6 * 86_400_000);
      const out = { ever: 0, last7: 0, byOs: {}, byVersion: {}, last7ByOs: {}, last7ByVersion: {} };
      const add = (m, k) => { m[k] = (m[k] || 0) + 1; };
      for (const r of Object.values(installs)) {
        out.ever += 1;
        add(out.byOs, r.os);
        add(out.byVersion, r.v);
        if (r.last >= since) {
          out.last7 += 1;
          add(out.last7ByOs, r.os);
          add(out.last7ByVersion, r.v);
        }
      }
      return out;
    },
    save,
  };
}

let defaultCounts = null;
const countsStore = () => (defaultCounts ??= makeStore(process.env.DATA_DIR || "./data"));

const esc = (v) => String(v).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
function statsPage(st, now = Date.now()) {
  const rows = (all, recent) => {
    const keys = [...new Set([...Object.keys(all), ...Object.keys(recent)])].sort((a, b) => (all[b] || 0) - (all[a] || 0) || a.localeCompare(b));
    return keys.map((k) => `<tr><td>${esc(k)}</td><td>${all[k] || 0}</td><td>${recent[k] || 0}</td></tr>`).join("") || `<tr><td colspan="3">—</td></tr>`;
  };
  const taipei = new Date(now + 8 * 3_600_000).toISOString().slice(0, 16).replace("T", " ");
  return `<!doctype html><html lang="zh-Hant"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="robots" content="noindex"><title>MCP 管理工具安裝數</title>
<style>body{font:15px/1.6 system-ui,-apple-system,"PingFang TC","Microsoft JhengHei",sans-serif;max-width:640px;margin:0 auto;padding:24px 16px;color:#1b1f24;background:#f6f7f9}
.n{display:flex;gap:16px;flex-wrap:wrap}.c{flex:1;min-width:200px;background:#fff;border:1px solid #dde1e7;border-radius:10px;padding:16px}
.c b{display:block;font-size:34px}table{width:100%;border-collapse:collapse;background:#fff;margin:8px 0 24px}td,th{border:1px solid #dde1e7;padding:6px 10px;text-align:left}
small{color:#5b6470}</style></head><body>
<h1>MCP 管理工具安裝數</h1>
<div class="n"><div class="c">累計安裝電腦數<b>${st.ever}</b></div><div class="c">最近 7 天開啟的電腦數<b>${st.last7}</b></div></div>
<h2>作業系統分布</h2><table><tr><th>作業系統</th><th>累計</th><th>最近 7 天</th></tr>${rows(st.byOs, st.last7ByOs)}</table>
<h2>版本分布</h2><table><tr><th>版本</th><th>累計</th><th>最近 7 天</th></tr>${rows(st.byVersion, st.last7ByVersion)}</table>
<small>更新時間 ${esc(taipei)}（台北時間）</small></body></html>`;
}

function sameKey(a, b) {
  const h = (s) => crypto.createHash("sha256").update(String(s)).digest();
  return crypto.timingSafeEqual(h(a), h(b));
}

// Screenshots stay in the repository's history for good, so the bytes stored per day are capped.
function shotRoom(bytes) {
  if (day.shotBytes + bytes > SHOT_BYTES_PER_DAY) return false;
  day.shotBytes += bytes;
  return true;
}

const str = (v, max = 200) => String(v ?? "").slice(0, max);
// Text from the report goes inside fenced blocks; a run of backticks in it must not close the fence.
const fence = (text) => {
  const longest = Math.max(2, ...(String(text).match(/`+/g) || []).map((m) => m.length));
  const f = "`".repeat(longest + 1);
  return `${f}\n${text}\n${f}`;
};
// Names in the table come from the reporter's computer: they must not break the row, add links or
// formatting, or notify anyone with an @mention.
const cell = (v, max) =>
  str(v, max)
    .replace(/[\r\n]+/g, " ")
    .replace(/[\\|`*_[\]<>#]/g, (c) => `\\${c}`)
    .replace(/@/g, "@​");

// Self-check results as one table row per check, so the failing server stands out.
function checkRows(checks) {
  const rows = [];
  if (!checks || typeof checks !== "object") return rows;
  for (const [profile, list] of Object.entries(checks).slice(0, 20)) {
    for (const c of Array.isArray(list) ? list.slice(0, 50) : []) {
      rows.push(`| ${cell(profile, 60)} | ${cell(c.name, 80)} | ${cell(c.state || (c.ok ? "ok" : "error"), 20)} | ${cell(c.status, 200)} |`);
    }
  }
  return rows;
}

// Who the issue is assigned to: ASSIGNEES (comma-separated GitHub logins), or else the owner of REPO.
export function assignees(env = process.env) {
  const list = String(env.ASSIGNEES || String(env.REPO || "").split("/")[0] || "")
    .split(",")
    .map((s) => s.trim())
    .filter((s) => /^[A-Za-z0-9-]{1,39}$/.test(s));
  return list.slice(0, 10);
}

// The image type, read from the file's first bytes rather than from what the report claims.
function imageType(buf) {
  if (buf.length >= 8 && buf.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))) return "png";
  if (buf.length >= 3 && buf[0] === 0xff && buf[1] === 0xd8 && buf[2] === 0xff) return "jpeg";
  const head = buf.subarray(0, 12).toString("latin1");
  if (head.startsWith("GIF87a") || head.startsWith("GIF89a")) return "gif";
  if (head.startsWith("RIFF") && head.slice(8, 12) === "WEBP") return "webp";
  return null;
}

// Checks the report's screenshots and returns them as { type, bytes }; throws "bad_screenshot" when
// there are more than 3, or one is not a PNG, JPEG, GIF or WebP of at most 4 MB.
export function screenshotsOf(r) {
  const list = r.screenshots ?? [];
  if (!Array.isArray(list) || list.length > MAX_SHOTS) throw new Error("bad_screenshot");
  return list.map((s) => {
    const data = typeof s?.data === "string" ? s.data : "";
    if (!/^[A-Za-z0-9+/]*={0,2}$/.test(data)) throw new Error("bad_screenshot");
    const bytes = Buffer.from(data, "base64");
    const type = imageType(bytes);
    if (!bytes.length || bytes.length > MAX_SHOT_BYTES || !type) throw new Error("bad_screenshot");
    return { type, bytes };
  });
}

const details = (summary, text) => ["<details><summary>" + summary + "</summary>", "", fence(text), "", "</details>"].join("\n");

// shots: one entry per screenshot, { url } when it was stored or { error } when it was not.
export function issueFor(r, env = process.env, shots = []) {
  const app = r.app || {};
  const message = str(r.message, 4000).trim();
  // The description is optional; a report without one still carries the checks and the log.
  // Zero-width characters alone would leave the title ending in nothing visible.
  const firstLine = message.split("\n")[0].slice(0, 60).replace(/[\u200B-\u200D\u2060\uFEFF]/g, "").trim() || "(no description)";
  const title = `[Report] v${str(app.version, 20)} ${str(app.os, 20)}: ${firstLine}`;
  const profiles = Array.isArray(r.profiles) ? r.profiles.slice(0, 20) : [];
  const rows = profiles.map((p) => {
    const entries = Array.isArray(p.entries)
      ? p.entries.slice(0, 50).map((e) => `${cell(e.name, 80)} (${cell(e.type, 10)}${e.key ? ", Key: " + cell(e.key, 40) : ""})`).join(", ") || "none"
      : `cannot read config: ${cell(p.error, 40)}`;
    return `| ${cell(p.name, 60)} | ${cell(p.accountDomain, 80) || "not signed in"} | ${entries} |`;
  });
  const checks = checkRows(r.checks);
  // The address the person typed in the form, unchecked; the fence keeps it from being read as markup.
  const email = typeof r.reporterEmail === "string" ? r.reporterEmail.slice(0, 254).trim() : "";
  const head = [
    "## What the user wrote",
    fence(message || "(empty)"),
    ...(email ? ["## Reporter email", fence(email)] : []),
    ...(shots.length
      ? ["## Screenshots", ...shots.map((s, i) => (s.url ? `![Screenshot ${i + 1}](${s.url})` : `- Screenshot ${i + 1} not stored: ${cell(s.error, 200)}`))]
      : []),
    "## Environment",
    `- App version: v${str(app.version, 20)}`,
    `- OS: ${str(app.os, 20)} ${str(app.osVersion, 40)} (${str(app.arch, 20)})`,
    `- Reported at: ${str(r.reportedAt, 40) || "unknown"} (UTC)`,
    "## Installed MCP servers",
    "| Claude profile | Account domain | MCP servers |",
    "|---|---|---|",
    ...(rows.length ? rows : ["| none | | |"]),
    "## Self-check",
    "| Claude profile | Check | State | Detail |",
    "|---|---|---|---|",
    ...(checks.length ? checks : ["| none | | | |"]),
  ].join("\n");
  // The logs are the only parts that can be long; each keeps its newest lines and drops the oldest.
  const claudeLogs = (Array.isArray(r.claudeLogs) ? r.claudeLogs.slice(0, 30) : [])
    .map((l) => ({ label: `${str(l.profile, 60)} / ${str(l.server, 80)}`, text: String(l.log ?? "") }));
  const log = String(r.log ?? "");
  const wrapper = 400 + claudeLogs.length * 200;
  let room = Math.max(0, MAX_ISSUE_BODY - head.length - wrapper);
  const claudeTotal = claudeLogs.reduce((n, l) => n + l.text.length, 0);
  // Split the room by size: the manager log gets at least half when both are long.
  const claudeRoom = Math.min(claudeTotal, Math.max(room - log.length, Math.floor(room / 2)));
  const logRoom = room - claudeRoom;
  const keep = (text, max) => (text.length > max ? text.slice(text.length - max) : text);
  const parts = [head, "## Logs", details("Manager and bridge log (newest last)", keep(log, logRoom) || "(empty)")];
  let left = claudeRoom;
  for (const l of claudeLogs) {
    const share = Math.floor(left / Math.max(1, claudeLogs.length - claudeLogs.indexOf(l)));
    const text = keep(l.text, share);
    left -= text.length;
    parts.push(details(`Claude's log for ${cell(l.label, 150)} (newest last)`, text || "(empty)"));
  }
  return { title, body: parts.join("\n"), labels: ["user-report"], assignees: assignees(env) };
}

async function fileIssue(issue) {
  const res = await fetch(`https://api.github.com/repos/${process.env.REPO}/issues`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${process.env.GITHUB_TOKEN}`,
      accept: "application/vnd.github+json",
      "content-type": "application/json",
      "user-agent": "claude-mcp-manager-relay",
    },
    body: JSON.stringify(issue),
    signal: AbortSignal.timeout(25_000),
  });
  if (!res.ok) throw new Error(`github ${res.status}`);
}

// Stores one screenshot in REPO under screenshots/<date>/ and returns the link the issue shows.
async function storeScreenshot(shot, n, now = new Date()) {
  const date = now.toISOString().slice(0, 10);
  const time = now.toISOString().slice(11, 19).replace(/:/g, "");
  const rand = Math.random().toString(36).slice(2, 8);
  const path = `screenshots/${date}/${time}-${rand}-${n}.${shot.type === "jpeg" ? "jpg" : shot.type}`;
  const res = await fetch(`https://api.github.com/repos/${process.env.REPO}/contents/${path}`, {
    method: "PUT",
    headers: {
      authorization: `Bearer ${process.env.GITHUB_TOKEN}`,
      accept: "application/vnd.github+json",
      "content-type": "application/json",
      "user-agent": "claude-mcp-manager-relay",
    },
    body: JSON.stringify({ message: `Screenshot for a problem report (${date})`, content: shot.bytes.toString("base64") }),
    signal: AbortSignal.timeout(25_000),
  });
  if (!res.ok) {
    const hint = res.status === 403 || res.status === 404 ? " (the relay token needs Contents: read and write)" : "";
    throw new Error(`GitHub answered ${res.status}${hint}`);
  }
  const data = await res.json();
  // ?raw=true makes GitHub show the image itself to people who can read the private repository.
  return `${data.content.html_url}?raw=true`;
}

function send(res, status, obj) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(obj));
}

function ping(req, res, ip, counts) {
  if (Number(req.headers["content-length"] || 0) > MAX_PING_BODY) { send(res, 413, { error: "too_large" }); return req.destroy(); }
  if (!allowPing(ip)) return send(res, 429, { error: "too_many" });
  let size = 0;
  const chunks = [];
  let aborted = false;
  req.on("data", (c) => {
    if (aborted) return;
    size += c.length;
    if (size > MAX_PING_BODY) { aborted = true; send(res, 413, { error: "too_large" }); req.destroy(); }
    else chunks.push(c);
  });
  req.on("end", () => {
    if (aborted) return;
    let body;
    try { body = JSON.parse(Buffer.concat(chunks).toString("utf8")); } catch { return send(res, 400, { error: "bad_json" }); }
    if (!body || typeof body.id !== "string" || !ID_RE.test(body.id)) return send(res, 400, { error: "bad_id" });
    counts.ping(body.id, body.version, body.os);
    send(res, 200, { ok: true });
  });
}

export function handler(file = fileIssue, store = storeScreenshot, maxBody = MAX_BODY, counts = null) {
  return (req, res) => {
    let url;
    try { url = new URL(req.url || "/", "http://relay"); } catch { return send(res, 400, { error: "bad_request" }); }
    if (req.method === "GET" && url.pathname === "/stats") {
      const key = process.env.STATS_KEY;
      if (!key || !sameKey(url.searchParams.get("key") || "", key)) return send(res, 404, { error: "not_found" });
      res.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store", "x-robots-tag": "noindex" });
      return res.end(statsPage((counts || countsStore()).stats()));
    }
    const isPing = req.method === "POST" && url.pathname === "/ping";
    if (!isPing && (req.method !== "POST" || url.pathname !== "/report")) return send(res, 404, { error: "not_found" });
    if (!req.headers["x-cmm-version"]) return send(res, 400, { error: "bad_request" });
    const fwd = process.env.TRUST_PROXY === "1" && String(req.headers["x-forwarded-for"] || "").split(",").pop().trim();
    // The last entry is the one our own proxy added; earlier ones come from the client and can be forged.
    const ip = fwd || req.socket.remoteAddress || "";
    if (isPing) return ping(req, res, ip, counts || countsStore());
    // Refuse before reading anything: a body that says it is too large, an address over its limit
    // (every attempt counts, not only good reports), or too many reports being read at once.
    if (Number(req.headers["content-length"] || 0) > maxBody) { send(res, 413, { error: "too_large" }); return req.destroy(); }
    if (!allow(ip)) return send(res, 429, { error: "too_many" });
    if (inFlight >= MAX_IN_FLIGHT) return send(res, 503, { error: "busy" });
    inFlight += 1;
    res.on("close", () => { inFlight -= 1; });
    let size = 0;
    const chunks = [];
    let aborted = false;
    req.on("data", (c) => {
      size += c.length;
      if (size > maxBody && !aborted) { aborted = true; send(res, 413, { error: "too_large" }); req.destroy(); }
      else if (!aborted) chunks.push(c);
    });
    req.on("end", async () => {
      if (aborted) return;
      let report;
      try { report = JSON.parse(Buffer.concat(chunks).toString("utf8")); } catch { return send(res, 400, { error: "bad_json" }); }
      if (!report || typeof report.message !== "string") return send(res, 400, { error: "empty_message" });
      let images;
      try { images = screenshotsOf(report); } catch { return send(res, 400, { error: "bad_screenshot" }); }
      // A screenshot that cannot be stored never stops the issue; the issue says why it is missing.
      const shots = [];
      for (const [i, img] of images.entries()) {
        if (!shotRoom(img.bytes.length)) { shots.push({ error: "the relay's daily screenshot limit is reached" }); continue; }
        try { shots.push({ url: await store(img, i + 1) }); }
        catch (e) { console.error("screenshot not stored:", e.message); shots.push({ error: e.message }); }
      }
      try {
        await file(issueFor(report, process.env, shots));
        send(res, 200, { ok: true });
      } catch (e) {
        console.error("report failed:", e.message);
        send(res, 502, { error: "send_failed" });
      }
    });
  };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  if (!process.env.GITHUB_TOKEN || !process.env.REPO) {
    console.error("GITHUB_TOKEN and REPO are required");
    process.exit(1);
  }
  http.createServer(handler()).listen(PORT, HOST, () => console.log(`relay listening on ${HOST}:${PORT}`));
  // Keep the count when the service stops or restarts.
  for (const sig of ["SIGTERM", "SIGINT"]) process.on(sig, () => { try { defaultCounts?.save(); } finally { process.exit(0); } });
}
