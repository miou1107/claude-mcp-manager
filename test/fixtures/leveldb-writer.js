// Writes small LevelDB files in the formats Chrome's Local Storage uses, for tests: write-ahead .log
// files (records fragmented across 32 KB blocks like LevelDB does) and .ldb tables with
// prefix-compressed keys, several data blocks and snappy-compressed blocks.
import fs from "node:fs";
import path from "node:path";

export function varint(n) {
  const out = [];
  while (n >= 0x80) { out.push((n & 0x7f) | 0x80); n = Math.floor(n / 128); }
  out.push(n);
  return Buffer.from(out);
}

const u32 = (n) => { const b = Buffer.alloc(4); b.writeUInt32LE(n >>> 0); return b; };

// Chrome stores values with a 1-byte encoding marker: 0 = UTF-16LE, 1 = Latin-1.
export function chromeValue(text, utf16 = true) {
  return utf16 ? Buffer.concat([Buffer.from([0]), Buffer.from(text, "utf16le")]) : Buffer.concat([Buffer.from([1]), Buffer.from(text, "latin1")]);
}

export function chromeKey(origin, key) {
  return Buffer.concat([Buffer.from(`_${origin}\0\x01`, "latin1"), Buffer.from(key, "latin1")]);
}

// entries: [key, value] or [key, null] for a deletion.
function batch(seq, entries) {
  const head = Buffer.alloc(12);
  head.writeBigUInt64LE(BigInt(seq));
  head.writeUInt32LE(entries.length, 8);
  const parts = [head];
  for (const [k, v] of entries) {
    if (v === null) parts.push(Buffer.from([0]), varint(k.length), k);
    else parts.push(Buffer.from([1]), varint(k.length), k, varint(v.length), v);
  }
  return Buffer.concat(parts);
}

// Log file: each batch becomes FULL, or FIRST/MIDDLE/LAST fragments when it crosses a 32 KB block.
export function writeLog(file, batches) {
  const BLOCK = 32768;
  const out = [];
  let used = 0;
  const header = (len, type) => { const h = Buffer.alloc(7); h.writeUInt16LE(len, 4); h[6] = type; return h; };
  for (const [seq, entries] of batches) {
    let data = batch(seq, entries);
    let first = true;
    do {
      let left = BLOCK - (used % BLOCK);
      if (left < 7) { out.push(Buffer.alloc(left)); used += left; left = BLOCK; }
      const room = left - 7;
      const chunk = data.subarray(0, room);
      data = data.subarray(chunk.length);
      const last = data.length === 0;
      const type = first && last ? 1 : first ? 2 : last ? 4 : 3;
      out.push(header(chunk.length, type), chunk);
      used += 7 + chunk.length;
      first = false;
    } while (data.length);
  }
  fs.writeFileSync(file, Buffer.concat(out));
}

// Snappy: one literal (exercising the long-length form) followed by copies of every kind.
export function snappyCompress(buf) {
  const parts = [varint(buf.length)];
  let i = 0;
  // First a literal of up to 100 bytes (len > 60 uses the 1-extra-byte length form).
  const litLen = Math.min(buf.length, 100);
  if (litLen > 60) parts.push(Buffer.from([60 << 2, litLen - 1]), buf.subarray(0, litLen));
  else if (litLen > 0) parts.push(Buffer.from([(litLen - 1) << 2]), buf.subarray(0, litLen));
  i = litLen;
  let kind = 0;
  while (i < buf.length) {
    // Copy from the start of the output when the bytes match, cycling through copy kinds 1, 2 and 4.
    let best = 0;
    let bestOff = 0;
    for (let off = 1; off <= Math.min(i, 2000); off++) {
      let n = 0;
      while (i + n < buf.length && n < 60 && buf[i + n] === buf[i + n - off]) n++;
      if (n > best) { best = n; bestOff = off; }
    }
    if (best >= 4) {
      const k = kind++ % 3;
      if (k === 0 && best <= 11 && bestOff < 2048) parts.push(Buffer.from([((best - 4) << 2) | 1 | ((bestOff >> 8) << 5), bestOff & 0xff]));
      else if (k !== 2) { const b = Buffer.alloc(3); b[0] = ((best - 1) << 2) | 2; b.writeUInt16LE(bestOff, 1); parts.push(b); }
      else { const b = Buffer.alloc(5); b[0] = ((best - 1) << 2) | 3; b.writeUInt32LE(bestOff, 1); parts.push(b); }
      i += best;
    } else {
      const n = Math.min(60, buf.length - i);
      parts.push(Buffer.from([(n - 1) << 2]), buf.subarray(i, i + n));
      i += n;
    }
  }
  return Buffer.concat(parts);
}

// Block with prefix-compressed keys and a restart point every 2 entries.
function block(entries) {
  const parts = [];
  const restarts = [];
  let offset = 0;
  let prev = Buffer.alloc(0);
  entries.forEach(([k, v], i) => {
    let shared = 0;
    if (i % 2 === 0) restarts.push(offset);
    else while (shared < prev.length && shared < k.length && prev[shared] === k[shared]) shared++;
    const e = Buffer.concat([varint(shared), varint(k.length - shared), varint(v.length), k.subarray(shared), v]);
    parts.push(e);
    offset += e.length;
    prev = k;
  });
  if (!restarts.length) restarts.push(0);
  return Buffer.concat([...parts, ...restarts.map(u32), u32(restarts.length)]);
}

function handle(offset, size) { return Buffer.concat([varint(offset), varint(size)]); }

// Table file. entries: [key, value] or [key, null] (deletion), each with its own seq: [key, value, seq].
export function writeTable(file, entries, { compress = true, perBlock = 2 } = {}) {
  const internal = entries.map(([k, v, seq]) => {
    const tag = Buffer.alloc(8); tag.writeBigUInt64LE((BigInt(seq) << 8n) | (v === null ? 0n : 1n));
    return [Buffer.concat([k, tag]), v === null ? Buffer.alloc(0) : v];
  }).sort((a, b) => Buffer.compare(a[0].subarray(0, -8), b[0].subarray(0, -8)));
  const out = [];
  let offset = 0;
  const index = [];
  for (let i = 0; i < internal.length; i += perBlock) {
    const chunk = internal.slice(i, i + perBlock);
    const raw = block(chunk);
    const body = compress ? snappyCompress(raw) : raw;
    out.push(body, Buffer.from([compress ? 1 : 0]), u32(0));
    index.push([chunk[chunk.length - 1][0], handle(offset, body.length)]);
    offset += body.length + 5;
  }
  const meta = block([]);
  const metaOffset = offset;
  out.push(meta, Buffer.from([0]), u32(0));
  offset += meta.length + 5;
  const idx = block(index);
  const indexOffset = offset;
  out.push(idx, Buffer.from([0]), u32(0));
  const handles = Buffer.concat([handle(metaOffset, meta.length), handle(indexOffset, idx.length)]);
  out.push(handles, Buffer.alloc(40 - handles.length), Buffer.from("57fb808b247547db", "hex"));
  fs.writeFileSync(file, Buffer.concat(out));
}

export function localStorageDir(profileDir) {
  const d = path.join(profileDir, "Local Storage", "leveldb");
  fs.mkdirSync(d, { recursive: true });
  return d;
}
