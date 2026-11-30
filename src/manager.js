// Manager mode: install self, start the local page (or reuse a running one), open the browser,
// check for an update in the background, exit when the page has been closed for a while.
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import { createManagerServer } from "./server.js";
import { claudeProfiles, installDir, installedExecutable, installedBundle, APP_ID } from "./platform.js";
import { restartClaude } from "./claudeApp.js";
import { selfInstall } from "./install.js";
import { checkForUpdate } from "./updater.js";
import { VERSION } from "./version.js";
import { log, openBrowser, writePrivate } from "./util.js";

const PREFERRED_PORT = 47821;
// Browsers slow timers in background tabs to about once a minute, so allow several missed beats.
const IDLE_MS = 3 * 60 * 1000;
const NO_PAGE_MS = 3 * 60 * 1000;

function sessionFile() {
  return path.join(installDir(), "manager-session.json");
}

// A manager already running on the preferred port: reopen its page and leave.
async function existing() {
  try {
    const { port, token } = JSON.parse(fs.readFileSync(sessionFile(), "utf8"));
    const r = await fetch(`http://127.0.0.1:${port}/api/ping`, { signal: AbortSignal.timeout(1500) });
    const body = await r.json();
    if (body.app === APP_ID) return { port, token };
  } catch {
    // none running
  }
  return null;
}

function listen(server, port) {
  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", () => { server.off("error", reject); resolve(server.address().port); });
  });
}

export async function runManager() {
  const running = await existing();
  if (running) {
    await openBrowser(`http://127.0.0.1:${running.port}/?t=${running.token}`);
    process.exit(0);
  }

  const install = selfInstall({ version: VERSION });
  log("manager", `version ${VERSION}`, JSON.stringify(install));

  const token = crypto.randomBytes(24).toString("hex");
  let lastBeat = 0;
  const started = Date.now();
  const server = createManagerServer({
    token,
    exe: installedExecutable(),
    profiles: () => claudeProfiles(),
    restartClaude,
    onActivity: () => { lastBeat = Date.now(); },
  });
  let port;
  try {
    port = await listen(server, PREFERRED_PORT);
  } catch {
    port = await listen(server, 0);
  }
  fs.mkdirSync(installDir(), { recursive: true });
  writePrivate(sessionFile(), JSON.stringify({ port, token, pid: process.pid }));
  const url = `http://127.0.0.1:${port}/?t=${token}`;
  log("manager", `page at http://127.0.0.1:${port}/`);
  if (!process.env.CMM_NO_BROWSER) await openBrowser(url);

  setInterval(() => {
    const now = Date.now();
    const idle = lastBeat ? now - lastBeat > IDLE_MS : now - started > NO_PAGE_MS;
    if (idle) {
      try { fs.rmSync(sessionFile(), { force: true }); } catch { /* gone */ }
      process.exit(0);
    }
  }, 5000).unref();

  if (!process.env.CMM_NO_UPDATE) {
    checkForUpdate({
      currentVersion: VERSION,
      installDir: installDir(),
      exe: installedExecutable(),
      bundle: installedBundle(),
    }).then((r) => log("manager", "update check:", JSON.stringify(r))).catch((e) => log("manager", "update check failed:", e));
  }
}
