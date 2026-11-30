import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { readAccount } from "../src/account.js";
import { snappyDecompress, readRecords } from "../src/leveldb.js";
import { writeLog, writeTable, chromeKey, chromeValue, localStorageDir, snappyCompress } from "./fixtures/leveldb-writer.js";

const ORIGIN = "https://claude.ai";
const TRAITS = "ajs_user_traits";
const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), "cmm-acct-"));
const traits = (email) => chromeValue(JSON.stringify({ email, account_uuid: "00000000-0000-4000-8000-000000000001" }));
const text = (r) => r.value.subarray(1).toString("utf16le");

test("snappy: long literals and all copy kinds round-trip", () => {
  const input = Buffer.from("claude-mcp-manager ".repeat(40) + "x".repeat(70) + "abcdefgh".repeat(30));
  const enc = snappyCompress(input);
  for (const kind of [1, 2, 3]) assert.ok([...enc].some((b, i) => i > 0 && (b & 3) === kind), `copy kind ${kind} used`);
  assert.ok(snappyDecompress(enc).equals(input));
});

test("snappy: a hand-made stream with a 1-byte copy", () => {
  assert.equal(snappyDecompress(Buffer.from([9, 2 << 2, 0x61, 0x62, 0x63, 0x09, 0x03])).toString(), "abcabcabc");
});

test("snappy: corrupt input throws instead of producing garbage", () => {
  assert.throws(() => snappyDecompress(Buffer.from([10, 9 << 2, 0x61])));          // literal longer than the input
  assert.throws(() => snappyDecompress(Buffer.from([3, 0x09, 0x05])));             // copy before any output
  assert.throws(() => snappyDecompress(Buffer.from([0xff, 0xff, 0xff, 0xff, 0x0f]))); // absurd length
});

test("tables: shared key prefixes across several compressed blocks are read in full", () => {
  const d = localStorageDir(tmp());
  const entries = [];
  for (let i = 0; i < 9; i++) entries.push([chromeKey(ORIGIN, `item-${i}`), chromeValue(`value-${i}-${"z".repeat(i * 10)}`), 10 + i]);
  writeTable(path.join(d, "000005.ldb"), entries, { perBlock: 2 });
  const got = readRecords(d).map((r) => [r.key.toString("latin1").split("\x01")[1], text(r)]).sort();
  assert.deepEqual(got, entries.map(([k, v]) => [k.toString("latin1").split("\x01")[1], v.subarray(1).toString("utf16le")]).sort());
});

test("logs: a batch fragmented across 32 KB blocks is read", () => {
  const d = localStorageDir(tmp());
  const big = "y".repeat(40000);
  writeLog(path.join(d, "000009.log"), [[30, [[chromeKey(ORIGIN, "big"), chromeValue(big)]]], [31, [[chromeKey(ORIGIN, "after"), chromeValue("ok")]]]]);
  const got = Object.fromEntries(readRecords(d).map((r) => [r.key.toString("latin1").split("\x01")[1], text(r)]));
  assert.equal(got.big, big);
  assert.equal(got.after, "ok");
});

test("logs: a half-written last batch keeps the records before it", () => {
  const profile = tmp();
  const d = localStorageDir(profile);
  const file = path.join(d, "000009.log");
  writeLog(file, [[40, [[chromeKey(ORIGIN, TRAITS), traits("alex@example.com")]]], [41, Array.from({ length: 8 }, (_, i) => [chromeKey(ORIGIN, `k${i}`), chromeValue(`v${i}`)])]]);
  const full = fs.readFileSync(file);
  for (let cut = full.length - 1; cut > full.length - 230; cut--) {
    fs.writeFileSync(file, full.subarray(0, cut));
    assert.deepEqual(readAccount(profile), { email: "alex@example.com" }, `cut at ${cut}`);
  }
});

test("the sign-in email is read from a profile", () => {
  const profile = tmp();
  writeTable(path.join(localStorageDir(profile), "000005.ldb"), [
    [chromeKey("https://a.claude.ai", TRAITS), traits("alex@example.com"), 5],
    [chromeKey(ORIGIN, "spa:locale"), chromeValue("en-US"), 6],
  ]);
  assert.deepEqual(readAccount(profile), { email: "alex@example.com" });
});

test("other sites' sign-in data in the same folder is ignored", () => {
  const profile = tmp();
  writeTable(path.join(localStorageDir(profile), "000005.ldb"), [[chromeKey("https://other.example", TRAITS), traits("someone@other.example"), 5]]);
  assert.equal(readAccount(profile), null);
});

test("only the exact traits key counts", () => {
  const profile = tmp();
  writeTable(path.join(localStorageDir(profile), "000005.ldb"), [[chromeKey(ORIGIN, `x${TRAITS}`), traits("wrong@example.com"), 5]]);
  assert.equal(readAccount(profile), null);
});

test("the newest write wins, whichever file is read first", () => {
  const profile = tmp();
  const d = localStorageDir(profile);
  // The newer value sits in the file that sorts first.
  writeLog(path.join(d, "000001.log"), [[90, [[chromeKey(ORIGIN, TRAITS), chromeValue(JSON.stringify({ email: "new@example.com" }), false)]]]]);
  writeTable(path.join(d, "000005.ldb"), [[chromeKey(ORIGIN, TRAITS), traits("old@example.com"), 5]]);
  assert.deepEqual(readAccount(profile), { email: "new@example.com" });
});

test("a newer deletion hides an older email (log and table)", () => {
  const a = tmp();
  writeTable(path.join(localStorageDir(a), "000005.ldb"), [[chromeKey(ORIGIN, TRAITS), traits("old@example.com"), 5]]);
  writeLog(path.join(localStorageDir(a), "000007.log"), [[20, [[chromeKey(ORIGIN, TRAITS), null]]]]);
  assert.equal(readAccount(a), null);
  const b = tmp();
  writeTable(path.join(localStorageDir(b), "000004.ldb"), [[chromeKey(ORIGIN, TRAITS), traits("old@example.com"), 5]]);
  writeTable(path.join(localStorageDir(b), "000006.ldb"), [[chromeKey(ORIGIN, TRAITS), null, 8]]);
  assert.equal(readAccount(b), null);
});

test("a table without a valid footer is skipped, not misread", () => {
  const profile = tmp();
  const d = localStorageDir(profile);
  writeTable(path.join(d, "000005.ldb"), [[chromeKey(ORIGIN, TRAITS), traits("alex@example.com"), 5]]);
  fs.writeFileSync(path.join(d, "000006.ldb"), Buffer.alloc(300, 7));
  assert.deepEqual(readAccount(profile), { email: "alex@example.com" });
});

test("a profile without sign-in data has no account", () => {
  assert.equal(readAccount(tmp()), null);
});

test("table files end with the LevelDB magic number as the format defines it", () => {
  // kTableMagicNumber = 0xdb4775248b80fb57, written as a little-endian fixed64.
  const d = localStorageDir(tmp());
  writeTable(path.join(d, "000005.ldb"), [[chromeKey(ORIGIN, "a"), chromeValue("b"), 1]]);
  const tail = fs.readFileSync(path.join(d, "000005.ldb")).subarray(-8);
  assert.deepEqual([...tail], [0x57, 0xfb, 0x80, 0x8b, 0x24, 0x75, 0x47, 0xdb]);
});
