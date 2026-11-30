// Minimal read-only LevelDB reader, enough for Chromium's Local Storage: the write-ahead .log file
// and .ldb table files (snappy-compressed blocks). It reads every record it can and ignores
// versioning metadata; callers keep the record with the highest sequence number per key.
// Files are only read, never locked or written, so it is safe while Claude is running.
import fs from "node:fs";
import path from "node:path";

function readVarint(buf, pos) {
  let result = 0;
  let shift = 0;
  for (;;) {
    if (pos >= buf.length) throw new Error("varint past end");
    const b = buf[pos++];
    result += (b & 0x7f) * 2 ** shift;
    if (!(b & 0x80)) return [result, pos];
    shift += 7;
    if (shift > 49) throw new Error("varint too long");
  }
}

export function snappyDecompress(src) {
  let [len, pos] = readVarint(src, 0);
  // A real block expands at most a few dozen times; refuse absurd lengths from corrupt input.
  if (len > src.length * 64 + 1024) throw new Error("snappy length too large");
  const out = Buffer.alloc(len);
  let o = 0;
  while (pos < src.length) {
    const tag = src[pos++];
    const kind = tag & 3;
    if (kind === 0) {
      let n = (tag >> 2) + 1;
      if (n > 60) {
        const extra = n - 60;
        if (pos + extra > src.length) throw new Error("snappy literal length past end");
        n = 0;
        for (let i = 0; i < extra; i++) n += src[pos + i] * 2 ** (8 * i);
        n += 1;
        pos += extra;
      }
      if (pos + n > src.length || o + n > len) throw new Error("snappy literal out of bounds");
      src.copy(out, o, pos, pos + n);
      pos += n;
      o += n;
      continue;
    }
    let n;
    let offset;
    if (kind === 1) {
      if (pos + 1 > src.length) throw new Error("snappy copy past end");
      n = ((tag >> 2) & 7) + 4; offset = ((tag >> 5) << 8) | src[pos++];
    } else if (kind === 2) {
      if (pos + 2 > src.length) throw new Error("snappy copy past end");
      n = (tag >> 2) + 1; offset = src.readUInt16LE(pos); pos += 2;
    } else {
      if (pos + 4 > src.length) throw new Error("snappy copy past end");
      n = (tag >> 2) + 1; offset = src.readUInt32LE(pos); pos += 4;
    }
    if (offset === 0 || offset > o || o + n > len) throw new Error("snappy copy out of bounds");
    for (let i = 0; i < n; i++, o++) out[o] = out[o - offset];
  }
  if (o !== len) throw new Error("snappy length mismatch");
  return out;
}

function blockEntries(block) {
  const restarts = block.readUInt32LE(block.length - 4);
  const end = block.length - 4 - 4 * restarts;
  const entries = [];
  let pos = 0;
  let prev = Buffer.alloc(0);
  while (pos < end) {
    let shared; let nonShared; let valueLen;
    [shared, pos] = readVarint(block, pos);
    [nonShared, pos] = readVarint(block, pos);
    [valueLen, pos] = readVarint(block, pos);
    const key = Buffer.concat([prev.subarray(0, shared), block.subarray(pos, pos + nonShared)]);
    pos += nonShared;
    entries.push([key, block.subarray(pos, pos + valueLen)]);
    pos += valueLen;
    prev = key;
  }
  return entries;
}

function readHandle(buf, pos) {
  let offset; let size;
  [offset, pos] = readVarint(buf, pos);
  [size, pos] = readVarint(buf, pos);
  return [{ offset, size }, pos];
}

function readBlock(file, { offset, size }) {
  const data = file.subarray(offset, offset + size);
  const type = file[offset + size];
  if (type === 0) return data;
  if (type === 1) return snappyDecompress(data);
  throw new Error(`unsupported block compression ${type}`);
}

// LevelDB table magic 0xdb4775248b80fb57, stored little-endian.
const TABLE_MAGIC = Buffer.from("57fb808b247547db", "hex");

