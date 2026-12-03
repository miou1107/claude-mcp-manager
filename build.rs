// Puts assets/icon.ico into the Windows program as its icon, so File Explorer, the taskbar and the
// Start menu show it. No extra crates and no Windows SDK tools: this writes a small COFF object
// holding a standard resource section (.rsrc) and hands it to the linker. Both linkers used for
// Windows builds (MSVC link.exe on release runners, GNU ld on a windows-gnu toolchain) read it.

use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const LANG_EN_US: u32 = 0x0409;
const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
const IMAGE_REL_AMD64_ADDR32NB: u16 = 3;
const IMAGE_FILE_MACHINE_I386: u16 = 0x14c;
const IMAGE_REL_I386_DIR32NB: u16 = 7;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    window_cfg();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let (machine, reloc) = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => (IMAGE_FILE_MACHINE_AMD64, IMAGE_REL_AMD64_ADDR32NB),
        Ok("x86") => (IMAGE_FILE_MACHINE_I386, IMAGE_REL_I386_DIR32NB),
        other => {
            println!("cargo:warning=no program icon for target arch {other:?}");
            return;
        }
    };
    let ico = fs::read("assets/icon.ico").expect("assets/icon.ico");
    let obj = resource_object(&ico, machine, reloc);
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("icon-resource.o");
    fs::write(&out, obj).expect("write icon resource object");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

// `cmm_window`: this build shows the manager page in its own window. macOS always can. On Windows
// the MSVC toolchain (used for releases and CI) links WebView2's loader into the program; the GNU
// toolchain can only use it as a separate DLL, so those builds open the browser instead unless
// CMM_GNU_WINDOW is set (for trying the window locally with WebView2Loader.dll next to the program).
fn window_cfg() {
    println!("cargo:rustc-check-cfg=cfg(cmm_window)");
    println!("cargo:rerun-if-env-changed=CMM_GNU_WINDOW");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let window = os == "macos" || (os == "windows" && (target_env == "msvc" || env::var("CMM_GNU_WINDOW").is_ok()));
    if window {
        println!("cargo:rustc-cfg=cmm_window");
    }
}

