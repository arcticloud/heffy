//! Reads of a built PE32+ program's headers, for the tests: the
//! DependentLoadFlags and the DLLs it imports. Runs nothing.
#![allow(dead_code)]

use std::path::Path;

pub fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

pub fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// IMAGE_LOAD_CONFIG_DIRECTORY64.DependentLoadFlags of a PE32+ file, or None
/// when it has no load config that holds the field.
pub fn dependent_load_flags(path: &Path) -> Option<u16> {
    let b = std::fs::read(path).unwrap();
    let pe = u32_at(&b, 0x3C) as usize;
    assert_eq!(&b[pe..pe + 4], b"PE\0\0");
    let coff = pe + 4;
    let sections = u16_at(&b, coff + 2) as usize;
    let opt = coff + 20;
    let opt_size = u16_at(&b, coff + 16) as usize;
    assert_eq!(u16_at(&b, opt), 0x20B, "PE32+");
    // Data directory 10: the load configuration.
    let (rva, size) = (u32_at(&b, opt + 112 + 80), u32_at(&b, opt + 112 + 84));
    if rva == 0 || size < 0x50 {
        return None;
    }
    let table = opt + opt_size;
    for i in 0..sections {
        let s = table + i * 40;
        let (vsize, vaddr, raw) = (u32_at(&b, s + 8), u32_at(&b, s + 12), u32_at(&b, s + 20));
        if (vaddr..vaddr + vsize).contains(&rva) {
            let at = (rva - vaddr + raw) as usize;
            return Some(u16_at(&b, at + 0x4E));
        }
    }
    None
}

/// The file offset of an RVA, through the section table.
fn offset(b: &[u8], rva: u32) -> Option<usize> {
    let pe = u32_at(b, 0x3C) as usize;
    let coff = pe + 4;
    let sections = u16_at(b, coff + 2) as usize;
    let table = coff + 20 + u16_at(b, coff + 16) as usize;
    (0..sections).find_map(|i| {
        let s = table + i * 40;
        let (vsize, vaddr, raw) = (u32_at(b, s + 8), u32_at(b, s + 12), u32_at(b, s + 20));
        (vaddr..vaddr + vsize)
            .contains(&rva)
            .then(|| (rva - vaddr + raw) as usize)
    })
}

/// The names of the DLLs in the import table and the delay-load table,
/// lower case.
pub fn imports(path: &Path) -> Vec<String> {
    let b = std::fs::read(path).unwrap();
    let pe = u32_at(&b, 0x3C) as usize;
    let opt = pe + 4 + 20;
    assert_eq!(u16_at(&b, opt), 0x20B, "PE32+");
    let name = |rva: u32| -> String {
        let at = offset(&b, rva).expect("a name inside a section");
        let end = b[at..].iter().position(|c| *c == 0).unwrap();
        String::from_utf8_lossy(&b[at..at + end]).to_ascii_lowercase()
    };
    let mut out = Vec::new();
    // Data directory 1: imports (20-byte descriptors, the name at +12);
    // 13: delay-load imports (32-byte descriptors, the name at +4).
    for (dir, size, name_at) in [(1usize, 20usize, 12usize), (13, 32, 4)] {
        let rva = u32_at(&b, opt + 112 + dir * 8);
        if rva == 0 {
            continue;
        }
        let mut at = offset(&b, rva).expect("the table inside a section");
        loop {
            let n = u32_at(&b, at + name_at);
            if n == 0 {
                break;
            }
            out.push(name(n));
            at += size;
        }
    }
    out
}

/// The C runtime DLLs among `dlls`: on a clean Windows VCRUNTIME140 and
/// MSVCP140 are not in System32, and the universal CRT is carried in the
/// program itself (ucrtbase, api-ms-win-crt-*).
pub fn runtime_imports(dlls: &[String]) -> Vec<String> {
    dlls.iter()
        .filter(|d| {
            ["vcruntime", "msvcp", "ucrtbase", "api-ms-win-crt-", "concrt"]
                .iter()
                .any(|p| d.starts_with(p))
        })
        .cloned()
        .collect()
}
