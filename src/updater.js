// Silent self-update from the repository's GitHub Releases. The download must match its SHA-256 in
// the release's SHA256SUMS before anything is replaced. The install path never changes, so every
// mcpServers entry keeps pointing at a valid file. All errors are returned, never thrown.
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import { RELEASE_PUBLIC_KEY } from "./release-key.js";

export const REPO = "miou1107/claude-mcp-manager";
const API = "https://api.github.com";
const DAY = 24 * 3600 * 1000;
const LOCK_STALE = 10 * 60 * 1000;

function parse(v) {
  const m = /^v?(\d+)\.(\d+)\.(\d+)$/.exec(String(v || "").trim());
  return m ? m.slice(1).map(Number) : null;
}

export function newer(tag, current) {
  const a = parse(tag);
  const b = parse(current);
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] > b[i];
  return false;
}

export function assetName(platform, arch) {
  if (platform === "darwin" && arch === "arm64") return "claude-mcp-manager-mac-arm64.zip";
  if (platform === "win32" && arch === "x64") return "claude-mcp-manager-win-x64.exe";
  return null;
}

const checkFile = (dir) => path.join(dir, "last-update-check.json");
const versionFile = (dir) => path.join(dir, "installed-version.json");

// The version sitting in the install folder; can be newer than the running process.
export function installedVersion(installDir) {
  try {
    return JSON.parse(fs.readFileSync(versionFile(installDir), "utf8")).version || null;
  } catch {
    return null;
  }
}

export function recordInstalledVersion(installDir, version) {
  try {
    fs.mkdirSync(installDir, { recursive: true });
    fs.writeFileSync(versionFile(installDir), JSON.stringify({ version }));
  } catch {
    // not fatal
  }
}

export function shouldCheck(installDir, now = Date.now()) {
  try {
    const { at } = JSON.parse(fs.readFileSync(checkFile(installDir), "utf8"));
    return !(now - at < DAY);
  } catch {
    return true;
  }
}

function markChecked(installDir) {
  try {
    fs.mkdirSync(installDir, { recursive: true });
    fs.writeFileSync(checkFile(installDir), JSON.stringify({ at: Date.now() }));
  } catch {
    // not fatal
  }
}

function lock(installDir) {
  const file = path.join(installDir, "update.lock");
  try { fs.mkdirSync(installDir, { recursive: true }); } catch { return null; }
  try {
    const st = fs.statSync(file);
    if (Date.now() - st.mtimeMs > LOCK_STALE) fs.rmSync(file, { force: true });
  } catch {
    // no lock yet
  }
  try {
    fs.closeSync(fs.openSync(file, "wx"));
    return () => fs.rmSync(file, { force: true });
  } catch {
    return null;
  }
}

async function get(url, timeoutMs, asJson) {
  const r = await fetch(url, {
    headers: { "user-agent": "claude-mcp-manager", accept: asJson ? "application/vnd.github+json" : "*/*" },
    signal: AbortSignal.timeout(timeoutMs),
    redirect: "follow",
  });
  if (!r.ok) throw new Error(`http_${r.status}`);
  return asJson ? r.json() : Buffer.from(await r.arrayBuffer());
}

// Files left by an earlier Windows swap; the running process could not delete them then.
export function cleanupOld(installDir) {
  let names = [];
  try { names = fs.readdirSync(installDir); } catch { return; }
  for (const n of names) {
    const full = path.join(installDir, n);
    const exe = /^(.*)\.\d+\.old$/.exec(n);
    const app = /^(.*\.app)\.old-\d+$/.exec(n);
    const target = exe ? path.join(installDir, exe[1]) : app ? path.join(installDir, app[1]) : null;
    if (!target) continue;
    try {
      // A swap interrupted between its two renames: the old copy is the only one left, restore it.
      if (!fs.existsSync(target)) fs.renameSync(full, target);
      else fs.rmSync(full, { recursive: true, force: true });
    } catch {
      // still in use by a running bridge (Windows); try again next start
    }
  }
}

// Windows cannot overwrite a running exe, but it can rename it.
export function swapFile(newFile, target) {
  const old = `${target}.${Date.now()}.old`;
  if (fs.existsSync(target)) fs.renameSync(target, old);
  try {
    fs.renameSync(newFile, target);
  } catch (e) {
    if (fs.existsSync(old)) fs.renameSync(old, target);
    throw e;
  }
}