struct Image {
    entry: [u8; 12], // width, height, colors, reserved, planes, bit count, bytes (ICONDIRENTRY minus offset)
    data: Vec<u8>,
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn parse_ico(ico: &[u8]) -> Vec<Image> {
    assert!(ico.len() >= 6 && u16_at(ico, 2) == 1, "assets/icon.ico is not an icon file");
    let count = u16_at(ico, 4) as usize;
    (0..count)
        .map(|i| {
            let e = 6 + 16 * i;
            let size = u32_at(ico, e + 8) as usize;
            let off = u32_at(ico, e + 12) as usize;
            let mut entry = [0u8; 12];
            entry.copy_from_slice(&ico[e..e + 12]);
            Image { entry, data: ico[off..off + size].to_vec() }
        })
        .collect()
}

// Resource tree: type -> id -> language -> data. Directory offsets are relative to the start of the
// section; each data entry's address is an RVA, which the linker fills in through a relocation.
fn resource_object(ico: &[u8], machine: u16, reloc_type: u16) -> Vec<u8> {
    let images = parse_ico(ico);

    // RT_GROUP_ICON data: GRPICONDIR + one 14-byte entry per image, pointing at RT_ICON ids 1..n.
    let mut group = vec![0, 0, 1, 0];
    group.extend_from_slice(&(images.len() as u16).to_le_bytes());
    for (i, img) in images.iter().enumerate() {
        group.extend_from_slice(&img.entry);
        group.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }

    // (type, id, data) leaves, types in ascending order as the format requires.
    let mut leaves: Vec<(u32, u32, &[u8])> = Vec::new();
    for (i, img) in images.iter().enumerate() {
        leaves.push((RT_ICON, (i + 1) as u32, &img.data));
    }
    leaves.push((RT_GROUP_ICON, 1, &group));
    let types = [RT_ICON, RT_GROUP_ICON];

    let dir = |entries: usize| 16 + 8 * entries;
    // Layout: root dir, one id dir per type, one language dir per leaf, data entries, raw data.
    let root_size = dir(types.len());
    let mut type_dir_off = Vec::new();
    let mut pos = root_size;
    for t in types {
        type_dir_off.push(pos);
        pos += dir(leaves.iter().filter(|l| l.0 == t).count());
    }
    let mut lang_dir_off = Vec::new();
    for _ in &leaves {
        lang_dir_off.push(pos);
        pos += dir(1);
    }
    let mut data_entry_off = Vec::new();
    for _ in &leaves {
        data_entry_off.push(pos);
        pos += 16;
    }
    let mut raw_off = Vec::new();
    for l in &leaves {
        pos = (pos + 7) & !7;
        raw_off.push(pos);
        pos += l.2.len();
    }
    let size = (pos + 3) & !3;

    let mut s = vec![0u8; size];
    let put16 = |s: &mut Vec<u8>, at: usize, v: u16| s[at..at + 2].copy_from_slice(&v.to_le_bytes());
    let put32 = |s: &mut Vec<u8>, at: usize, v: u32| s[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let dir_header = |s: &mut Vec<u8>, at: usize, ids: usize| put16(s, at + 14, ids as u16);

    dir_header(&mut s, 0, types.len());
    for (k, t) in types.iter().enumerate() {
        put32(&mut s, 16 + 8 * k, *t);
        put32(&mut s, 16 + 8 * k + 4, 0x8000_0000 | type_dir_off[k] as u32);
        let mine: Vec<usize> = (0..leaves.len()).filter(|&i| leaves[i].0 == *t).collect();
        dir_header(&mut s, type_dir_off[k], mine.len());
        for (j, &i) in mine.iter().enumerate() {
            let e = type_dir_off[k] + 16 + 8 * j;
            put32(&mut s, e, leaves[i].1);
            put32(&mut s, e + 4, 0x8000_0000 | lang_dir_off[i] as u32);
        }
    }
    let mut relocs = Vec::new();
    for (i, l) in leaves.iter().enumerate() {
        dir_header(&mut s, lang_dir_off[i], 1);
        put32(&mut s, lang_dir_off[i] + 16, LANG_EN_US);
        put32(&mut s, lang_dir_off[i] + 20, data_entry_off[i] as u32);
        // OffsetToData holds the section offset as an addend; the relocation turns it into an RVA.
        put32(&mut s, data_entry_off[i], raw_off[i] as u32);
        put32(&mut s, data_entry_off[i] + 4, l.2.len() as u32);
        relocs.push(data_entry_off[i] as u32);
        s[raw_off[i]..raw_off[i] + l.2.len()].copy_from_slice(l.2);
    }

    // COFF object: file header, one section header, section data, relocations, symbol table, strings.
    let section_data_at = 20 + 40;
    let relocs_at = section_data_at + s.len();
    let symtab_at = relocs_at + 10 * relocs.len();
    let mut o = Vec::new();
    o.extend_from_slice(&machine.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes()); // sections
    o.extend_from_slice(&0u32.to_le_bytes()); // timestamp
    o.extend_from_slice(&(symtab_at as u32).to_le_bytes());
    o.extend_from_slice(&2u32.to_le_bytes()); // symbols: .rsrc + its aux record
    o.extend_from_slice(&0u16.to_le_bytes()); // optional header size
    o.extend_from_slice(&0u16.to_le_bytes()); // characteristics

    o.extend_from_slice(b".rsrc\0\0\0");
    o.extend_from_slice(&0u32.to_le_bytes()); // virtual size
    o.extend_from_slice(&0u32.to_le_bytes()); // virtual address
    o.extend_from_slice(&(s.len() as u32).to_le_bytes());
    o.extend_from_slice(&(section_data_at as u32).to_le_bytes());
    o.extend_from_slice(&(relocs_at as u32).to_le_bytes());
    o.extend_from_slice(&0u32.to_le_bytes()); // line numbers
    o.extend_from_slice(&(relocs.len() as u16).to_le_bytes());
    o.extend_from_slice(&0u16.to_le_bytes());
    // Initialized data, readable, 4-byte aligned.
    o.extend_from_slice(&0x4030_0040u32.to_le_bytes());

    o.extend_from_slice(&s);
    for at in &relocs {
        o.extend_from_slice(&at.to_le_bytes());
        o.extend_from_slice(&0u32.to_le_bytes()); // symbol 0: the section
        o.extend_from_slice(&reloc_type.to_le_bytes());
    }

    // Symbol 0: ".rsrc", section 1, static, one aux record (section definition).
    o.extend_from_slice(b".rsrc\0\0\0");
    o.extend_from_slice(&0u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&0u16.to_le_bytes());
    o.push(3); // IMAGE_SYM_CLASS_STATIC
    o.push(1);
    o.extend_from_slice(&(s.len() as u32).to_le_bytes());
    o.extend_from_slice(&(relocs.len() as u16).to_le_bytes());
    o.extend_from_slice(&0u16.to_le_bytes());
    o.extend_from_slice(&0u32.to_le_bytes());
    o.extend_from_slice(&0u16.to_le_bytes());
    o.extend_from_slice(&[0u8; 4]);
    o.extend_from_slice(&4u32.to_le_bytes()); // empty string table
    o
}
