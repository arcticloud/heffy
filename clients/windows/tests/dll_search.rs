//! S4b: the DLLs heffy-windows.exe imports load from System32 only
//! (`/DEPENDENTLOADFLAG:0x800`, LOAD_LIBRARY_SEARCH_SYSTEM32), never from the
//! folder it runs in, and nothing in the sources loads a DLL by name with
//! the default search. N6: it imports no C runtime DLL (the CRT is linked
//! in), so a clean Windows has every DLL it needs in System32. Reads the
//! built program's PE headers; runs nothing.
#![cfg(windows)]

use std::path::Path;

#[path = "common/pe.rs"]
mod pe;

use pe::{dependent_load_flags, imports, runtime_imports};

#[test]
fn heffy_windows_loads_its_dlls_from_system32_only() {
    let exe = Path::new(env!("CARGO_BIN_EXE_heffy-windows"));
    assert_eq!(dependent_load_flags(exe), Some(0x800), "{}", exe.display());
    let dlls = imports(exe);
    eprintln!("heffy-windows.exe imports {dlls:?}");
    assert!(dlls.len() > 3);
    assert_eq!(
        runtime_imports(&dlls),
        Vec::<String>::new(),
        "the CRT is linked in (N6)"
    );
}

/// Every `.rs` file under `dir`.
fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_dll_is_loaded_by_name_from_the_default_search() {
    let clients = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for crate_dir in ["windows/src", "windows-app/src", "core/src"] {
        sources(&clients.join(crate_dir), &mut files);
    }
    assert!(files.len() > 20);
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        for bad in ["LoadLibraryW(", "LoadLibraryA(", "LOAD_LIBRARY_SEARCH_APPLICATION_DIR"] {
            assert!(!text.contains(bad), "{}: {bad}", f.display());
        }
    }
}
