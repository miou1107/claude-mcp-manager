// Builds the release files into dist/ from one Mac:
//   Claude MCP Manager.app (zipped)   macOS Apple Silicon, no Terminal window
//   claude-mcp-manager-win-x64.exe    Windows, no console window
//   SHA256SUMS                        checked by the self-updater before replacing anything
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const dist = path.join(root, "dist");
const pkg = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"));
const version = pkg.version;
const BUN = ["-y", "bun@1.4.5"];
const APP = "Claude MCP Manager";

function run(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { stdio: "inherit", cwd: root, ...opts });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} failed (${r.status})`);
}

function compile(target, outfile, extra = []) {
  run("npx", [...BUN, "build", "--compile", "--minify", `--target=${target}`,
    `--define`, `__APP_VERSION__=${JSON.stringify(version)}`, ...extra, "src/main.js", "--outfile", outfile]);
}

function plist() {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>${APP}</string>
  <key>CFBundleDisplayName</key><string>${APP}</string>
  <key>CFBundleIdentifier</key><string>io.github.miou1107.claude-mcp-manager</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleExecutable</key><string>claude-mcp-manager</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
`;
}

run("node", ["scripts/embed-ui.mjs"]);
fs.rmSync(dist, { recursive: true, force: true });
fs.mkdirSync(dist, { recursive: true });

// macOS .app
const app = path.join(dist, `${APP}.app`);
const macos = path.join(app, "Contents", "MacOS");
fs.mkdirSync(macos, { recursive: true });
compile("bun-darwin-arm64", path.join(macos, "claude-mcp-manager"));
fs.writeFileSync(path.join(app, "Contents", "Info.plist"), plist());
fs.mkdirSync(path.join(app, "Contents", "Resources"), { recursive: true });
fs.copyFileSync(path.join(root, "assets", "AppIcon.icns"), path.join(app, "Contents", "Resources", "AppIcon.icns"));
// Ad-hoc signature for the whole bundle: without it Gatekeeper reports the app as damaged.
run("codesign", ["--force", "--deep", "--sign", "-", app]);
const zipName = "claude-mcp-manager-mac-arm64.zip";
run("ditto", ["-c", "-k", "--keepParent", app, path.join(dist, zipName)]);

// Windows .exe
const exeName = "claude-mcp-manager-win-x64.exe";
// Bun only sets an exe icon when compiling on Windows (--windows-icon=assets/icon.ico); see issue #3.
compile("bun-windows-x64", path.join(dist, exeName), ["--windows-hide-console",
  ...(process.platform === "win32" ? ["--windows-icon=assets/icon.ico"] : [])]);

// The version line is covered by the release signature (see src/updater.js).
const sums = [`version ${version}`, ...[zipName, exeName].map((n) => {
  const h = crypto.createHash("sha256").update(fs.readFileSync(path.join(dist, n))).digest("hex");
  return `${h}  ${n}`;
})].join("\n") + "\n";
fs.writeFileSync(path.join(dist, "SHA256SUMS"), sums);
process.stdout.write(`\nBuilt ${version}:\n${sums}`);
