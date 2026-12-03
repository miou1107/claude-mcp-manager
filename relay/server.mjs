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
import http from "node:http";

// Up to 3 screenshots of 4 MB each arrive as base64, beside a report of at most a few hundred KB.
const MAX_BODY = 19 * 1024 * 1024;
const MAX_SHOTS = 3;
const MAX_SHOT_BYTES = 4 * 1024 * 1024;
// GitHub refuses issue bodies over 65,536 characters; keep a margin for the headings.
const MAX_ISSUE_BODY = 60_000;
const PORT = Number(process.env.PORT || 8787);
const HOST = process.env.HOST || "127.0.0.1";
const PER_IP_HOUR = Number(process.env.PER_IP_HOUR || 5);
const PER_DAY = Number(process.env.PER_DAY || 100);
const SHOT_BYTES_PER_DAY = Number(process.env.SHOT_MB_PER_DAY || 200) * 1024 * 1024;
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

export function resetLimits() { hits.clear(); day = { start: Date.now(), count: 0, shotBytes: 0 }; inFlight = 0; }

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
  const firstLine = message.split("\n")[0].slice(0, 60);
  const title = `[Report] v${str(app.version, 20)} ${str(app.os, 20)}: ${firstLine}`;
  const profiles = Array.isArray(r.profiles) ? r.profiles.slice(0, 20) : [];
  const rows = profiles.map((p) => {
    const entries = Array.isArray(p.entries)
      ? p.entries.slice(0, 50).map((e) => `${cell(e.name, 80)} (${cell(e.type, 10)}${e.key ? ", Key: " + cell(e.key, 40) : ""})`).join(", ") || "none"
      : `cannot read config: ${cell(p.error, 40)}`;
    return `| ${cell(p.name, 60)} | ${cell(p.accountDomain, 80) || "not signed in"} | ${entries} |`;
  });
  const checks = checkRows(r.checks);
  const head = [
    "## What the user wrote",
    fence(message || "(empty)"),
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

export function handler(file = fileIssue, store = storeScreenshot, maxBody = MAX_BODY) {
  return (req, res) => {
    if (req.method !== "POST" || req.url !== "/report") return send(res, 404, { error: "not_found" });
    if (!req.headers["x-cmm-version"]) return send(res, 400, { error: "bad_request" });
    const fwd = process.env.TRUST_PROXY === "1" && String(req.headers["x-forwarded-for"] || "").split(",").pop().trim();
    // The last entry is the one our own proxy added; earlier ones come from the client and can be forged.
    const ip = fwd || req.socket.remoteAddress || "";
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
      if (!report || typeof report.message !== "string" || !report.message.trim()) return send(res, 400, { error: "empty_message" });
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
}
