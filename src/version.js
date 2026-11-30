// The running version: baked in at build time (--define __APP_VERSION__), else package.json in development.
import fs from "node:fs";

/* global __APP_VERSION__ */
function fromPackage() {
  try {
    return JSON.parse(fs.readFileSync(new URL("../package.json", import.meta.url), "utf8")).version;
  } catch {
    return "0.0.0";
  }
}

export const VERSION = typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : fromPackage();
