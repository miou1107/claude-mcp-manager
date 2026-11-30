// Regenerates the app icons from assets/logo*.svg (macOS only: uses qlmanage, sips, iconutil).
//   assets/AppIcon.icns  macOS app icon (logo-macos.svg: the tile with the standard macOS margin)
//   assets/icon.ico      Windows exe icon (logo.svg, PNG entries 16-256 px)
// The outputs are committed, so a normal build does not need to run this.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const assets = path.join(root, "assets");
const work = fs.mkdtempSync(path.join(os.tmpdir(), "cmm-icons-"));
const run = (cmd, args) => execFileSync(cmd, args, { stdio: ["ignore", "ignore", "inherit"] });

function render(svg, size) {
  const out = path.join(work, `r${size}-${path.basename(svg)}`);
  fs.mkdirSync(out, { recursive: true });
  run("qlmanage", ["-t", "-s", String(size), "-o", out, svg]);
  return path.join(out, `${path.basename(svg)}.png`);
}

function resized(src, size) {
  const out = path.join(work, `${size}-${path.basename(src)}`);
  run("sips", ["-z", String(size), String(size), src, "--out", out]);
  return out;
}

// macOS .icns
const big = render(path.join(assets, "logo-macos.svg"), 1024);
const iconset = path.join(work, "AppIcon.iconset");
fs.mkdirSync(iconset);
for (const s of [16, 32, 128, 256, 512]) {
  fs.copyFileSync(resized(big, s), path.join(iconset, `icon_${s}x${s}.png`));
  fs.copyFileSync(resized(big, s * 2), path.join(iconset, `icon_${s}x${s}@2x.png`));
}
run("iconutil", ["-c", "icns", iconset, "-o", path.join(assets, "AppIcon.icns")]);

// Windows .ico with PNG entries
const full = render(path.join(assets, "logo.svg"), 1024);
const pngs = [16, 24, 32, 48, 64, 128, 256].map((s) => ({ s, data: fs.readFileSync(resized(full, s)) }));
const header = Buffer.alloc(6 + 16 * pngs.length);
header.writeUInt16LE(0, 0);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(pngs.length, 4);
let offset = header.length;
pngs.forEach(({ s, data }, i) => {
  const e = 6 + i * 16;
  header.writeUInt8(s >= 256 ? 0 : s, e);
  header.writeUInt8(s >= 256 ? 0 : s, e + 1);
  header.writeUInt8(0, e + 2);
  header.writeUInt8(0, e + 3);
  header.writeUInt16LE(1, e + 4);
  header.writeUInt16LE(32, e + 6);
  header.writeUInt32LE(data.length, e + 8);
  header.writeUInt32LE(offset, e + 12);
  offset += data.length;
});
fs.writeFileSync(path.join(assets, "icon.ico"), Buffer.concat([header, ...pngs.map((p) => p.data)]));
fs.rmSync(work, { recursive: true, force: true });
process.stdout.write("Wrote assets/AppIcon.icns and assets/icon.ico\n");
