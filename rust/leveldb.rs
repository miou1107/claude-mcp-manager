// Minimal read-only LevelDB reader, enough for Chromium's Local Storage: the write-ahead .log file
// and .ldb table files (snappy-compressed blocks). Files are only read, never locked or written, so
// it is safe while Claude is running. Ported from the JavaScript reader.
use std::fs;
use std::path::Path;

pub struct Record {
    pub key: Vec<u8>,
    pub value: Option<Vec<u8>>,
    pub seq: u64,
}

fn read_varint(buf: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let mut result: u64 = 0;
    let mut shift = 0u32;
    loop {
        let b = *buf.get(pos)?;
        pos += 1;
        result += ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Some((result, pos));
        }
        shift += 7;
        if shift > 49 {
            return None;
        }
    }
}

fn u16le(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]))
}
fn u32le(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *b.get(i)?,
        *b.get(i + 1)?,
        *b.get(i + 2)?,
        *b.get(i + 3)?,
    ]))
}
fn u64le(b: &[u8], i: usize) -> Option<u64> {
    let mut a = [0u8; 8];
    a.copy_from_slice(b.get(i..i + 8)?);
    Some(u64::from_le_bytes(a))
}

pub fn snappy_decompress(src: &[u8]) -> Option<Vec<u8>> {
    let (len, mut pos) = read_varint(src, 0)?;
    let len = len as usize;
    if len > src.len() * 64 + 1024 {
        return None;
    }
    let mut out = vec![0u8; len];
    let mut o = 0usize;
    while pos < src.len() {
        let tag = src[pos];
        pos += 1;
        let kind = tag & 3;
        if kind == 0 {
            let mut n = (tag >> 2) as usize + 1;
            if n > 60 {
                let extra = n - 60;
                if pos + extra > src.len() {
                    return None;
                }
                n = 0;
                for i in 0..extra {
                    n += (src[pos + i] as usize) << (8 * i);
                }
                n += 1;
                pos += extra;
            }
            if pos + n > src.len() || o + n > len {
                return None;
            }
            out[o..o + n].copy_from_slice(&src[pos..pos + n]);
            pos += n;
            o += n;
            continue;
        }
        let (n, offset) = if kind == 1 {
            let b1 = *src.get(pos)? as usize;
            pos += 1;
            (((tag >> 2) & 7) as usize + 4, ((tag >> 5) as usize) << 8 | b1)
        } else if kind == 2 {
            let off = u16le(src, pos)? as usize;
            pos += 2;
            ((tag >> 2) as usize + 1, off)
        } else {
            let off = u32le(src, pos)? as usize;
            pos += 4;
            ((tag >> 2) as usize + 1, off)
        };
        if offset == 0 || offset > o || o + n > len {
            return None;
        }
        for _ in 0..n {
            out[o] = out[o - offset];
            o += 1;
        }
    }
    if o != len {
        return None;
    }
    Some(out)
}

fn block_entries(block: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
    if block.len() < 4 {
        return None;
    }
    let restarts = u32le(block, block.len() - 4)? as usize;
    let end = block.len().checked_sub(4 + 4 * restarts)?;
    let mut entries = Vec::new();
    let mut pos = 0usize;
    let mut prev: Vec<u8> = Vec::new();
    while pos < end {
        let (shared, p1) = read_varint(block, pos)?;
        let (non_shared, p2) = read_varint(block, p1)?;
        let (value_len, p3) = read_varint(block, p2)?;
        pos = p3;
        let shared = shared as usize;
        let non_shared = non_shared as usize;
        let value_len = value_len as usize;
        if shared > prev.len() || pos + non_shared > block.len() {
            return None;
        }
        let mut key = Vec::with_capacity(shared + non_shared);
        key.extend_from_slice(&prev[..shared]);
        key.extend_from_slice(&block[pos..pos + non_shared]);
        pos += non_shared;
        if pos + value_len > block.len() {
            return None;
        }
        let value = block[pos..pos + value_len].to_vec();
        pos += value_len;
        entries.push((key.clone(), value));
        prev = key;
    }
    Some(entries)
}

struct Handle {
    offset: usize,
    size: usize,
}

fn read_handle(buf: &[u8], pos: usize) -> Option<(Handle, usize)> {
    let (offset, p1) = read_varint(buf, pos)?;
    let (size, p2) = read_varint(buf, p1)?;
    Some((
        Handle {
            offset: offset as usize,
            size: size as usize,
        },
        p2,
    ))
}

fn read_block(file: &[u8], h: &Handle) -> Option<Vec<u8>> {
    let data = file.get(h.offset..h.offset + h.size)?;
    let kind = *file.get(h.offset + h.size)?;
    match kind {
        0 => Some(data.to_vec()),
        1 => snappy_decompress(data),
        _ => None,
    }
}

