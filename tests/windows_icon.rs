// The Windows program must carry an icon, or File Explorer, the taskbar and the Start menu show the
// default program icon. This opens the built program and looks for an icon group in its resources.
#![cfg(windows)]

fn u16_at(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes([b[i], b[i + 1]]) as usize
}
fn u32_at(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}

// Ids of the top-level resource types (RT_ICON = 3, RT_GROUP_ICON = 14, ...).
fn resource_types(exe: &[u8]) -> Vec<usize> {
    let pe = u32_at(exe, 0x3c);
    assert_eq!(&exe[pe..pe + 4], b"PE\0\0", "not a PE file");
    let sections = u16_at(exe, pe + 6);
    let opt = pe + 24;
    let opt_size = u16_at(exe, pe + 20);
    let dirs = opt + if u16_at(exe, opt) == 0x20b { 112 } else { 96 };
    let rsrc_rva = u32_at(exe, dirs + 2 * 8);
    if rsrc_rva == 0 {
        return Vec::new();
    }
    let table = opt + opt_size;
    let file_off = (0..sections)
        .map(|i| table + 40 * i)
        .find_map(|h| {
            let va = u32_at(exe, h + 12);
            let raw_size = u32_at(exe, h + 16);
            let raw = u32_at(exe, h + 20);
            (rsrc_rva >= va && rsrc_rva < va + raw_size).then(|| raw + (rsrc_rva - va))
        })
        .expect("resource directory outside every section");
    let entries = u16_at(exe, file_off + 12) + u16_at(exe, file_off + 14);
    (0..entries).map(|i| u32_at(exe, file_off + 16 + 8 * i)).collect()
}

#[test]
fn windows_program_has_an_icon() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_claude-mcp-manager")).expect("built program");
    let types = resource_types(&exe);
    assert!(types.contains(&14), "no icon group (RT_GROUP_ICON) in the program; resource types: {types:?}");
    assert!(types.contains(&3), "no icon images (RT_ICON) in the program; resource types: {types:?}");
}
