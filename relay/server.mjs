// Problem-report relay. The manager page posts a report here; the relay files it as a GitHub issue
// with the maintainer's token, so the token never ships inside the app. No dependencies: Node 18+.
//
// Environment:
//   GITHUB_TOKEN  fine-grained token with Issues: read and write on REPO (required)
//   REPO          owner/name of the repository that receives the issues (required)
//   PORT          listen port, default 8787
//   HOST          listen address, default 127.0.0.1 (the container sets 0.0.0.0)
//   TRUST_PROXY   "1" when a reverse proxy sets X-Forwarded-For
//   PER_IP_HOUR   reports one address may send per hour, default 5
//   PER_DAY       reports accepted per day in total, default 100
import http from "node:http";

const MAX_BODY = 256 * 1024;
// GitHub refuses issue bodies over 65,536 characters; keep a margin for the headings.
const MAX_ISSUE_BODY = 60_000;
const PORT = Number(process.env.PORT || 8787);
const HOST = process.env.HOST || "127.0.0.1";
const PER_IP_HOUR = Number(process.env.PER_IP_HOUR || 5);
const PER_DAY = Number(process.env.PER_DAY || 100);

const hits = new Map(); // ip -> timestamps in the last hour
let day = { start: Date.now(), count: 0 };

export function allow(ip, now = Date.now()) {
  if (now - day.start >= 86_400_000) day = { start: now, count: 0 };
  if (day.count >= PER_DAY) return false;
  const recent = (hits.get(ip) || []).filter((t) => now - t < 3_600_000);
  if (recent.length >= PER_IP_HOUR) { hits.set(ip, recent); return false; }
  recent.push(now);
  hits.set(ip, recent);
  day.count += 1;
  return true;
}

export function resetLimits() { hits.clear(); day = { start: Date.now(), count: 0 }; }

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

export function issueFor(r) {
  const app = r.app || {};
  const message = str(r.message, 4000).trim();
  const firstLine = message.split("\n")[0].slice(0, 60);
  const title = `[回報] v${str(app.version, 20)} ${str(app.os, 20)}: ${firstLine}`;
  const profiles = Array.isArray(r.profiles) ? r.profiles.slice(0, 20) : [];
  const rows = profiles.map((p) => {
    const entries = Array.isArray(p.entries)
      ? p.entries.slice(0, 50).map((e) => `${cell(e.name, 80)} (${cell(e.type, 10)})`).join("、") || "無"
      : `無法讀取：${cell(p.error, 40)}`;
    return `| ${cell(p.name, 60)} | ${cell(p.accountDomain, 80) || "未登入"} | ${entries} |`;
  });
  const head = [
    "## 使用者描述",
    fence(message || "（空白）"),
    "## 環境",
    `- 版本：v${str(app.version, 20)}`,
    `- 作業系統：${str(app.os, 20)} ${str(app.osVersion, 40)}（${str(app.arch, 20)}）`,
    "## 已安裝的 MCP",
    "| Claude 設定檔 | 帳號網域 | MCP |",
    "|---|---|---|",
    ...rows,
    "## 自檢結果",
    fence(JSON.stringify(r.checks ?? {}, null, 2).slice(0, 20_000)),
  ].join("\n");
  // The log is the only part that can be long; keep its newest lines and drop the oldest.
  const wrapper = 200;
  const room = Math.max(0, MAX_ISSUE_BODY - head.length - wrapper);
  const log = String(r.log ?? "");
  const kept = log.length > room ? log.slice(log.length - room) : log;
  const body = [head, "<details><summary>錯誤紀錄</summary>", "", fence(kept), "", "</details>"].join("\n");
  return { title, body, labels: ["user-report"] };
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
  });
  if (!res.ok) throw new Error(`github ${res.status}`);
}

function send(res, status, obj) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(obj));
}

export function handler(file = fileIssue) {
  return (req, res) => {
    if (req.method !== "POST" || req.url !== "/report") return send(res, 404, { error: "not_found" });
    if (!req.headers["x-cmm-version"]) return send(res, 400, { error: "bad_request" });
    const fwd = process.env.TRUST_PROXY === "1" && String(req.headers["x-forwarded-for"] || "").split(",").pop().trim();
    // The last entry is the one our own proxy added; earlier ones come from the client and can be forged.
    const ip = fwd || req.socket.remoteAddress || "";
    let size = 0;
    const chunks = [];
    let aborted = false;
    req.on("data", (c) => {
      size += c.length;
      if (size > MAX_BODY && !aborted) { aborted = true; send(res, 413, { error: "too_large" }); req.destroy(); }
      else if (!aborted) chunks.push(c);
    });
    req.on("end", async () => {
      if (aborted) return;
      let report;
      try { report = JSON.parse(Buffer.concat(chunks).toString("utf8")); } catch { return send(res, 400, { error: "bad_json" }); }
      if (!report || typeof report.message !== "string" || !report.message.trim()) return send(res, 400, { error: "empty_message" });
      if (!allow(ip)) return send(res, 429, { error: "too_many" });
      try {
        await file(issueFor(report));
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
