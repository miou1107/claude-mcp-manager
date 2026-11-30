// Small helpers shared by every mode.
import fs from "node:fs";
import { spawn } from "node:child_process";

// Logs go to stderr: in bridge mode stdout carries JSON-RPC only.
export function log(scope, ...parts) {
  const line = `[claude-mcp-manager ${scope}] ${parts.map((p) => (p instanceof Error ? p.message : String(p))).join(" ")}\n`;
  try {
    process.stderr.write(line);
  } catch {
    // stderr closed: nothing else to do
  }
}

export function writePrivate(file, text) {
  fs.writeFileSync(file, text, { encoding: "utf8", mode: 0o600 });
  if (process.platform !== "win32") fs.chmodSync(file, 0o600);
}

export function openBrowser(url) {
  // CMM_TEST_BROWSER=<command> lets tests stand in for the browser.
  if (process.env.CMM_TEST_BROWSER) {
    spawn(`${process.env.CMM_TEST_BROWSER} "${url}"`, { shell: true, detached: true, stdio: "ignore" }).unref();
    return Promise.resolve(true);
  }
  return new Promise((resolve) => {
    let cmd, args;
    if (process.platform === "darwin") { cmd = "open"; args = [url]; }
    else if (process.platform === "win32") { cmd = "rundll32.exe"; args = ["url.dll,FileProtocolHandler", url]; }
    else { cmd = "xdg-open"; args = [url]; }
    try {
      const child = spawn(cmd, args, { detached: true, stdio: "ignore", windowsHide: true });
      child.once("error", () => resolve(false));
      child.once("spawn", () => { child.unref(); resolve(true); });
    } catch {
      resolve(false);
    }
  });
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