// LevelDB table magic 0xdb4775248b80fb57, stored little-endian.
const TABLE_MAGIC: [u8; 8] = [0x57, 0xfb, 0x80, 0x8b, 0x24, 0x75, 0x47, 0xdb];

fn table_records(file: &[u8], keep: &dyn Fn(&[u8]) -> bool) -> Vec<Record> {
    let mut records = Vec::new();
    if file.len() < 48 || file[file.len() - 8..] != TABLE_MAGIC {
        return records;
    }
    let footer = &file[file.len() - 48..];
    let Some((_, pos)) = read_handle(footer, 0) else {
        return records;
    };
    let Some((index, _)) = read_handle(footer, pos) else {
        return records;
    };
    let Some(index_block) = read_block(file, &index) else {
        return records;
    };
    let Some(index_entries) = block_entries(&index_block) else {
        return records;
    };
    for (_, handle_bytes) in index_entries {
        // One unreadable block (corrupt / unknown compression): keep the others.
        let Some((h, _)) = read_handle(&handle_bytes, 0) else {
            continue;
        };
        let Some(block) = read_block(file, &h) else {
            continue;
        };
        let Some(entries) = block_entries(&block) else {
            continue;
        };
        for (ikey, value) in entries {
            if ikey.len() < 8 {
                continue;
            }
            let key = &ikey[..ikey.len() - 8];
            if !keep(key) {
                continue;
            }
            let Some(tag) = u64le(&ikey, ikey.len() - 8) else {
                continue;
            };
            let deleted = (tag & 0xff) == 0;
            records.push(Record {
                key: key.to_vec(),
                value: if deleted { None } else { Some(value) },
                seq: tag >> 8,
            });
        }
    }
    records
}

fn log_records(file: &[u8], keep: &dyn Fn(&[u8]) -> bool) -> Vec<Record> {
    let mut batches: Vec<Vec<u8>> = Vec::new();
    let mut pending: Option<Vec<u8>> = None;
    let mut block_start = 0usize;
    while block_start < file.len() {
        let mut pos = block_start;
        let block_end = (block_start + 32768).min(file.len());
        while pos + 7 <= block_end {
            let Some(len) = u16le(file, pos + 4) else {
                break;
            };
            let len = len as usize;
            let kind = file[pos + 6];
            if kind == 0 && len == 0 {
                break; // zero padding at the end of a block
            }
            if pos + 7 + len > block_end {
                pending = None; // record still being written
                break;
            }
            let data = file[pos + 7..pos + 7 + len].to_vec();
            pos += 7 + len;
            match kind {
                1 => {
                    batches.push(data);
                    pending = None;
                }
                2 => pending = Some(data),
                3 => {
                    if let Some(p) = pending.as_mut() {
                        p.extend_from_slice(&data);
                    }
                }
                4 => {
                    if let Some(mut p) = pending.take() {
                        p.extend_from_slice(&data);
                        batches.push(p);
                    }
                }
                _ => {}
            }
        }
        block_start += 32768;
    }

    let mut records = Vec::new();
    for b in batches {
        if b.len() < 12 {
            continue;
        }
        let Some(mut seq) = u64le(&b, 0) else { continue };
        let Some(count) = u32le(&b, 8) else { continue };
        let mut pos = 12usize;
        let mut ok = true;
        for _ in 0..count {
            if pos >= b.len() {
                ok = false;
                break;
            }
            let kind = b[pos];
            pos += 1;
            let Some((klen, p1)) = read_varint(&b, pos) else {
                ok = false;
                break;
            };
            pos = p1;
            let klen = klen as usize;
            if pos + klen > b.len() {
                ok = false;
                break;
            }
            let key = &b[pos..pos + klen];
            pos += klen;
            let mut value = None;
            if kind == 1 {
                let Some((vlen, p2)) = read_varint(&b, pos) else {
                    ok = false;
                    break;
                };
                pos = p2;
                let vlen = vlen as usize;
                if pos + vlen > b.len() {
                    ok = false;
                    break;
                }
                value = Some(b[pos..pos + vlen].to_vec());
                pos += vlen;
            }
            if keep(key) {
                records.push(Record {
                    key: key.to_vec(),
                    value,
                    seq,
                });
            }
            seq += 1;
        }
        let _ = ok; // a batch still being written: records read before it stay
    }
    records
}

// Every record found in the folder's .ldb and .log files whose key passes `keep`.
pub fn read_records(dir: &Path, keep: &dyn Fn(&[u8]) -> bool) -> Vec<Record> {
    let mut records = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return records;
    };
    for e in entries.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_table = name.ends_with(".ldb") || name.ends_with(".sst");
        let is_log = name.ends_with(".log") && name != "LOG";
        if !is_table && !is_log {
            continue;
        }
        let Ok(data) = fs::read(e.path()) else {
            continue;
        };
        if is_table {
            records.extend(table_records(&data, keep));
        } else {
            records.extend(log_records(&data, keep));
        }
    }
    records
}