function tableRecords(file, keep) {
  // A table still being written has no footer yet; its last bytes are not block handles.
  if (file.length < 48 || !file.subarray(file.length - 8).equals(TABLE_MAGIC)) return [];
  const footer = file.subarray(file.length - 48);
  let [, pos] = readHandle(footer, 0); // metaindex, unused
  const [index] = readHandle(footer, pos);
  const records = [];
  for (const [, handleBytes] of blockEntries(readBlock(file, index))) {
    try {
      const [h] = readHandle(handleBytes, 0);
      for (const [ikey, value] of blockEntries(readBlock(file, h))) {
        if (ikey.length < 8) continue;
        const key = ikey.subarray(0, ikey.length - 8);
        if (!keep(key)) continue;
        const tag = ikey.readBigUInt64LE(ikey.length - 8);
        const deleted = (tag & 0xffn) === 0n;
        // Copy out: the block buffer is dropped, the few records kept are small.
        records.push({ key: Buffer.from(key), value: deleted ? null : Buffer.from(value), seq: Number(tag >> 8n) });
      }
    } catch {
      // one unreadable block (corrupt, or a compression this reader does not know): keep the others
    }
  }
  return records;
}

function logRecords(file, keep) {
  const batches = [];
  let pending = null;
  for (let blockStart = 0; blockStart < file.length; blockStart += 32768) {
    let pos = blockStart;
    const blockEnd = Math.min(blockStart + 32768, file.length);
    while (pos + 7 <= blockEnd) {
      const len = file.readUInt16LE(pos + 4);
      const type = file[pos + 6];
      if (type === 0 && len === 0) break; // zero padding at the end of a block
      if (pos + 7 + len > blockEnd) { pending = null; break; } // record still being written
      const data = file.subarray(pos + 7, pos + 7 + len);
      pos += 7 + len;
      if (type === 1) { batches.push(data); pending = null; }
      else if (type === 2) pending = [data];
      else if (type === 3 && pending) pending.push(data);
      else if (type === 4 && pending) { pending.push(data); batches.push(Buffer.concat(pending)); pending = null; }
    }
  }
  const records = [];
  for (const b of batches) {
    if (b.length < 12) continue;
    try {
      let seq = Number(b.readBigUInt64LE(0));
      const count = b.readUInt32LE(8);
      let pos = 12;
      for (let i = 0; i < count; i++, seq++) {
        if (pos >= b.length) throw new Error("batch ends early");
        const kind = b[pos++];
        let klen;
        [klen, pos] = readVarint(b, pos);
        if (pos + klen > b.length) throw new Error("key past end");
        const key = b.subarray(pos, pos + klen);
        pos += klen;
        let value = null;
        if (kind === 1) {
          let vlen;
          [vlen, pos] = readVarint(b, pos);
          if (pos + vlen > b.length) throw new Error("value past end");
          value = b.subarray(pos, pos + vlen);
          pos += vlen;
        }
        if (keep(key)) records.push({ key, value, seq });
      }
    } catch {
      // a batch Claude was still writing: the records read before it stay
    }
  }
  return records;
}

// Table files never change once written, so each one is parsed once per process.
const tableCache = new Map();

// Every record found in the folder's .ldb and .log files whose key passes `keep`.
// Unreadable files are skipped.
export function readRecords(dir, keep = () => true) {
  let names = [];
  try { names = fs.readdirSync(dir); } catch { return []; }
  const records = [];
  for (const name of names) {
    const isTable = /\.(ldb|sst)$/.test(name);
    const isLog = /\.log$/.test(name) && name !== "LOG";
    if (!isTable && !isLog) continue;
    const full = path.join(dir, name);
    try {
      let found;
      if (isTable) {
        const st = fs.statSync(full);
        const cached = tableCache.get(full);
        if (cached && cached.size === st.size && cached.mtimeMs === st.mtimeMs && cached.keep === keep) found = cached.records;
        else {
          found = tableRecords(fs.readFileSync(full), keep);
          tableCache.set(full, { size: st.size, mtimeMs: st.mtimeMs, keep, records: found });
        }
      } else {
        found = logRecords(fs.readFileSync(full), keep);
      }
      for (const r of found) records.push(r);
    } catch {
      // a file removed or being rewritten by Claude right now: the other files still have the data
    }
  }
  return records;
}
