// The Claude account a profile folder is signed in to, read from the claude.ai Local Storage the
// desktop app keeps in that folder. Only the email is used: Claude keeps no reliable local record
// of which plan the currently selected organization is on. Nothing leaves the computer; the email
// is only shown in the local manager page so people can tell their profiles apart.
import path from "node:path";
import { readRecords } from "./leveldb.js";

// Chromium stores Local Storage values with a one-byte marker: 0 = UTF-16LE, 1 = Latin-1.
function decode(value) {
  if (!value || value.length === 0) return "";
  if (value[0] === 0) return value.subarray(1).toString("utf16le");
  if (value[0] === 1) return value.subarray(1).toString("latin1");
  return value.toString("utf8");
}

function parse(text) {
  try { return JSON.parse(text); } catch { return null; }
}

const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
// Keys look like "_https://claude.ai\0\x01<name>"; only Claude's own origins count.
const CLAUDE_ORIGIN = /^_https:\/\/([a-z0-9-]+\.)?claude\.ai\0/;

const TRAITS_KEY = "\0\x01ajs_user_traits";
// Only the traits record of Claude's own origins is kept, so a large Local Storage stays cheap.
const isTraits = (key) => {
  const k = key.toString("latin1");
  return k.endsWith(TRAITS_KEY) && CLAUDE_ORIGIN.test(k);
};

export function readAccount(profileDir) {
  const latest = new Map();
  for (const r of readRecords(path.join(profileDir, "Local Storage", "leveldb"), isTraits)) {
    const k = r.key.toString("latin1");
    if (!latest.has(k) || latest.get(k).seq < r.seq) latest.set(k, r);
  }
  // The analytics traits record is written at sign-in and names the signed-in user.
  let best = null;
  for (const [k, r] of latest) {
    if (!r.value) continue;
    const t = parse(decode(r.value));
    const email = t && (t.email || t.email_address);
    if (typeof email === "string" && EMAIL.test(email) && (!best || r.seq > best.seq)) best = { email, seq: r.seq };
  }
  return best ? { email: best.email } : null;
}
