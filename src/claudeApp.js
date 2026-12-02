// Quitting and reopening Claude Desktop. Only ever called after the user confirmed in the page.
// Windows: only the desktop app's claude.exe processes (path under AnthropicClaude or WindowsApps);
// the Claude Code command line is also claude.exe and must be left alone.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawn, spawnSync } from "node:child_process";
import { sleep } from "./util.js";

const isWin = process.platform === "win32";
const isMac = process.platform === "darwin";
const MAC_APP = process.env.CMM_TEST_APP_NAME || "Claude";
const WIN_DESKTOP = "AnthropicClaude|WindowsApps";

function macRunning() {
  const r = spawnSync("ps", ["-axo", "comm"], { encoding: "utf8" });
  const re = new RegExp(`/${MAC_APP}\\.app/Contents/MacOS/${MAC_APP}$`);
  return (r.stdout || "").split("\n").some((l) => re.test(l.trim()));
}

const USER_DATA_FLAG = "--user-data-dir=";

// The account folder the running Claude uses: its --user-data-dir, or the default folder when it was
// started without one. Account switchers run each account from its own folder; reopening without
// naming the folder can bring up a different account than the one that was running.
export function runningProfileFromPs(psArgs, defaultDir) {
  const main = String(psArgs).split("\n").map((l) => l.trim())
    .find((l) => /\/Claude\.app\/Contents\/MacOS\/Claude(\s|$)/.test(l));
  if (!main) return null;
  const i = main.indexOf(USER_DATA_FLAG);
  if (i === -1) return defaultDir;
  // ps joins arguments with spaces and the folder may contain spaces: take the rest up to the next flag.
  const rest = main.slice(i + USER_DATA_FLAG.length);
  const next = rest.search(/\s--[a-z]/);
  return (next === -1 ? rest : rest.slice(0, next)).trim();
}

export function reopenArgs(profileDir) {
  return profileDir ? ["-n", "-a", MAC_APP, "--args", `${USER_DATA_FLAG}${profileDir}`] : ["-a", MAC_APP];
}

function macRunningProfile() {
  const r = spawnSync("ps", ["-axo", "args"], { encoding: "utf8" });
  return runningProfileFromPs(r.stdout || "", path.join(os.homedir(), "Library", "Application Support", "Claude"));
}

// PowerShell exits 1 when Get-Process finds nothing, even with SilentlyContinue; `exit 0` keeps
// "Claude has closed" from reading as "cannot tell".
function winDesktopPaths() {
  const ps = spawnSync("powershell.exe", ["-NoProfile", "-Command",
    "Get-Process -Name claude -ErrorAction SilentlyContinue | ForEach-Object { $_.Path }; exit 0"],
  { encoding: "utf8", windowsHide: true });
  if (ps.status === 0) {
    const re = new RegExp(WIN_DESKTOP, "i");
    return [...new Set((ps.stdout || "").split(/\r?\n/).map((p) => p.trim()).filter((p) => re.test(p)))];
  }
  return null; // PowerShell blocked or failed: we cannot tell whether Claude is running
}

async function closeClaude() {
  if (isMac) {
    spawnSync("osascript", ["-e", `tell application "${MAC_APP}" to quit`], { stdio: "ignore" });
    for (let i = 0; i < 40; i++) {
      if (!macRunning()) return true;
      await sleep(500);
    }
    return false;
  }
  if (isWin) {
    const pick = `Get-Process -Name claude -ErrorAction SilentlyContinue | Where-Object { $_.Path -match '${WIN_DESKTOP}' }`;
    spawnSync("powershell.exe", ["-NoProfile", "-Command", `${pick} | ForEach-Object { [void]$_.CloseMainWindow() }`], { windowsHide: true });
    for (let i = 0; i < 10; i++) {
      const left = winDesktopPaths();
      if (left === null) return false;
      if (left.length === 0) return true;
      await sleep(500);
    }
    spawnSync("powershell.exe", ["-NoProfile", "-Command", `${pick} | Stop-Process -Force`], { windowsHide: true });
    for (let i = 0; i < 20; i++) {
      const left = winDesktopPaths();
      if (left === null) return false;
      if (left.length === 0) return true;
      await sleep(500);
    }
    return false;
  }
  return true;
}

// Store app ID such as "Claude_pub123!Claude", from the running exe path or the Start menu list.
function winStoreAppId(winExe) {
  const m = /WindowsApps\\([^\\_]+)_[^\\]*__([a-z0-9]+)\\/i.exec(winExe || "");
  if (m) return `${m[1]}_${m[2]}!Claude`;
  const r = spawnSync("powershell.exe", ["-NoProfile", "-Command",
    "Get-StartApps | Where-Object { $_.AppID -match '^Claude_[a-z0-9]+!Claude$' } | Select-Object -First 1 -ExpandProperty AppID"],
  { encoding: "utf8", windowsHide: true });
  return (r.stdout || "").trim() || null;
}

function openClaude(winExe, macProfile) {
  try {
    if (isMac) return spawnSync("open", reopenArgs(macProfile)).status === 0;
    if (isWin) {
      const local = process.env.LOCALAPPDATA || path.join(os.homedir(), "AppData", "Local");
      const stub = path.join(local, "AnthropicClaude", "claude.exe");
      const exe = fs.existsSync(stub) ? stub : (winExe && !/WindowsApps/i.test(winExe) ? winExe : null);
      if (exe) {
        spawn(exe, [], { detached: true, stdio: "ignore" }).unref();
        return true;
      }
      const appId = winStoreAppId(winExe);
      if (!appId) return false;
      spawn("explorer.exe", [`shell:AppsFolder\\${appId}`], { detached: true, stdio: "ignore" }).unref();
      return true;
    }
  } catch {
    return false;
  }
  return false;
}

export async function restartClaude() {
  const winExe = isWin ? (winDesktopPaths() || [])[0] || null : null;
  const macProfile = isMac && !process.env.CMM_TEST_APP_NAME ? macRunningProfile() : null;
  const closed = await closeClaude();
  if (!closed) return { reopened: false, closed: false };
  await sleep(800);
  return { reopened: openClaude(winExe, macProfile), closed: true };
}