export function swapBundle(newBundle, bundle) {
  const old = `${bundle}.old-${Date.now()}`;
  if (fs.existsSync(bundle)) fs.renameSync(bundle, old);
  try {
    fs.renameSync(newBundle, bundle);
  } catch (e) {
    if (fs.existsSync(old)) fs.renameSync(old, bundle);
    throw e;
  }
  fs.rmSync(old, { recursive: true, force: true });
}

export async function checkForUpdate({
  currentVersion, platform = process.platform, arch = process.arch, installDir, exe, bundle,
  apiBase = API, repo = REPO, timeoutMs = 5000, onUpdated, publicKey = RELEASE_PUBLIC_KEY,
}) {
  const name = assetName(platform, arch);
  if (!name) return { error: "unsupported_platform" };
  let release;
  try {
    release = await get(`${apiBase}/repos/${repo}/releases/latest`, timeoutMs, true);
  } catch (e) {
    return { error: `release_check_failed: ${e.message}` };
  }
  markChecked(installDir);
  const tag = release && release.tag_name;
  const have = () => {
    const inst = installedVersion(installDir);
    return inst && newer(inst, currentVersion) ? inst : currentVersion;
  };
  if (!newer(tag, have())) return { upToDate: true };
  const unlock = lock(installDir);
  if (!unlock) return { locked: true };
  try {
    if (!newer(tag, have())) return { upToDate: true };
    const assets = Array.isArray(release.assets) ? release.assets : [];
    const asset = assets.find((a) => a.name === name);
    const sums = assets.find((a) => a.name === "SHA256SUMS");
    if (!asset || !sums) return { error: "asset_missing" };
    const sumBuf = await get(sums.browser_download_url, timeoutMs * 6, false);
    // Only a checksum list signed with the release key is trusted (a stolen GitHub token cannot sign).
    const sigAsset = assets.find((a) => a.name === "SHA256SUMS.sig");
    if (!sigAsset) return { error: "signature_missing" };
    const sig = Buffer.from((await get(sigAsset.browser_download_url, timeoutMs * 6, false)).toString("utf8").trim(), "base64");
    let valid = false;
    try {
      valid = crypto.verify(null, sumBuf, crypto.createPublicKey(publicKey), sig);
    } catch {
      valid = false;
    }
    if (!valid) return { error: "signature_invalid" };
    const sumText = sumBuf.toString("utf8");
    // The signed list names its version, so an old signed release cannot be re-tagged as a new one.
    const signedVersion = (/^version\s+(\S+)\s*$/m.exec(sumText) || [])[1];
    if (!signedVersion || signedVersion !== String(tag).replace(/^v/, "")) return { error: "version_mismatch" };
    const line = sumText.split(/\r?\n/).map((l) => l.trim().split(/\s+/)).find((p) => p[1] && p[1].replace(/^\*/, "") === name);
    if (!line) return { error: "checksum_missing" };
    const data = await get(asset.browser_download_url, 120000, false);
    if (crypto.createHash("sha256").update(data).digest("hex") !== line[0].toLowerCase()) {
      return { error: "checksum_mismatch" };
    }
    const work = path.join(installDir, "update");
    fs.rmSync(work, { recursive: true, force: true });
    fs.mkdirSync(work, { recursive: true });
    const downloaded = path.join(work, name);
    fs.writeFileSync(downloaded, data);
    const version = String(tag).replace(/^v/, "");
    if (platform === "win32") {
      swapFile(downloaded, exe);
    } else {
      const out = path.join(work, "unzipped");
      const r = spawnSync("ditto", ["-x", "-k", downloaded, out]);
      const app = r.status === 0 && fs.readdirSync(out).find((n) => n.endsWith(".app"));
      if (!app) return { error: "unzip_failed" };
      swapBundle(path.join(out, app), bundle);
    }
    fs.rmSync(work, { recursive: true, force: true });
    recordInstalledVersion(installDir, version);
    onUpdated?.(version);
    return { updated: version };
  } catch (e) {
    return { error: `update_failed: ${e.message}` };
  } finally {
    unlock();
  }
}
