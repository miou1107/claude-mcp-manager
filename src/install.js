// Copies the running program into the stable install folder, so bridge entries keep working after
// the downloaded file is deleted. Never replaces a newer installed version with an older download.
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { APP_ID, installDir, installedExecutable, installedBundle, current } from "./platform.js";
import { installedVersion, recordInstalledVersion, newer, swapFile, swapBundle, cleanupOld } from "./updater.js";
import { log } from "./util.js";

// True when running as the compiled program (not `node src/main.js`).
export function isCompiled(execPath = process.execPath) {
  return String(execPath).split(/[\\/]/).pop().toLowerCase().startsWith(APP_ID);
}

function runningBundle(execPath) {
  // <bundle>.app/Contents/MacOS/<binary>
  const b = path.resolve(execPath, "..", "..", "..");
  return b.endsWith(".app") ? b : null;
}

export function selfInstall({ version, execPath = process.execPath, ctx = current() } = {}) {
  const dir = installDir(ctx);
  fs.mkdirSync(dir, { recursive: true });
  cleanupOld(dir);
  if (!isCompiled(execPath)) return { skipped: "not_compiled" };
  const target = installedExecutable(ctx);
  if (path.resolve(execPath) === path.resolve(target)) return { alreadyInstalled: true };
  const have = installedVersion(dir);
  if (have && fs.existsSync(target) && newer(have, version)) return { keptNewer: have };
  try {
    if (ctx.platform === "darwin") {
      const src = runningBundle(execPath);
      if (!src) return { skipped: "no_bundle" };
      const staging = path.join(dir, `staging-${Date.now()}.app`);
      fs.cpSync(src, staging, { recursive: true, verbatimSymlinks: true });
      spawnSync("xattr", ["-dr", "com.apple.quarantine", staging], { stdio: "ignore" });
      swapBundle(staging, installedBundle(ctx));
    } else {
      const staging = path.join(dir, `staging-${Date.now()}.exe`);
      fs.copyFileSync(execPath, staging);
      swapFile(staging, target);
    }
    recordInstalledVersion(dir, version);
    return { installed: target };
  } catch (e) {
    log("manager", "could not install into", dir, e);
    return { error: e.message };
  }
}
