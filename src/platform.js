// Where things live on each OS: Claude's profile folders and this tool's install folder.
// Every function takes { platform, home, env } so tests can point it at fake folders.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const APP_ID = "claude-mcp-manager";
export const MAC_APP_NAME = "Claude MCP Manager";

export function current() {
  return { platform: process.platform, home: os.homedir(), env: process.env };
}

function exists(p) {
  try {
    fs.accessSync(p);
    return true;
  } catch {
    return false;
  }
}

function list(dir) {
  try {
    return fs.readdirSync(dir);
  } catch {
    return [];
  }
}

// "Claude" itself plus the extra folders an account switcher creates (Claude_Profile2...). An extra
// folder counts only once Claude has run in it ("Local State" is written on first launch).
function claudeDirsIn(base) {
  return list(base)
    .filter((n) => n === "Claude" || (/^Claude[_-]/.test(n)
      && exists(path.join(base, n, "claude_desktop_config.json"))
      && exists(path.join(base, n, "Local State"))))
    .sort((a, b) => (a === "Claude" ? -1 : b === "Claude" ? 1 : a.localeCompare(b)))
    .map((n) => path.join(base, n));
}

// Newer Windows builds move their data to %LOCALAPPDATA%\Claude-Data\<name>\ and leave a
// ".user-data-left.<name>" marker in the old folder; Claude no longer reads a folder with that marker.
function hasLeftMarker(dir) {
  return list(dir).some((n) => n.startsWith(".user-data-left."));
}

function roaming({ home, env }) {
  return env.APPDATA || path.join(home, "AppData", "Roaming");
}

function local({ home, env }) {
  return env.LOCALAPPDATA || path.join(home, "AppData", "Local");
}

function windowsDirs(ctx) {
  const found = claudeDirsIn(roaming(ctx));
  const pkgs = path.join(local(ctx), "Packages");
  for (const name of list(pkgs)) {
    if (!/claude|anthropic/i.test(name)) continue;
    const d = path.join(pkgs, name, "LocalCache", "Roaming", "Claude");
    if (exists(d)) found.push(d);
  }
  const dataRoot = path.join(local(ctx), "Claude-Data");
  for (const name of list(dataRoot)) {
    const d = path.join(dataRoot, name);
    if (["claude_desktop_config.json", "config.json", "Local State"].some((f) => exists(path.join(d, f)))) found.push(d);
  }
  const live = [...new Set(found.map((p) => path.resolve(p)))].filter((d) => !hasLeftMarker(d));
  return live.length ? live : [path.join(roaming(ctx), "Claude")];
}

export function claudeProfiles(ctx = current()) {
  if (ctx.env.CMM_TEST_CONFIG_DIR) {
    const dir = ctx.env.CMM_TEST_CONFIG_DIR;
    return [{ name: path.basename(dir), dir }];
  }
  let dirs;
  if (ctx.platform === "darwin") {
    const base = path.join(ctx.home, "Library", "Application Support");
    dirs = claudeDirsIn(base);
    if (!dirs.some((d) => path.basename(d) === "Claude")) dirs.unshift(path.join(base, "Claude"));
  } else if (ctx.platform === "win32") {
    dirs = windowsDirs(ctx);
  } else {
    dirs = [path.join(ctx.home, ".config", "Claude")];
  }
  return dirs.map((dir) => ({ name: path.basename(dir), dir }));
}

export function installDir(ctx = current()) {
  if (ctx.env.CMM_TEST_INSTALL_DIR) return ctx.env.CMM_TEST_INSTALL_DIR;
  if (ctx.platform === "win32") return path.join(local(ctx), APP_ID);
  if (ctx.platform === "darwin") return path.join(ctx.home, "Library", "Application Support", APP_ID);
  return path.join(ctx.home, ".local", "share", APP_ID);
}

// The path every bridge entry points at. It never changes, so updates keep entries valid.
export function installedExecutable(ctx = current()) {
  const dir = installDir(ctx);
  if (ctx.platform === "win32") return path.join(dir, `${APP_ID}.exe`);
  if (ctx.platform === "darwin") return path.join(dir, `${MAC_APP_NAME}.app`, "Contents", "MacOS", APP_ID);
  return path.join(dir, APP_ID);
}

// The installed .app bundle folder (macOS only).
export function installedBundle(ctx = current()) {
  return path.join(installDir(ctx), `${MAC_APP_NAME}.app`);
}
